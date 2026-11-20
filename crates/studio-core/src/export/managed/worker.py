import os
import subprocess
import sys
import json
from contextlib import ExitStack


def blend_pixels(back, front, mode):
    if mode == "normal":
        return front
    if mode == "add":
        return front + back
    if mode == "multiply":
        return front * back
    if mode == "screen":
        return back + front - back * front
    if mode == "darken":
        return np.minimum(back, front)
    if mode == "lighten":
        return np.maximum(back, front)
    if mode == "difference":
        return np.abs(back - front)
    if mode == "overlay":
        return np.where(back <= 0.5, 2 * back * front, 1 - 2 * (1 - back) * (1 - front))
    if mode == "softLight":
        d = np.where(
            back <= 0.25,
            ((16 * back - 12) * back + 4) * back,
            np.sqrt(np.maximum(back, 0)),
        )
        return np.where(
            front <= 0.5,
            back - (1 - 2 * front) * back * (1 - back),
            back + (2 * front - 1) * (d - back),
        )
    raise ValueError(f"Unsupported blend mode: {mode}")


def stop_process(process):
    if process.poll() is None:
        process.kill()
    process.wait()


def write_scopes(canvas, path, histograms):
    # Sample the timeline display signal before the monitor conversion or codec.
    sample = canvas[
        :: max(1, canvas.shape[0] // 256), :: max(1, canvas.shape[1] // 512)
    ].copy()
    rgb = np.clip(convert(sample, display_transform()), 0, 1)
    height, width = sample.shape[:2]
    size = 96
    columns = np.broadcast_to(np.arange(width) * size // width, (height, width))
    fields = [rgb[..., i] for i in range(3)] + [
        rgb @ np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)
    ]
    traces = []
    for field in fields:
        rows = size - 1 - np.rint(field * (size - 1)).astype(int)
        bins = np.bincount((rows * size + columns).ravel(), minlength=size * size)
        counts = np.log1p(bins)
        traces.append(
            np.rint(counts * (255 / max(1, counts.max()))).astype(np.uint8).tolist()
        )
    Path(path).write_text(
        json.dumps({"size": size, "traces": traces, "histograms": histograms})
    )


def tag_srgb_png(path):
    # FFmpeg builds differ in whether the PNG encoder writes the requested sRGB tag.
    import struct
    import zlib

    data = path.read_bytes()
    i = 8
    while i + 12 <= len(data):
        size, kind = struct.unpack_from(">I4s", data, i)
        if kind in (b"sRGB", b"iCCP", b"cICP"):
            return
        if kind in (b"PLTE", b"IDAT"):
            chunk = b"sRGB" + bytes([0])
            path.write_bytes(
                data[:i]
                + struct.pack(">I", 1)
                + chunk
                + struct.pack(">I", zlib.crc32(chunk))
                + data[i:]
            )
            return
        i += size + 12
    raise ValueError("PNG encoder returned an invalid image")


def render_stream(frames, args, ffmpeg):
    w, h = frames["width"], frames["height"]
    readers = {}
    with ExitStack() as stack:
        writer = subprocess.Popen([ffmpeg, *args], stdin=subprocess.PIPE)
        stack.callback(stop_process, writer)
        for frame in range(frames["frames"]):
            histograms = {} if frames.get("scope") else None
            canvas = np.zeros((h, w, 3), dtype=np.float32)
            for index, layer in enumerate(frames["layers"]):
                local = frame - layer["at"]
                if not 0 <= local < layer["length"]:
                    continue
                if index not in readers:
                    reader = subprocess.Popen(
                        [ffmpeg, *layer["decode"]],
                        stdout=subprocess.PIPE,
                        stdin=subprocess.DEVNULL,
                    )
                    stack.callback(stop_process, reader)
                    readers[index] = reader
                reader = readers[index]
                dw, dh = layer["width"], layer["height"]
                data = reader.stdout.read(dw * dh * 16)
                if len(data) != dw * dh * 16:
                    raise ValueError(
                        f"Decoder ended early on {layer['clip']['name']} at frame {frame}"
                    )
                planes = np.frombuffer(data, dtype="<f4").reshape(4, dh, dw)
                rgb = np.ascontiguousarray(planes[[2, 0, 1]].transpose(1, 2, 0))
                alpha = planes[3, ..., None]
                clip = layer["clip"]
                offset = local + layer["into"]
                transform, dynamic_grade = transform_at(clip, offset)
                profile = layer["profile"]
                scene = lut_domain(rgb, profile, True)
                rotation = layer["rotation"] % 360
                if rotation in (90, 180, 270):
                    scene = np.ascontiguousarray(np.rot90(scene, rotation // 90))
                    alpha = np.rot90(alpha, rotation // 90)
                    rotation = 0
                scene, alpha = apply_effects(
                    scene,
                    alpha,
                    clip,
                    dynamic_grade,
                    frames["font"],
                    h / min(w / scene.shape[1], h / scene.shape[0]),
                    profile,
                    histograms,
                )
                scene, alpha = resample(scene, alpha, transform, w, h, -rotation)
                opacity = transform["opacity"] / 1000
                if clip["fadeIn"]:
                    opacity *= min(1, offset / clip["fadeIn"])
                if clip["fadeOut"] and not layer["held"]:
                    opacity *= min(
                        1, max(0, (clip["duration"] - offset) / clip["fadeOut"])
                    )
                alpha = alpha * opacity
                canvas += alpha * (blend_pixels(canvas, scene, clip["blend"]) - canvas)
                if local == layer["length"] - 1:
                    reader.stdout.close()
                    if reader.wait():
                        raise ValueError(f"Failed to decode {clip['name']}")
                    del readers[index]
            if frames.get("scope"):
                write_scopes(canvas, frames["scope"], histograms)
            display = "sRGB - Display" if frames["still"] else DISPLAY
            rgb = convert(canvas, display_transform(display=display))
            # Packed RGB48 retains more precision than any target video codec.
            codes = np.rint(np.clip(rgb, 0, 1) * 65535).astype("<u2")
            writer.stdin.write(codes.tobytes())
        writer.stdin.close()
        if writer.wait():
            raise ValueError("The output encoder failed")
        if frames["still"] and args[-1].lower().endswith(".png"):
            tag_srgb_png(Path(args[-1].removeprefix("file:")))


def bake_table(request):
    # A clip's colour as a table: every lattice point is taken through exactly what a
    # pixel of the clip is taken through, from the values its file decodes to, to the
    # picture the sequence delivers.
    size = request["size"]
    axis = np.linspace(0, 1, size, dtype=np.float32)
    # A .cube file counts red fastest and blue slowest.
    blue, green, red = np.meshgrid(axis, axis, axis, indexing="ij")
    rgb = np.stack([red, green, blue], axis=-1).reshape(-1, 1, 3)
    scene = lut_domain(rgb, request["profile"], True)
    # The clip's colour and tone curve effects first, exactly as apply_effects does
    # them for the frame server, then its nodes.
    for effect in request.get("effects", []):
        if effect["type"] == "color":
            operation = {"type": "correction", "grade": effect}
        else:
            operation = {
                **effect,
                "type": "curves",
                "master": {b: effect[b] for b in ("shadows", "midtones", "highlights")},
            }
        scene = grade(scene, [{"enabled": True, "operation": operation}])
    scene = grade(scene, request["nodes"], request["profile"])
    # An image file is read as sRGB and video as Rec. 1886, as the frame server has it.
    display = "sRGB - Display" if request.get("still") else DISPLAY
    return np.clip(convert(scene, display_transform(display=display)), 0, 1).reshape(
        -1, 3
    )


def bake(request):
    out = bake_table(request)
    size = request["size"]
    path = Path(request["path"])
    # Written beside itself and moved, so a table is either whole or not there.
    partial = path.with_suffix(f".{os.getpid()}.partial")
    with open(partial, "w") as file:
        file.write(f"LUT_3D_SIZE {size}\n")
        np.savetxt(file, out, fmt="%.6f")
    os.replace(partial, path)


def serve():
    # Tables for a grade that is still being dragged: one request a line on stdin, one
    # answer on stdout, the process kept for the next. Starting Python and loading the
    # colour library is most of what a table costs, and a drag wants one every few
    # frames. An answer is a status byte, a little endian length, then either the
    # table as 32 bit floats (red fastest) or what went wrong.
    import struct

    out = sys.stdout.buffer
    for line in sys.stdin:
        try:
            payload = bake_table(json.loads(line)).astype("<f4").tobytes()
            status = b"+"
        except Exception as error:
            payload = str(error).encode()
            status = b"-"
        out.write(status + struct.pack("<I", len(payload)) + payload)
        out.flush()


if __name__ == "__main__":
    try:
        if sys.argv[1] == "serve":
            serve()
            sys.exit(0)
        if sys.argv[1] == "bake":
            for request in json.load(sys.stdin)["bakes"]:
                bake(request)
            sys.exit(0)
        frames, args = json.load(sys.stdin)
        render_stream(frames, args, sys.argv[1])
    except Exception as error:
        sys.exit(f"Managed color render failed: {error}")
