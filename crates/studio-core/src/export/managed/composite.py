from PIL import Image, ImageDraw, ImageFont


def image_plane(values):
    return Image.fromarray(np.asarray(values, dtype=np.float32))


def transform_at(clip, frame):
    keys = clip["keyframes"]
    if not keys:
        return clip["transform"], None
    if frame <= keys[0]["at"]:
        return keys[0]["transform"], keys[0]["color"]
    for a, b in zip(keys, keys[1:]):
        if frame <= b["at"]:
            t = (frame - a["at"]) / (b["at"] - a["at"])
            if a["ease"] == "smooth":
                t = t * t * (3 - 2 * t)

            def mix(left, right):
                if isinstance(left, dict):
                    return {key: mix(val, right[key]) for key, val in left.items()}
                return round(left + t * (right - left)) if left is not None else None

            return mix(a["transform"], b["transform"]), mix(a["color"], b["color"])
    return keys[-1]["transform"], keys[-1]["color"]


def resample(scene, alpha, transform, width, height, angle):
    # Warp premultiplied linear light and coverage together to keep transparent edges clean.
    h, w = alpha.shape[:2]
    sx, sy = transform["scale"]["x"] / 1000, transform["scale"]["y"] / 1000
    fit = min(width / w, height / h)
    degrees = transform["rotation"] / 1000 + angle
    if (w, h, sx, sy, degrees) == (width, height, 1, 1, 0) and transform[
        "anchor"
    ] == transform["position"]:
        return scene, alpha
    if sx == sy == 1 and degrees == 0 and transform["anchor"] == transform["position"]:
        # The resize path includes all the source samples contributing to an output pixel.
        fw, fh = max(1, round(w * fit)), max(1, round(h * fit))

        def resize(plane):
            return np.asarray(
                image_plane(plane).resize((fw, fh), Image.Resampling.BILINEAR)
            )

        coverage = resize(alpha[..., 0])[..., None]
        fitted = np.stack(
            [resize(scene[..., i] * alpha[..., 0]) for i in range(3)], axis=-1
        )
        np.divide(fitted, coverage, out=fitted, where=coverage > 0)
        if (fw, fh) == (width, height):
            return fitted, coverage
        x, y = (width - fw) // 2, (height - fh) // 2
        result = np.zeros((height, width, 3), dtype=np.float32)
        mask = np.zeros((height, width, 1), dtype=np.float32)
        result[y : y + fh, x : x + fw], mask[y : y + fh, x : x + fw] = fitted, coverage
        return result, mask
    radians = np.deg2rad(degrees)
    c, s = np.cos(radians), np.sin(radians)
    px = width / 2 + transform["position"]["x"] / 1000
    py = height / 2 + transform["position"]["y"] / 1000
    ax = w / 2 + transform["anchor"]["x"] / (1000 * fit)
    ay = h / 2 + transform["anchor"]["y"] / (1000 * fit)
    a, b = c / (fit * sx), s / (fit * sx)
    d, e = -s / (fit * sy), c / (fit * sy)
    matrix = (a, b, ax - a * px - b * py, d, e, ay - d * px - e * py)

    def warp(plane):
        return np.asarray(
            image_plane(plane).transform(
                (width, height),
                Image.Transform.AFFINE,
                matrix,
                Image.Resampling.BILINEAR,
            ),
            dtype=np.float32,
        )

    coverage = np.clip(warp(alpha[..., 0]), 0, 1)[..., None]
    premul = np.stack([warp(scene[..., i] * alpha[..., 0]) for i in range(3)], axis=-1)
    return np.divide(premul, coverage, out=premul, where=coverage > 0), coverage


def mask_coverage(effect, w, h):
    x, y = np.ogrid[:h, :w][::-1]
    u, v = x / w, y / h
    if effect["shape"] == "polygon":
        inside = np.zeros((h, w), dtype=bool)
        pts = effect["points"]
        for a, b in zip(pts, pts[1:] + pts[:1]):
            if a["y"] == b["y"]:
                continue
            inside ^= ((a["y"] > v * 1000) != (b["y"] > v * 1000)) & (
                u * 1000
                < a["x"] + (v * 1000 - a["y"]) * (b["x"] - a["x"]) / (b["y"] - a["y"])
            )
        cover = inside.astype(np.float32)
    else:
        dx = np.abs(u * 1000 - effect["x"]) * 2 / effect["width"]
        dy = np.abs(v * 1000 - effect["y"]) * 2 / effect["height"]
        distance = (
            np.hypot(dx, dy) if effect["shape"] == "ellipse" else np.maximum(dx, dy)
        )
        cover = (
            np.clip((1 - distance) * 1000 / effect["feather"], 0, 1)
            if effect["feather"]
            else distance <= 1
        )
    return np.asarray(1 - cover if effect["invert"] else cover, dtype=np.float32)[
        ..., None
    ]


