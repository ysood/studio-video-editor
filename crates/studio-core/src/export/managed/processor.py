"""A clip's colour as an unmanaged DaVinci Resolve project has it (DaVinci YRGB).

The numbers a file decodes to go through the clip's nodes in order, and what leaves the
last node is what goes in the file. Nothing is converted that a node does not convert:
a colour space transform says what the numbers are and what they become, a LUT maps
whatever reaches it, and a corrector works on what it is given.
"""

from functools import lru_cache
from pathlib import Path

import numpy as np
import PyOpenColorIO as ocio


# OpenColorIO is here for its grading tools and for reading LUT files, with an empty
# configuration: it manages no colour.
CONFIG = ocio.Config.CreateRaw()

# Colour spaces: each a set of primaries as CIE xy, all with a D65 white (0.3127,
# 0.3290), so no adaptation is needed between them.
#   Sony S-Gamut3.Cine and S-Gamut3: Sony, "Technical Summary for S-Gamut3.Cine/S-Log3
#   and S-Gamut3/S-Log3".
#   DaVinci Wide Gamut: Blackmagic Design, "DaVinci Wide Gamut Intermediate".
#   Rec.709: ITU-R BT.709.
D65 = (0.3127, 0.3290)
PRIMARIES = {
    "sGamut3Cine": ((0.766, 0.275), (0.225, 0.800), (0.089, -0.087)),
    "sGamut3": ((0.730, 0.280), (0.140, 0.855), (0.100, -0.050)),
    "daVinciWideGamut": ((0.8000, 0.3130), (0.1682, 0.9877), (0.0790, -0.1155)),
    "rec709": ((0.640, 0.330), (0.300, 0.600), (0.150, 0.060)),
}


def xyz_of(xy):
    x, y = xy
    return np.array([x / y, 1.0, (1 - x - y) / y])


@lru_cache(maxsize=None)
def rgb_to_xyz(space):
    # The normalised primary matrix of SMPTE RP 177: the primaries as columns, scaled
    # so that equal red, green and blue is the white.
    primaries = np.array([xyz_of(xy) for xy in PRIMARIES[space]]).T
    return primaries * np.linalg.solve(primaries, xyz_of(D65))


@lru_cache(maxsize=None)
def space_matrix(source, target):
    return (np.linalg.inv(rgb_to_xyz(target)) @ rgb_to_xyz(source)).astype(np.float32)


def mix(rgb, matrix):
    # Three channels through a matrix. macOS's Accelerate raises floating point flags
    # in a float matmul that mean nothing, and a worker's stderr is read as its error.
    with np.errstate(all="ignore"):
        return rgb @ matrix.T


# Gammas: each a pair of functions between a signal and the light it stands for.

# Sony S-Log3, from the same Technical Summary.
SLOG3_BREAK = 171.2102946929 / 1023


def slog3_decode(v):
    low = (v * 1023 - 95) * 0.01125000 / (171.2102946929 - 95)
    high = 10 ** ((np.maximum(v, SLOG3_BREAK) * 1023 - 420) / 261.5) * 0.19 - 0.01
    return np.where(v >= SLOG3_BREAK, high, low)


def slog3_encode(x):
    low = (x * (171.2102946929 - 95) / 0.01125000 + 95) / 1023
    high = (420 + np.log10((np.maximum(x, 0.01125000) + 0.01) / 0.19) * 261.5) / 1023
    return np.where(x >= 0.01125000, high, low)


# DaVinci Intermediate, from Blackmagic's paper.
DI_A, DI_B, DI_C, DI_M = 0.0075, 7.0, 0.07329248, 10.44426855
DI_LIN_CUT, DI_LOG_CUT = 0.00262409, 0.02740668


def intermediate_decode(v):
    high = 2 ** (np.maximum(v, DI_LOG_CUT) / DI_C - DI_B) - DI_A
    return np.where(v > DI_LOG_CUT, high, v / DI_M)


def intermediate_encode(x):
    high = (np.log2(np.maximum(x, DI_LIN_CUT) + DI_A) + DI_B) * DI_C
    return np.where(x > DI_LIN_CUT, high, x * DI_M)


