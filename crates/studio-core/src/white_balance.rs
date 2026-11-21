//! White balance in kelvin and tint, for the parts of the core that have to reason about
//! it without running the colour worker: the range a temperature and tint may take, and
//! the version 18 migration from the channel gains that came before.
//!
//! The locus, the adaptation and the tint scale are published and are the ones
//! `processor.py` uses. The worker adapts light in the timeline's colour space; the
//! migration here works in the AP1 primaries the old gains were applied in:
//! - AP1 to XYZ: Academy S-2014-004.
//! - The CAT02 chromatic adaptation matrix: CIE 159:2004 (CIECAM02).
//! - The Planckian locus in CIE 1960 uv: Krystek's approximation (1985), good to about
//!   1e-4 from 1000 K to 15000 K.
//! - Tint in Adobe's units (Lightroom, Camera Raw, the DNG SDK): 3000 to one unit of
//!   Duv, positive magenta.
//!
//! A temperature and tint name the light a shot is corrected from. A von Kries
//! adaptation in CAT02 space carries that light's white to the reference's, 6500 K on
//! the locus, so at 6500 K and no tint nothing changes.

type Matrix = [[f64; 3]; 3];
type Vector = [f64; 3];

pub const REFERENCE_KELVIN: i32 = 6500;
pub const KELVIN_RANGE: std::ops::RangeInclusive<i32> = 1000..=15000;
pub const TINT_RANGE: std::ops::RangeInclusive<i32> = -150..=150;
const TINT_PER_DUV: f64 = 3000.0;

const AP1_TO_XYZ: Matrix = [
    [0.6624541811, 0.1340042065, 0.1561876870],
    [0.2722287168, 0.6740817658, 0.0536895174],
    [-0.0055746495, 0.0040607335, 1.0103391003],
];
const CAT02: Matrix = [
    [0.7328, 0.4296, -0.1624],
    [-0.7036, 1.6975, 0.0061],
    [0.0030, 0.0136, 0.9834],
];