@lru_cache(maxsize=32)
def lettering(text, size, font_path, x, y, w, h, plate):
    font = (
        ImageFont.truetype(font_path, size)
        if font_path
        else ImageFont.load_default(size)
    )
    mask = Image.new("L", (w, h))
    draw = ImageDraw.Draw(mask)
    spacing = round(size * 0.2)
    l, t, r, b = draw.multiline_textbbox((0, 0), text, font=font, spacing=spacing)
    left, top = (w - (r - l)) * x / 1000, (h - (b - t)) * y / 1000
    draw.multiline_text((left - l, top - t), text, fill=255, font=font, spacing=spacing)
    box = Image.new("L", (w, h))
    if plate:
        border = max(1, round(size * 0.3))
        ImageDraw.Draw(box).rectangle(
            (left - border, top - border, left + r - l + border, top + b - t + border),
            fill=round(255 * plate / 1000),
        )
    return tuple(np.asarray(m, dtype=np.float32)[..., None] / 255 for m in (mask, box))


def composite_title(scene, alpha, effect, font, sequence_height):
    h, w = scene.shape[:2]
    glyph, box = lettering(
        effect["text"],
        max(1, round(sequence_height * effect["size"] / 1000)),
        font,
        effect["x"],
        effect["y"],
        w,
        h,
        effect["plate"],
    )
    color = np.array(
        [[[effect["color"][key] / 255 for key in ("r", "g", "b")]]], dtype=np.float32
    )
    affected = (glyph[..., 0] + box[..., 0]) > 0
    if not affected.any():
        return scene, alpha
    # Render covered pixels in display-linear light so antialiased text retains its authored color.
    display = lut_domain(scene[affected], "srgbGraphic", False)

    def linear(values):
        return np.where(
            values <= 0.04045,
            values / 12.92,
            ((np.maximum(values, 0) + 0.055) / 1.055) ** 2.4,
        )

    ink = linear(color.reshape(3))
    glyph, box = glyph[affected], box[affected]
    coverage = alpha[affected]
    premul = linear(display) * coverage * (1 - box)
    coverage = box + coverage * (1 - box)
    premul = ink * glyph + premul * (1 - glyph)
    coverage = glyph + coverage * (1 - glyph)
    light = np.divide(premul, coverage, out=premul, where=coverage > 0)
    encoded = np.where(
        light <= 0.0031308,
        12.92 * light,
        1.055 * np.maximum(light, 0) ** (1 / 2.4) - 0.055,
    )
    scene[affected] = lut_domain(encoded, "srgbGraphic", True)
    alpha = alpha.copy()
    alpha[affected] = coverage
    return scene, alpha


def gaussian(scene, sigma):
    # Three box passes approximate a Gaussian with work independent of the radius.
    box = np.sqrt(4 * sigma * sigma + 1)
    lower = max(1, int(box) // 2 * 2 - 1 if int(box) % 2 == 0 else int(box))
    upper = lower + 2
    count = round(
        (12 * sigma * sigma - 3 * lower * lower - 12 * lower - 9) / (-4 * lower - 4)
    )
    for length in [lower] * count + [upper] * (3 - count):
        if length < 2:
            continue
        radius = length // 2
        for axis in (0, 1):
            pad = [(0, 0)] * 3
            pad[axis] = (radius + 1, radius)
            sums = np.cumsum(
                np.pad(scene, pad, mode="edge"), axis=axis, dtype=np.float64
            )
            a, b = [slice(None)] * 3, [slice(None)] * 3
            a[axis], b[axis] = slice(length, None), slice(None, -length)
            scene = np.asarray(
                (sums[tuple(a)] - sums[tuple(b)]) / length, dtype=np.float32
            )
    return scene


def apply_effects(
    scene, alpha, clip, dynamic_grade, font, target_height, profile, histograms
):
    def one(operation):
        return grade(scene, [{"enabled": True, "operation": operation}])

    for effect in clip["effects"]:
        kind = effect["type"]
        if kind == "color":
            scene = one({"type": "correction", "grade": effect})
        elif kind == "curves":
            scene = one(
                {
                    **effect,
                    "master": {
                        band: effect[band]
                        for band in ("shadows", "midtones", "highlights")
                    },
                }
            )
        elif kind == "blur" and effect["radius"]:
            scene = gaussian(scene, effect["radius"] / 1000)
        elif kind == "sharpen" and effect["amount"]:
            scene = scene + (scene - gaussian(scene, 1.0)) * (effect["amount"] / 1000)
    if dynamic_grade:
        scene = one({"type": "correction", "grade": dynamic_grade})
    scene = grade(scene, clip["colorNodes"], profile, histograms, clip["id"])
    for effect in clip["effects"]:
        if effect["type"] == "chromaKey":
            encoded = convert(scene.copy(), display_transform())
            key = np.array(
                [effect["color"][k] / 255 for k in ("r", "g", "b")], dtype=np.float32
            )
            diff = encoded - key
            y = diff @ np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)
            distance = np.hypot(
                (diff[..., 2] - y) / 1.8556, (diff[..., 0] - y) / 1.5748
            )
            ramp = distance - effect["similarity"] / 1000
            coverage = (
                np.clip(ramp / (effect["blend"] / 1000), 0, 1)
                if effect["blend"]
                else ramp > 0
            )
            alpha = alpha * coverage[..., None]
        elif effect["type"] == "mask":
            alpha = alpha * mask_coverage(effect, scene.shape[1], scene.shape[0])
        elif effect["type"] == "text":
            scene, alpha = composite_title(scene, alpha, effect, font, target_height)
    return scene, alpha