# Cineon film log, Kodak's: 10 bit code 685 is white, 95 is black, 0.002 density a
# code and a gamma of 0.6, so 300 codes to a decade of light.
CINEON_BLACK = 10 ** ((95 - 685) / 300)


def cineon_decode(v):
    return (10 ** ((v * 1023 - 685) / 300) - CINEON_BLACK) / (1 - CINEON_BLACK)


def cineon_encode(x):
    light = np.maximum(x * (1 - CINEON_BLACK) + CINEON_BLACK, 1e-6)
    return (685 + 300 * np.log10(light)) / 1023


def power(exponent):
    # A display's gamma. Light below black is black; there is no signal for it.
    return (
        lambda v: np.maximum(v, 0) ** exponent,
        lambda x: np.maximum(x, 0) ** (1 / exponent),
    )


def srgb_decode(v):
    v = np.maximum(v, 0)
    return np.where(v <= 0.04045, v / 12.92, ((v + 0.055) / 1.055) ** 2.4)


def srgb_encode(x):
    x = np.maximum(x, 0)
    return np.where(x <= 0.0031308, x * 12.92, 1.055 * x ** (1 / 2.4) - 0.055)


# macOS shows Rec.709 video with a gamma of 1.961, which is what DaVinci Resolve's
# Rec.709-A is; a reference display's is 2.4 (ITU-R BT.1886).
MAC_VIDEO_GAMMA = 1.961
GAMMAS = {
    "sLog3": (slog3_decode, slog3_encode),
    "daVinciIntermediate": (intermediate_decode, intermediate_encode),
    "cineonFilmLog": (cineon_decode, cineon_encode),
    "rec709A": power(MAC_VIDEO_GAMMA),
    "gamma24": power(2.4),
    "srgb": (srgb_decode, srgb_encode),
}


def to_light(rgb, gamma):
    return np.asarray(GAMMAS[gamma][0](rgb), dtype=np.float32)


def to_signal(light, gamma):
    return np.asarray(GAMMAS[gamma][1](light), dtype=np.float32)


MIDDLE_GREY = 0.18

# DaVinci Resolve's default tone mapping, as measured. Blackmagic does not publish it.
# A render of an S-Log3 clip through Resolve's own colour space transform (DaVinci Wide
# Gamut / Intermediate to Rec.709 / Rec.709-A, tone mapping "DaVinci", adaptation 9) was
# compared with the light of the same shot, and a hyperbola fits it to within three
# levels in 255 on each channel from about a stop over middle grey to six over, which
# is what that bright shot held. Below that it is the same curve, unmeasured:
#     out = b * in / (in + a),  a = 1.15,  b = (max + a) / max
# where max is the most light the input's gamma can hold, which lands on the output's
# white. It is applied to each channel of the light in the output's colour space.
DAVINCI_KNEE = 1.15


def tone_map(light, white):
    if white <= 1:
        return light
    x = np.maximum(light, 0)
    return (white + DAVINCI_KNEE) / white * x / (x + DAVINCI_KNEE)


def color_space_transform(rgb, op):
    # The numbers read as the input colour space and gamma, written as the output's.
    light = to_light(rgb, op["inputGamma"])
    if op["inputSpace"] != op["outputSpace"]:
        light = mix(light, space_matrix(op["inputSpace"], op["outputSpace"]))
    if op["toneMapping"] == "daVinci":
        # Only where there is something to fit: into a gamma that holds at least as
        # much light as the input's (a camera's log into DaVinci Intermediate) nothing
        # is mapped, so it can be left on for every transform and acts on the way out.
        white = float(GAMMAS[op["inputGamma"]][0](np.float64(1.0)))
        holds = float(GAMMAS[op["outputGamma"]][0](np.float64(1.0)))
        if holds < white:
            light = tone_map(light, white)
    return to_signal(light, op["outputGamma"])


