"""Float ACES processors shared by stills, review and delivery."""

from functools import lru_cache
from pathlib import Path

import numpy as np
import PyOpenColorIO as ocio


CONFIG = ocio.Config.CreateFromBuiltinConfig("studio-config-v4.0.0_aces-v2.0_ocio-v2.5")
DISPLAY = "Rec.1886 Rec.709 - Display"
# BT.1886's reference display gamma, and the gamma macOS decodes Rec.709 (1-1-1) video
# with. Encoding for the second is what DaVinci Resolve calls Rec.709-A.
REFERENCE_GAMMA = 2.4
MAC_VIDEO_GAMMA = 1.961


def deliver(scene, encoding):
    # The finished picture in the numbers its file carries: sRGB for an image file,
    # BT.1886 video, or the same video re-encoded so that macOS, decoding it with
    # 1.961, shows the light a 2.4 display would.
    if encoding == "still":
        return convert(scene, display_transform(display="sRGB - Display"))
    rgb = convert(scene, display_transform())
    if encoding == "macVideo":
        rgb = np.clip(rgb, 0, 1) ** (REFERENCE_GAMMA / MAC_VIDEO_GAMMA)
    return rgb
VIEW = "ACES 2.0 - SDR 100 nits (Rec.709)"
SCENE_SPACES = {
    "acesCct": "ACEScct",
    "daVinciIntermediate": "DaVinci Intermediate WideGamut",
    "daVinciLinear": "Linear DaVinci WideGamut",
    "arriLogC4": "ARRI LogC4",
    "sonySLog3SGamut3": "S-Log3 S-Gamut3",
    "sonySLog3SGamut3Cine": "S-Log3 S-Gamut3.Cine",
}


@lru_cache(maxsize=32)
def conversion(source, destination):
    return CONFIG.getProcessor(source, destination).getDefaultCPUProcessor()


@lru_cache(maxsize=8)
def display_transform(inverse=False, display=DISPLAY):
    transform = ocio.DisplayViewTransform(src="ACEScg", display=display, view=VIEW)
    if inverse:
        transform.setDirection(ocio.TRANSFORM_DIR_INVERSE)
    return CONFIG.getProcessor(transform).getDefaultCPUProcessor()


def convert(rgb, processor):
    # PyOpenColorIO mutates contiguous f32 pixels in place.
    rgb = np.ascontiguousarray(rgb, dtype=np.float32)
    processor.applyRGB(rgb)
    return rgb


def curve(channel, tone):
    if not any(tone.values()):
        return channel
    y = np.array(
        [
            0,
            0.25 + tone["shadows"] / 5000,
            0.5 + tone["midtones"] / 5000,
            0.75 + tone["highlights"] / 5000,
            1,
        ]
    )
    # Natural cubic through the same five knots drawn by the curve inspector.
    slopes = np.diff(y)
    second = np.zeros(5)
    second[1:4] = np.linalg.solve(
        [[4, 1, 0], [1, 4, 1], [0, 1, 4]], 6 * np.diff(slopes)
    )
    index = np.minimum(np.floor(np.clip(channel, 0, 1) * 4).astype(np.int32), 3)
    t = channel * 4 - index
    u = 1 - t
    interpolated = (
        u * y[index]
        + t * y[index + 1]
        + ((u**3 - u) * second[index] + (t**3 - t) * second[index + 1]) / 6
    )
    return np.where((channel >= 0) & (channel <= 1), interpolated, channel)


