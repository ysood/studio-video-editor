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


# White balance, from published constants only.
# ACEScg (AP1) to CIE XYZ: Academy S-2014-004. Its second row is AP1's luminance.
AP1_TO_XYZ = np.array(
    [
        [0.6624541811, 0.1340042065, 0.1561876870],
        [0.2722287168, 0.6740817658, 0.0536895174],
        [-0.0055746495, 0.0040607335, 1.0103391003],
    ]
)
XYZ_TO_AP1 = np.linalg.inv(AP1_TO_XYZ)
# CIECAM02's chromatic adaptation space: CIE 159:2004.
CAT02 = np.array(
    [
        [0.7328, 0.4296, -0.1624],
        [-0.7036, 1.6975, 0.0061],
        [0.0030, 0.0136, 0.9834],
    ]
)
# A temperature names the light a shot is corrected from; at this one nothing changes.
REFERENCE_KELVIN = 6500
# Tint in Adobe's units (Lightroom, Camera Raw, the DNG SDK): 3000 to one unit of Duv,
# the distance off the Planckian locus in CIE 1960 uv. Positive is magenta.
TINT_PER_DUV = 3000
# ASC CDL v1.2 saturation weighs the channels by Rec. 709 luma (ITU-R BT.709).
REC709_LUMA = np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)


def planckian_uv(kelvin):
    # The Planckian locus in CIE 1960 uv: Krystek's rational approximation (1985),
    # good to about 1e-4 between 1000 K and 15000 K.
    t = float(kelvin)
    u = (0.860117757 + 1.54118254e-4 * t + 1.28641212e-7 * t * t) / (
        1 + 8.42420235e-4 * t + 7.08145163e-7 * t * t
    )
    v = (0.317398726 + 4.22806245e-5 * t + 4.20481691e-8 * t * t) / (
        1 - 2.89741816e-5 * t + 1.61456053e-7 * t * t
    )
    return np.array([u, v])


def illuminant_xyz(kelvin, tint):
    # A light's white, Y = 1: on the locus at its temperature, then off it along the
    # isotemperature line (the locus's normal), green side positive in Duv. A positive
    # tint names a greener light, so correcting for it leaves the picture more magenta,
    # which is the way Adobe's tint slider moves a picture.
    uv = planckian_uv(kelvin)
    step = 1.0
    tangent = planckian_uv(kelvin + step) - planckian_uv(kelvin - step)
    normal = np.array([-tangent[1], tangent[0]])
    normal /= np.linalg.norm(normal)
    if normal[1] < 0:
        normal = -normal
    u, v = uv + normal * (tint / TINT_PER_DUV)
    x, y = 3 * u / (2 * u - 8 * v + 4), 2 * v / (2 * u - 8 * v + 4)
    return np.array([x / y, 1.0, (1 - x - y) / y])


@lru_cache(maxsize=256)
def white_balance(kelvin, tint):
    # A von Kries adaptation in CAT02 space, complete (D = 1), from the named light to
    # the reference: what is that light's white becomes the reference's. As a matrix on
    # scene-linear AP1.
    source = CAT02 @ illuminant_xyz(kelvin, tint)
    target = CAT02 @ illuminant_xyz(REFERENCE_KELVIN, 0)
    adapt = np.linalg.inv(CAT02) @ np.diag(target / source) @ CAT02
    return (XYZ_TO_AP1 @ adapt @ AP1_TO_XYZ).astype(np.float32)


# Lumetri's tone ranges, hue curves and range wheels are OpenColorIO's grading
# transforms in their log style, which is made for ACEScct values: applied there
# whatever the working space, so a slider means the same in every one.
TONE_RANGE = 0.8  # OpenColorIO allows each range 0.2 to 1.8 about 1.


def tone_value(tenths):
    # -100 to 100 shown, -1000 to 1000 stored, spanning OpenColorIO's whole range.
    return 1 + TONE_RANGE * tenths / 1000


@lru_cache(maxsize=256)
def tone_processor(ranges):
    # ranges: ((name, (red, green, blue, master)), ...) for the ranges that move.
    value = ocio.GradingTone(ocio.GRADING_LOG)
    for name, (red, green, blue, master) in ranges:
        current = getattr(value, name)
        current.red, current.green, current.blue, current.master = red, green, blue, master
        setattr(value, name, current)
    value.validate()
    transform = ocio.GradingToneTransform(value, ocio.GRADING_LOG)
    return CONFIG.getProcessor(transform).getDefaultCPUProcessor()


HUE_CURVES = (
    ("hue_sat", "hueSat", ocio.HUE_SAT),
    ("hue_hue", "hueHue", ocio.HUE_HUE),
    ("hue_lum", "hueLum", ocio.HUE_LUM),
    ("lum_sat", "lumSat", ocio.LUM_SAT),
    ("sat_sat", "satSat", ocio.SAT_SAT),
)