def finish(rgb, encoding):
    # Video is the numbers as they left the last node. An image file is read as sRGB
    # where video on a Mac is read with a gamma of 1.961, so a still is re-encoded to
    # look as the video does there.
    if encoding == "still":
        return to_signal(np.clip(rgb, 0, 1) ** MAC_VIDEO_GAMMA, "srgb")
    return rgb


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
def white_balance(kelvin, tint, space):
    # A von Kries adaptation in CAT02 space, complete (D = 1), from the named light to
    # the reference: what is that light's white becomes the reference's. As a matrix on
    # light in the timeline's colour space.
    source = CAT02 @ illuminant_xyz(kelvin, tint)
    target = CAT02 @ illuminant_xyz(REFERENCE_KELVIN, 0)
    adapt = np.linalg.inv(CAT02) @ np.diag(target / source) @ CAT02
    to_xyz = rgb_to_xyz(space)
    return (np.linalg.inv(to_xyz) @ adapt @ to_xyz).astype(np.float32)


# Lumetri's tone ranges, hue curves and range wheels are OpenColorIO's grading
# transforms in their log style, applied to the numbers that reach the corrector as
# every other tool is.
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


# Faded film's curve: grey is held, the top half is held from halfway between grey and
# white, and a full fade lifts the floor to 0.15.
FADE_FLOOR = 150


def faded_film(rgb, amount, gamma):
    # Faded film: the black end of a master curve raised, as a fade is made by hand,
    # with middle grey (where the timeline's gamma puts it) and the top half held. The
    # curve is the RGB curves' (Fritsch and Butland's monotone cubic). Lumetri's
    # Creative control, whose own maths Adobe does not publish.
    grey = round(float(GAMMAS[gamma][1](np.float64(MIDDLE_GREY))) * 1000)
    grey = min(max(grey, 100), 800)
    hold = (grey + 1000) // 2
    floor = round(FADE_FLOOR * amount / 1000)
    xp, yp = curve_table(((0, floor), (grey, grey), (hold, hold), (1000, 1000)))
    faded = np.interp(rgb, xp, yp) + np.minimum(rgb, 0) + np.maximum(rgb - 1, 0)
    return np.asarray(faded, dtype=np.float32)


def look_node(rgb, op):
    # A LUT maps the numbers that reach it, blended with the picture before it by its
    # intensity. A LUT node waiting for its file passes the picture through.
    if not op["intensity"] or not op.get("file"):
        return rgb
    file = op["file"]
    mapped = convert(rgb.copy(), file_processor(file["path"], file["sha256"]))
    if op["intensity"] < 1000:
        mapped = rgb + (mapped - rgb) * np.float32(op["intensity"] / 1000)
    return mapped


def serial_correct(rgb, timeline, op, histograms=None, key=None):
    # In Lumetri's order, top down: Basic Correction, Curves, Color Wheels, then the
    # log primaries Lumetri does not have. Everything works on the numbers as they
    # arrive, except exposure and white balance, which are defined on light: a stop
    # and a light's colour only mean what they say there, so those two go by what the
    # numbers are (`timeline`: the colour space and gamma they were last transformed to).
    balanced = op["temperature"] != REFERENCE_KELVIN or op["tint"]
    if op["exposure"] or balanced:
        light = to_light(rgb, timeline["gamma"])
        if op["exposure"]:
            light = light * np.float32(np.exp2(op["exposure"] / 1000))
        if balanced:
            light = mix(
                light, white_balance(op["temperature"], op["tint"], timeline["space"])
            )
        rgb = to_signal(light, timeline["gamma"])
    g = op["grade"]
    tone = op["tone"]
    # Contrast about the pivot.
    if g["contrast"] != 1000:
        pivot = op["pivot"] / 1000
        rgb = (rgb - pivot) * np.float32(g["contrast"] / 1000) + np.float32(pivot)
    # Highlights, shadows, whites and blacks: OpenColorIO's tone ranges.
    moved = tuple(
        (name, (1.0, 1.0, 1.0, tone_value(tone[name])))
        for name in ("highlights", "shadows", "whites", "blacks")
        if tone[name]
    )
    if moved:
        rgb = convert(rgb, tone_processor(moved))
    if tone["fadedFilm"]:
        rgb = faded_film(rgb, tone["fadedFilm"], timeline["gamma"])
    # Saturation by ASC CDL v1.2: Rec. 709 luma weights.
    if g["saturation"] != 1000:
        luma = (rgb @ REC709_LUMA)[..., None]
        rgb = luma + (rgb - luma) * np.float32(g["saturation"] / 1000)
    # Curves: RGB, then hue and saturation.
    if histograms is not None:
        record_histogram(sample_pixels(rgb), histograms, key)
    active_curves = [any(p["x"] != p["y"] for p in points) for points in op["curves"]]
    if any(active_curves):
        rgb = np.array(rgb, dtype=np.float32)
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
    curves = tuple(
        (key_, tuple((p["x"], p["y"]) for p in op["hueCurves"][key_]))
        for _, key_, _ in HUE_CURVES
        if op["hueCurves"][key_]
    )
    if curves:
        rgb = convert(rgb, hue_curve_processor(curves))
    # Color Wheels: shadows, midtones and highlights, each a colour and a level.
    ranges = tuple(
        (name, (*wheel_channels(w["hue"], w["strength"]), tone_value(w["level"])))
        for name, w in zip(("shadows", "midtones", "highlights"), op["rangeWheels"])
        if w["strength"] or w["level"]
    )
    if ranges:
        rgb = convert(rgb, tone_processor(ranges))
    # Log primaries: the ASC CDL offset, gamma with black and white held as Nuke's
    # Grade, and lift, gamma, gain and offset wheels.
    if g["brightness"] or g["gamma"] != 1000 or any(w["strength"] for w in op["wheels"]):
        rgb = rgb + np.float32(g["brightness"] / 1000)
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
                rgb = rgb + (1 - rgb) * delta * 0.25
            elif index == 1:
                rgb = np.sign(rgb) * np.abs(rgb) ** np.exp2(-delta)
            elif index == 2:
                rgb = rgb * np.exp2(delta)
            else:
                rgb = rgb + delta * 0.25
    return np.asarray(rgb, dtype=np.float32)