fn apply(m: &Matrix, v: Vector) -> Vector {
    [0, 1, 2].map(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    [0, 1, 2].map(|r| [0, 1, 2].map(|c| (0..3).map(|k| a[r][k] * b[k][c]).sum()))
}

fn inverse(m: &Matrix) -> Matrix {
    let [[a, b, c], [d, e, f], [g, h, i]] = *m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    [
        [
            (e * i - f * h) / det,
            (c * h - b * i) / det,
            (b * f - c * e) / det,
        ],
        [
            (f * g - d * i) / det,
            (a * i - c * g) / det,
            (c * d - a * f) / det,
        ],
        [
            (d * h - e * g) / det,
            (b * g - a * h) / det,
            (a * e - b * d) / det,
        ],
    ]
}

/// The Planckian locus at a temperature, in CIE 1960 uv.
pub fn planckian_uv(kelvin: f64) -> [f64; 2] {
    let t = kelvin;
    let u = (0.860117757 + 1.54118254e-4 * t + 1.28641212e-7 * t * t)
        / (1.0 + 8.42420235e-4 * t + 7.08145163e-7 * t * t);
    let v = (0.317398726 + 4.22806245e-5 * t + 4.20481691e-8 * t * t)
        / (1.0 - 2.89741816e-5 * t + 1.61456053e-7 * t * t);
    [u, v]
}

/// The unit normal to the locus at a temperature, on its green side.
fn normal(kelvin: f64) -> [f64; 2] {
    let [u0, v0] = planckian_uv(kelvin - 1.0);
    let [u1, v1] = planckian_uv(kelvin + 1.0);
    let (du, dv) = (u1 - u0, v1 - v0);
    let length = du.hypot(dv);
    let n = [-dv / length, du / length];
    if n[1] < 0.0 {
        [-n[0], -n[1]]
    } else {
        n
    }
}

/// A light's white in XYZ, Y = 1: on the locus, then off it along its normal by the
/// tint (a positive tint names a greener light, which correcting leaves magenta).
pub fn illuminant_xyz(kelvin: f64, tint: f64) -> Vector {
    let [u, v] = planckian_uv(kelvin);
    let n = normal(kelvin);
    let duv = tint / TINT_PER_DUV;
    let (u, v) = (u + n[0] * duv, v + n[1] * duv);
    let d = 2.0 * u - 8.0 * v + 4.0;
    let (x, y) = (3.0 * u / d, 2.0 * v / d);
    [x / y, 1.0, (1.0 - x - y) / y]
}

/// The white balance as a matrix on scene-linear AP1.
pub fn matrix(kelvin: f64, tint: f64) -> Matrix {
    let source = apply(&CAT02, illuminant_xyz(kelvin, tint));
    let target = apply(&CAT02, illuminant_xyz(f64::from(REFERENCE_KELVIN), 0.0));
    let scale = [0, 1, 2].map(|i| {
        let mut row = [0.0; 3];
        row[i] = target[i] / source[i];
        row
    });
    let adapt = multiply(&inverse(&CAT02), &multiply(&scale, &CAT02));
    multiply(&inverse(&AP1_TO_XYZ), &multiply(&adapt, &AP1_TO_XYZ))
}

/// The temperature and tint (Duv along the normal, in Adobe units) nearest a white
/// given in CIE 1960 uv.
fn temperature_of(uv: [f64; 2]) -> (f64, f64) {
    let distance = |t: f64| {
        let [u, v] = planckian_uv(t);
        (uv[0] - u).hypot(uv[1] - v)
    };
    // The locus is smooth and a white has one nearest point on it in this range: a
    // coarse sweep finds its neighbourhood and a golden section search the point.
    let (low, high) = (
        f64::from(*KELVIN_RANGE.start()),
        f64::from(*KELVIN_RANGE.end()),
    );
    let mut best = low;
    let mut t = low;
    while t <= high {
        if distance(t) < distance(best) {
            best = t;
        }
        t += 50.0;
    }
    let (mut a, mut b) = ((best - 50.0).max(low), (best + 50.0).min(high));
    let ratio = (5f64.sqrt() - 1.0) / 2.0;
    for _ in 0..60 {
        let c = b - ratio * (b - a);
        let d = a + ratio * (b - a);
        if distance(c) < distance(d) {
            b = d;
        } else {
            a = c;
        }
    }
    let kelvin = (a + b) / 2.0;
    let [u, v] = planckian_uv(kelvin);
    let n = normal(kelvin);
    let duv = (uv[0] - u) * n[0] + (uv[1] - v) * n[1];
    (kelvin, duv * TINT_PER_DUV)
}

/// What a grade made with the old balance controls becomes: a temperature, a tint, and
/// a change of exposure in thousandths of a stop.
///
/// The old controls were gains in stops on the AP1 channels (`warmth` and `tint` in
/// thousandths: red by warmth + tint / 2, green by -tint, blue by -warmth + tint / 2).
/// The colour they made neutral is made neutral again here, and the exposure keeps its
/// grey at the level it had. Colours far from neutral move a little, because a gain on
/// AP1's channels and an adaptation in CAT02's are not the same matrix.
pub fn from_channel_gains(warmth: i32, tint: i32) -> (i32, i32, i32) {
    let (w, t) = (f64::from(warmth) / 1000.0, f64::from(tint) / 1000.0);
    let stops = [w + t / 2.0, -t, -w + t / 2.0];
    // The AP1 colour the old gains turned into equal channels.
    let neutralised: Vector = stops.map(|s| (-s).exp2());
    let lms = |rgb: Vector| apply(&CAT02, apply(&AP1_TO_XYZ, rgb));
    let reference = apply(&CAT02, illuminant_xyz(f64::from(REFERENCE_KELVIN), 0.0));
    let (from, grey) = (lms(neutralised), lms([1.0; 3]));
    let source_lms: Vector = [0, 1, 2].map(|i| reference[i] * from[i] / grey[i]);
    let xyz = apply(&inverse(&CAT02), source_lms);
    let sum = xyz[0] + xyz[1] + xyz[2];
    let (x, y) = (xyz[0] / sum, xyz[1] / sum);
    let d = -2.0 * x + 12.0 * y + 3.0;
    let (kelvin, tint) = temperature_of([4.0 * x / d, 6.0 * y / d]);
    let kelvin = (kelvin.round() as i32).clamp(*KELVIN_RANGE.start(), *KELVIN_RANGE.end());
    let tint = (tint.round() as i32).clamp(*TINT_RANGE.start(), *TINT_RANGE.end());
    // The old gains left that colour at equal channels of 1; put its luminance back.
    let balanced = apply(&matrix(f64::from(kelvin), f64::from(tint)), neutralised);
    let luminance = |rgb: Vector| apply(&AP1_TO_XYZ, rgb)[1];
    let exposure = (luminance([1.0; 3]) / luminance(balanced)).log2() * 1000.0;
    (kelvin, tint, exposure.round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xy(xyz: Vector) -> [f64; 2] {
        let sum = xyz[0] + xyz[1] + xyz[2];
        [xyz[0] / sum, xyz[1] / sum]
    }

    #[test]
    fn the_locus_lands_on_the_cie_illuminants() {
        // D65 is 6504 K, 0.0032 Duv above the locus: x 0.31271, y 0.32902 (CIE 15).
        let [x, y] = xy(illuminant_xyz(6504.0, 0.0032 * TINT_PER_DUV));
        assert!(
            (x - 0.31271).abs() < 2e-4 && (y - 0.32902).abs() < 2e-4,
            "{x} {y}"
        );
        // Illuminant A is Planckian at 2856 K under the old c2 of 1.435e-2, which is
        // 2863.6 K now: x 0.44757, y 0.40745.
        let [x, y] = xy(illuminant_xyz(2863.6, 0.0));
        assert!(
            (x - 0.44757).abs() < 1e-3 && (y - 0.40745).abs() < 1e-3,
            "{x} {y}"
        );
    }

    #[test]
    fn the_reference_changes_nothing_and_a_warm_light_is_corrected_cooler() {
        let identity = matrix(6500.0, 0.0);
        for (r, row) in identity.iter().enumerate() {
            for (c, value) in row.iter().enumerate() {
                let want = if r == c { 1.0 } else { 0.0 };
                assert!((value - want).abs() < 1e-9);
            }
        }
        let tungsten = apply(&matrix(3200.0, 0.0), [0.18; 3]);
        assert!(tungsten[2] > tungsten[0], "blue over red: {tungsten:?}");
        let magenta = apply(&matrix(6500.0, 50.0), [0.18; 3]);
        assert!(
            magenta[1] < magenta[0] && magenta[1] < magenta[2],
            "{magenta:?}"
        );
    }

    #[test]
    fn an_old_balance_becomes_one_that_makes_the_same_colour_neutral() {
        for (warmth, tint) in [(0, 0), (300, 0), (-250, 0), (0, 200), (150, -120)] {
            let (kelvin, new_tint, exposure) = from_channel_gains(warmth, tint);
            let (w, t) = (f64::from(warmth) / 1000.0, f64::from(tint) / 1000.0);
            let neutralised = [w + t / 2.0, -t, -w + t / 2.0].map(|s: f64| (-s).exp2());
            let gain = (f64::from(exposure) / 1000.0).exp2();
            let out = apply(&matrix(f64::from(kelvin), f64::from(new_tint)), neutralised)
                .map(|v| v * gain);
            // Neutral and back at the level the old balance left it, to within what
            // whole kelvins, tint units and thousandths of a stop can say.
            for channel in out {
                assert!(
                    (channel - 1.0).abs() < 0.01,
                    "{warmth} {tint}: {out:?} at {kelvin} K, {new_tint}"
                );
            }
        }
        assert_eq!(from_channel_gains(0, 0), (6500, 0, 0));
    }
}