PERIODIC = ("hueSat", "hueHue", "hueLum")
NEUTRAL = 500


def held_flat(points):
    # Around the hue circle OpenColorIO's spline overshoots across a long stretch
    # between two points, so a bend at red would reach into green and blue. Where two
    # neighbouring points both change nothing, neutral points every sixth of a turn
    # keep the stretch between them flat, as it is drawn.
    points = sorted(points, key=lambda p: p["x"])
    held = []
    for i, a in enumerate(points):
        held.append(a)
        b = points[(i + 1) % len(points)]
        gap = (b["x"] - a["x"]) % 1000 or 1000
        if a["y"] == NEUTRAL and b["y"] == NEUTRAL and gap > 1000 / 6:
            steps = int(np.ceil(gap / (1000 / 6)))
            for k in range(1, steps):
                held.append({"x": (a["x"] + gap * k / steps) % 1000, "y": NEUTRAL})
    return sorted(held, key=lambda p: p["x"])


def hue_curve_points(key, points):
    # Stored: 0 to 1000 across, 0 to 1000 up with 500 changing nothing. OpenColorIO's
    # own: a gain for the saturation and luma curves, an absolute hue for hue against
    # hue, an absolute saturation for saturation against saturation.
    if key in PERIODIC:
        points = held_flat(points)
    flat = []
    for p in points:
        x, up = p["x"] / 1000, p["y"] / 1000
        if key == "hueHue":
            y = x + (up - 0.5)
        elif key == "satSat":
            y = x * up * 2
        else:
            y = up * 2
        flat += [x, y]
    return flat


@lru_cache(maxsize=128)
def hue_curve_processor(curves):
    value = ocio.GradingHueCurve(ocio.GRADING_LOG)
    for name, key, kind in HUE_CURVES:
        points = dict(curves).get(key)
        if points:
            flat = hue_curve_points(key, [{"x": x, "y": y} for x, y in points])
            setattr(value, name, ocio.GradingBSplineCurve(flat, kind))
    value.validate()
    transform = ocio.GradingHueCurveTransform(value, ocio.GRADING_LOG)
    return CONFIG.getProcessor(transform).getDefaultCPUProcessor()


def wheel_channels(hue, strength):
    # A wheel's colour as gains on red, green and blue about 1: strength along the hue,
    # each channel by the cosine of its angle from it. This mapping is the app's own,
    # as every grading tool's wheel mapping is its own.
    angle = np.deg2rad(hue - np.array([0, 120, 240]))
    return tuple(float(v) for v in 1 + TONE_RANGE * strength / 1000 * np.cos(angle))


def in_acescct(scene, apply):
    log = convert(scene, conversion("ACEScg", "ACEScct"))
    apply(log)
    return convert(log, conversion("ACEScct", "ACEScg"))


# Faded film's curve, in thousandths of ACEScct: 18% grey is 0.4136 there, the top
# half is held from halfway between grey and white, and a full fade lifts the floor to
# a quarter.
ACESCCT_GREY = 414
FADE_HOLD = 707
FADE_FLOOR = 250


@lru_cache(maxsize=64)
def vibrance_processor(amount):
    # Vibrance: saturation that moves muted colours more than saturated ones, as an
    # OpenColorIO Sat vs Sat curve, s -> s * (1 + v * (1 - s)).
    xs = np.linspace(0, 1, 9)
    flat = [v for x in xs for v in (float(x), float(x * (1 + amount * (1 - x))))]
    value = ocio.GradingHueCurve(ocio.GRADING_LOG)
    value.sat_sat = ocio.GradingBSplineCurve(flat, ocio.SAT_SAT)
    value.validate()
    transform = ocio.GradingHueCurveTransform(value, ocio.GRADING_LOG)
    return CONFIG.getProcessor(transform).getDefaultCPUProcessor()