# The pivot of the older contrast effect, DaVinci Resolve's default.
EFFECT_PIVOT = 0.435


def grade(rgb, nodes, timeline, histograms=None, clip_id=""):
    # The nodes in order, each on what the one before it left. What the numbers are is
    # known from the last colour space transform they came through, which is what a
    # corrector's exposure and white balance go by; before any, it is the sequence's
    # timeline colour space. So a camera clip taken into DaVinci Wide Gamut and a phone
    # clip left in Rec.709 are each corrected as what they are.
    known = timeline
    for node in nodes:
        if not node["enabled"]:
            continue
        op = node["operation"]
        kind = op["type"]
        if kind == "conversion":
            rgb = color_space_transform(rgb, op)
            known = {"space": op["outputSpace"], "gamma": op["outputGamma"]}
        elif kind == "serial":
            rgb = serial_correct(
                rgb, known, op, histograms, f"{clip_id}/{node.get('id','')}"
            )
        elif kind == "look":
            rgb = look_node(rgb, op)
        elif kind == "lut":
            raise ValueError("Replace the legacy LUT with a LUT node before rendering")
        elif kind == "correction":
            # The older colour effect: contrast, brightness, gamma and saturation.
            g = op["grade"]
            rgb = (
                (rgb - EFFECT_PIVOT) * (g["contrast"] / 1000)
                + EFFECT_PIVOT
                + g["brightness"] / 1000
            )
            if g["gamma"] != 1000:
                rgb = np.sign(rgb) * np.abs(rgb) ** (1000 / g["gamma"])
            if g["saturation"] != 1000:
                luma = (rgb @ REC709_LUMA)[..., None]
                rgb = luma + (rgb - luma) * (g["saturation"] / 1000)
        elif kind == "curves":
            rgb = np.array(curve(rgb, op["master"]), dtype=np.float32)
            for i, name in enumerate(("red", "green", "blue")):
                rgb[..., i] = curve(rgb[..., i], op[name])
        elif kind == "balance":
            rgb = np.array(rgb, dtype=np.float32)
            for i in range(3):
                tone = {
                    band: op[band]["strength"]
                    * np.cos(np.deg2rad(op[band]["hue"] - 120 * i))
                    for band in ("shadows", "midtones", "highlights")
                }
                rgb[..., i] = curve(rgb[..., i], tone)
        else:
            raise ValueError(f"Unknown grade operation: {kind}")
        rgb = np.asarray(rgb, dtype=np.float32)
    return rgb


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
