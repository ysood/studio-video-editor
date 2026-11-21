//! A small picture, taken through a clip's colour: the one thing the scopes, a node's
//! picture and a shot's thumbnail all are.
//!
//! Each starts from a few thousand pixels of a clip as its file decodes (a frame the
//! player has already decoded, or a frame of the bin's filmstrip) and a colour table for
//! some of the clip's nodes, and differs only in what it does with the result: the
//! scopes count it, the others draw it. Kept in one place so the three cannot disagree
//! about what a clip looks like.

use base64::Engine;

/// A picture taken through a colour table: `pixels` is 16 bit RGB, three to a pixel,
/// and what comes back is the video signal, 0 to 1, that leaves the clip's nodes.
/// Without a table the picture is as it was.
pub fn graded(pixels: &[u16], table: Option<(usize, &[f32])>) -> Vec<f32> {
    match table {
        Some((size, values)) => studio_core::scopes::through_table(pixels, size, values),
        None => pixels.iter().map(|&v| f32::from(v) / 65535.0).collect(),
    }
}

/// A video signal as a picture a canvas can draw: RGBA bytes, as base64.
///
/// A canvas is sRGB, where the numbers that leave a chain are shown by a Mac with a
/// gamma of 1.961, so they are re-encoded, as a still is, to look as the viewer does.
pub fn drawable(signal: &[f32]) -> String {
    static DISPLAY: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    let display = DISPLAY.get_or_init(|| {
        (0..=4095u16)
            .map(|code| {
                let light = (f32::from(code) / 4095.0).powf(1.961);
                let srgb = if light <= 0.003_130_8 {
                    light * 12.92
                } else {
                    1.055 * light.powf(1.0 / 2.4) - 0.055
                };
                (srgb * 255.0).round().clamp(0.0, 255.0) as u8
            })
            .collect()
    });
    let mut rgba = Vec::with_capacity(signal.len() / 3 * 4);
    for pixel in signal.chunks_exact(3) {
        for value in pixel {
            rgba.push(display[(value.clamp(0.0, 1.0) * 4095.0).round() as usize]);
        }
        rgba.push(255);
    }
    base64::engine::general_purpose::STANDARD.encode(rgba)
}

/// Every `step`th sample of a picture each way: a smaller picture and its size.
pub fn sampled(
    pixels: &[u16],
    width: usize,
    height: usize,
    step: usize,
) -> (Vec<u16>, usize, usize) {
    let (small_w, small_h) = (width / step, height / step);
    let mut small = Vec::with_capacity(small_w * small_h * 3);
    for y in 0..small_h {
        for x in 0..small_w {
            let at = (y * step * width + x * step) * 3;
            small.extend_from_slice(&pixels[at..at + 3]);
        }
    }
    (small, small_w, small_h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_without_a_table_is_itself_and_sampling_keeps_every_nth_pixel() {
        let pixels: Vec<u16> = (0..4 * 2 * 3).map(|v| v * 1000).collect();
        let same = graded(&pixels, None);
        assert!((same[5] - 5000.0 / 65535.0).abs() < 1e-6);
        let (small, w, h) = sampled(&pixels, 4, 2, 2);
        assert_eq!((w, h), (2, 1));
        // The first pixel and the third of the top row.
        assert_eq!(small, [0, 1000, 2000, 6000, 7000, 8000]);
    }

    #[test]
    fn a_signal_is_drawn_brighter_than_its_number_because_a_canvas_is_srgb() {
        // 0.5 of the signal is light of 0.5^1.961 = 0.257, which sRGB writes as 0.544: 139.
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(drawable(&[0.5, 0.0, 1.0]))
            .unwrap();
        assert_eq!(bytes, [139, 0, 255, 255]);
    }
}