def creative(scene, space, op):
    # Lumetri's Creative section, in its order. Adobe publishes none of it, so each
    # control is built from the published parts above and named for what it is.
    c = op["creative"]
    # The look, blended with the picture before it in the look's own output encoding.
    if op.get("look") and c["intensity"]:
        look = op["look"]
        graded = apply_look(scene.copy(), look)
        if c["intensity"] < 1000:
            k = np.float32(c["intensity"] / 1000)
            before = lut_domain(scene.copy(), look["output"], False)
            after = lut_domain(graded, look["output"], False)
            graded = lut_domain(before + (after - before) * k, look["output"], True)
        scene = graded
    # Faded film: the black end of a master curve raised, as a fade is made by hand,
    # with grey and the top half held, on ACEScct values whatever the working space.
    # The curve is the RGB curves' (Fritsch and Butland's monotone cubic).
    if c["fadedFilm"]:
        floor = round(FADE_FLOOR * c["fadedFilm"] / 1000)
        xp, yp = curve_table(((0, floor), (ACESCCT_GREY, ACESCCT_GREY), (FADE_HOLD, FADE_HOLD), (1000, 1000)))

        def fade(log):
            log[...] = np.interp(log, xp, yp) + np.minimum(log, 0) + np.maximum(log - 1, 0)

        scene = in_acescct(scene, fade)
    if c["vibrance"]:
        scene = in_acescct(scene, vibrance_processor(c["vibrance"] / 1000).applyRGB)
    # A second saturation, by ASC CDL v1.2 as the first.
    if c["saturation"] != 1000:
        rgb = lut_domain(scene, space, False)
        luma = (rgb @ REC709_LUMA)[..., None]
        rgb = luma + (rgb - luma) * np.float32(c["saturation"] / 1000)
        scene = lut_domain(rgb, space, True)
    # Shadow and highlight tints: OpenColorIO's shadows and highlights ranges per
    # channel, the balance weighing one against the other.
    balance = c["tintBalance"] / 1000
    tints = tuple(
        (name, (*wheel_channels(w["hue"], w["strength"] * weight), 1.0))
        for name, w, weight in (
            ("shadows", c["shadowTint"], min(1.0, 1 - balance)),
            ("highlights", c["highlightTint"], min(1.0, 1 + balance)),
        )
        if w["strength"] and weight
    )
    if tints:
        scene = in_acescct(scene, tone_processor(tints).applyRGB)
    return scene


def serial_correct(scene, space, op, histograms=None, key=None):
    # In Lumetri's order, top down: Basic Correction, Curves, Color Wheels, then the
    # log primaries Lumetri does not have.
    # Basic: in scene-linear light, where a stop and a light's colour mean what they
    # say, exposure, then white balance.
    if op["exposure"]:
        scene *= np.float32(np.exp2(op["exposure"] / 1000))
    if op["temperature"] != REFERENCE_KELVIN or op["tint"]:
        scene = scene @ white_balance(op["temperature"], op["tint"]).T
    g = op["grade"]
    tone = op["tone"]
    # Contrast about the pivot, on the working space's log values.
    if g["contrast"] != 1000:
        rgb = lut_domain(scene, space, False)
        pivot = op["pivot"] / 1000
        rgb = (rgb - pivot) * (g["contrast"] / 1000) + pivot
        scene = lut_domain(rgb, space, True)
    # Highlights, shadows, whites and blacks: OpenColorIO's tone ranges.
    moved = tuple(
        (name, (1.0, 1.0, 1.0, tone_value(tone[name])))
        for name in ("highlights", "shadows", "whites", "blacks")
        if tone[name]
    )
    if moved:
        scene = in_acescct(scene, tone_processor(moved).applyRGB)
    # Saturation by ASC CDL v1.2: Rec. 709 luma weights on the working space's values.
    if g["saturation"] != 1000:
        rgb = lut_domain(scene, space, False)
        luma = (rgb @ REC709_LUMA)[..., None]
        rgb = luma + (rgb - luma) * np.float32(g["saturation"] / 1000)
        scene = lut_domain(rgb, space, True)
    scene = creative(scene, space, op)
    # Curves: RGB on the working space's values, then hue and saturation.
    active_curves = [any(p["x"] != p["y"] for p in points) for points in op["curves"]]
    if histograms is not None:
        record_histogram(lut_domain(sample_pixels(scene), space, False), histograms, key)
    if any(active_curves):
        rgb = lut_domain(scene, space, False)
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
        scene = lut_domain(rgb, space, True)
    curves = tuple(
        (key_, tuple((p["x"], p["y"]) for p in op["hueCurves"][key_]))
        for _, key_, _ in HUE_CURVES
        if op["hueCurves"][key_]
    )
    if curves:
        scene = in_acescct(scene, hue_curve_processor(curves).applyRGB)
    # Color Wheels: shadows, midtones and highlights, each a colour and a level.
    ranges = tuple(
        (name, (*wheel_channels(w["hue"], w["strength"]), tone_value(w["level"])))
        for name, w in zip(("shadows", "midtones", "highlights"), op["rangeWheels"])
        if w["strength"] or w["level"]
    )
    if ranges:
        scene = in_acescct(scene, tone_processor(ranges).applyRGB)
    # Log primaries: the ASC CDL offset, gamma with black and white held as Nuke's
    # Grade, and lift, gamma, gain and offset wheels.
    if g["brightness"] or g["gamma"] != 1000 or any(w["strength"] for w in op["wheels"]):
        rgb = lut_domain(scene, space, False) + np.float32(g["brightness"] / 1000)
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
        scene = lut_domain(rgb, space, True)
    return scene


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