@lru_cache(maxsize=128)
def curve_table(points):
    # Shape-preserving cubic Hermite interpolation with weighted harmonic tangents.
    x, y = np.asarray(points, dtype=np.float64).T / 1000
    h = np.diff(x)
    delta = np.diff(y) / h
    m = np.zeros(len(x))
    m[0], m[-1] = delta[0], delta[-1]
    for i in range(1, len(x) - 1):
        if delta[i - 1] * delta[i] > 0:
            w1, w2 = 2 * h[i] + h[i - 1], h[i] + 2 * h[i - 1]
            m[i] = (w1 + w2) / (w1 / delta[i - 1] + w2 / delta[i])
    # Include every allowed control point exactly, even for adjacent thousandths.
    grid = np.arange(16001) / 16000
    i = np.clip(np.searchsorted(x, grid, side="right") - 1, 0, len(x) - 2)
    t = (grid - x[i]) / h[i]
    u = 1 - t
    values = (
        (1 + 2 * t) * u * u * y[i]
        + t * u * u * h[i] * m[i]
        + t * t * (3 - 2 * t) * y[i + 1]
        - t * t * u * h[i] * m[i + 1]
    )
    return grid, values


def sample_pixels(rgb):
    h, w = rgb.shape[:2]
    return rgb[:: max(1, h // 128), :: max(1, w // 256)].copy()


def record_histogram(pixels, store, key):
    counts = np.array(
        [
            np.histogram(np.clip(pixels[..., i], 0, 1), bins=128, range=(0, 1))[0]
            for i in range(3)
        ]
    )
    density = np.log1p(counts)
    store[key] = (
        np.rint(density * 255 / max(1, density.max())).astype(np.uint8).tolist()
    )


def serial_correct(scene, space, op, histograms=None, key=None):
    gains = np.array(
        [op["warmth"] + op["tint"] / 2, -op["tint"], -op["warmth"] + op["tint"] / 2],
        dtype=np.float32,
    )
    if op["exposure"] or gains.any():
        scene *= np.exp2((gains + op["exposure"]) / 1000)
    g = op["grade"]
    if g["saturation"] != 1000:
        luma = scene @ np.array([0.27222872, 0.67408177, 0.05368952], dtype=np.float32)
        scene = luma[..., None] + (scene - luma[..., None]) * (g["saturation"] / 1000)
    active_curves = [any(p["x"] != p["y"] for p in points) for points in op["curves"]]
    if (
        g["contrast"] == g["gamma"] == 1000
        and not g["brightness"]
        and not any(w["strength"] for w in op["wheels"])
        and not any(active_curves)
    ):
        if histograms is not None:
            record_histogram(
                lut_domain(sample_pixels(scene), space, False), histograms, key
            )
        return scene
    rgb = lut_domain(scene, space, False)
    pivot = op["pivot"] / 1000
    rgb = (rgb - pivot) * (g["contrast"] / 1000) + pivot + g["brightness"] / 1000
    if g["gamma"] != 1000:
        rgb = np.sign(rgb) * np.abs(rgb) ** (1000 / g["gamma"])
    for index, wheel in enumerate(op["wheels"]):
        if not wheel["strength"]:
            continue
        delta = (
            wheel["strength"]
            / 1000
            * np.cos(np.deg2rad(wheel["hue"] - np.array([0, 120, 240])))
        ).astype(np.float32)
        if index == 0:
            rgb += (1 - rgb) * delta * 0.25
        elif index == 1:
            rgb = np.sign(rgb) * np.abs(rgb) ** np.exp2(-delta)
        elif index == 2:
            rgb *= np.exp2(delta)
        else:
            rgb += delta * 0.25
    if histograms is not None:
        record_histogram(sample_pixels(rgb), histograms, key)
    for index, active in enumerate(active_curves):
        if active:
            channel = rgb if index == 0 else rgb[..., index - 1]
            points = op["curves"][index]
            xp, yp = curve_table(tuple((p["x"], p["y"]) for p in points))
            # Preserve headroom using the endpoint offset beyond the drawn interval.
            channel[...] = (
                np.interp(channel, xp, yp)
                + np.minimum(channel, 0)
                + np.maximum(channel - 1, 0)
            )
    return lut_domain(rgb, space, True)


def grade(scene, nodes, source="acesCct", histograms=None, clip_id=""):
    # Keep scene-linear pixels between nodes. Matching boundary transforms cancel
    # analytically until a tool actually needs values in the declared encoding.
    enabled = [node for node in nodes if node["enabled"]]
    domain = (
        source
        if enabled and enabled[0]["operation"]["type"] == "conversion"
        else "acesCct"
    )
    for node in enabled:
        op = node["operation"]
        kind = op["type"]
        if kind == "conversion":
            if op["input"] and op["input"] != domain:
                encoded = lut_domain(scene, domain, False)
                scene = lut_domain(encoded, op["input"], True)
            domain = op["output"]
            continue
        if kind == "serial":
            scene = serial_correct(
                scene, domain, op, histograms, f"{clip_id}/{node.get('id','')}"
            )
            if op.get("look"):
                scene = apply_look(scene, op["look"])
            continue
        if kind == "lut":
            raise ValueError(
                "Assign the input and output spaces of the legacy LUT before managed rendering"
            )
        log = convert(scene, conversion("ACEScg", "ACEScct"))
        if kind == "correction":
            g = op["grade"]
            pivot = 0.4135884  # ACEScct value of scene-linear 18% grey.
            log = (
                (log - pivot) * (g["contrast"] / 1000) + pivot + g["brightness"] / 1000
            )
            if g["gamma"] != 1000:
                log = np.sign(log) * np.abs(log) ** (1000 / g["gamma"])
            if g["saturation"] != 1000:
                linear = convert(log, conversion("ACEScct", "ACEScg"))
                luma = linear @ np.array(
                    [0.27222872, 0.67408177, 0.05368952], dtype=np.float32
                )
                scene = luma[..., None] + (linear - luma[..., None]) * (
                    g["saturation"] / 1000
                )
                continue
        elif kind == "curves":
            log = np.asarray(curve(log, op["master"]), dtype=np.float32)
            for i, name in enumerate(("red", "green", "blue")):
                log[..., i] = curve(log[..., i], op[name])
        elif kind == "balance":
            for i in range(3):
                tone = {
                    band: op[band]["strength"]
                    * np.cos(np.deg2rad(op[band]["hue"] - 120 * i))
                    for band in ("shadows", "midtones", "highlights")
                }
                log[..., i] = curve(log[..., i], tone)
        else:
            raise ValueError(f"Unknown grade operation: {kind}")
        scene = convert(log, conversion("ACEScct", "ACEScg"))
    return scene


def lut_domain(scene, space, inverse):
    if space == "acesCg":
        return scene
    if space == "rec709A":
        # Rec.709-A is BT.1886 video re-encoded for a 1.961 decode, so its numbers are
        # BT.1886's through one power, either way.
        exponent = REFERENCE_GAMMA / MAC_VIDEO_GAMMA
        if inverse:
            video = np.clip(scene, 0, 1) ** (1 / exponent)
            return convert(video, display_transform(inverse=True))
        video = np.clip(convert(scene, display_transform()), 0, 1)
        return video**exponent
    if space in ("finishedRec709", "srgbGraphic"):
        display = DISPLAY if space == "finishedRec709" else "sRGB - Display"
        return convert(scene, display_transform(inverse=inverse, display=display))
    name = SCENE_SPACES[space]
    return convert(
        scene, conversion(name, "ACEScg") if inverse else conversion("ACEScg", name)
    )


@lru_cache(maxsize=64)
def file_processor(path, digest):
    import hashlib
    from tempfile import TemporaryDirectory

    data = Path(path).read_bytes()
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"LUT contents changed: {path}")
    with TemporaryDirectory() as directory:
        snapshot = Path(directory) / (digest + Path(path).suffix)
        snapshot.write_bytes(data)
        transform = ocio.FileTransform(
            src=str(snapshot), interpolation=ocio.INTERP_TETRAHEDRAL
        )
        return CONFIG.getProcessor(transform).getDefaultCPUProcessor()


def apply_look(scene, op):
    rgb = lut_domain(scene, op["input"], False)
    rgb = convert(rgb, file_processor(op["path"], op["sha256"]))
    return lut_domain(rgb, op["output"], True)
