//! The waveform scopes of a picture, worked out from its pixels.
//!
//! The frame server draws its own as it renders; a frame drawn by FFmpeg from a colour
//! table is read back as an image and measured here, on the same grid, so the colour
//! page's scopes mean the same whichever drew the frame.

/// Points along each side of a scope's grid, as the frame server draws them.
pub const SIZE: usize = 96;

/// The parade and luma waveform of a picture: for each of red, green, blue and luma,
/// how many samples fall in each cell of a grid whose columns are across the picture
/// and whose rows are the signal level, brightest at the top, on a log scale to 255.
///
/// `rgb` is 8 bit sRGB, which is how a still from a managed sequence is written. The
/// scopes show the Rec. 709 signal the sequence delivers, which is encoded for a 2.4
/// display rather than sRGB's curve, so each value is taken through light and back.
pub fn traces(rgb: &[u8], width: usize, height: usize) -> Option<Vec<Vec<u8>>> {
    if width == 0 || height == 0 || rgb.len() != width * height * 3 {
        return None;
    }
    let level: Vec<f32> = (0..=255u16)
        .map(|code| {
            let v = f32::from(code) / 255.0;
            let light = if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            };
            light.powf(1.0 / 2.4)
        })
        .collect();
    let mut bins = vec![vec![0u32; SIZE * SIZE]; 4];
    let top = (SIZE - 1) as f32;
    for (index, pixel) in rgb.chunks_exact(3).enumerate() {
        let column = (index % width) * SIZE / width;
        let [r, g, b] = [0, 1, 2].map(|c| level[usize::from(pixel[c])]);
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        for (field, value) in [r, g, b, luma].into_iter().enumerate() {
            let row = SIZE - 1 - (value.clamp(0.0, 1.0) * top).round() as usize;
            bins[field][row * SIZE + column] += 1;
        }
    }
    let traces = bins
        .into_iter()
        .map(|field| {
            let densest = field
                .iter()
                .map(|&n| (f64::from(n)).ln_1p())
                .fold(1.0, f64::max);
            field
                .into_iter()
                .map(|n| ((f64::from(n)).ln_1p() * 255.0 / densest).round() as u8)
                .collect()
        })
        .collect();
    Some(traces)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flat_picture_puts_every_sample_on_one_row_of_each_scope() {
        // sRGB 186 is light of about 0.49, which a 2.4 display signal carries at about
        // 0.74: row 95 - round(0.74 * 95) = 25 from the top.
        let (width, height) = (32, 8);
        let rgb = vec![186u8; width * height * 3];
        let scope = traces(&rgb, width, height).expect("a whole picture");
        assert_eq!(scope.len(), 4, "red, green, blue and luma");
        for trace in &scope {
            let lit: Vec<usize> = (0..SIZE)
                .filter(|row| trace[row * SIZE..(row + 1) * SIZE].iter().any(|&v| v > 0))
                .collect();
            assert_eq!(lit.len(), 1, "one level, one row: {lit:?}");
            assert!((24..=26).contains(&lit[0]), "row {}", lit[0]);
            // One cell for each of the picture's 32 columns, all equally full.
            let row = &trace[lit[0] * SIZE..(lit[0] + 1) * SIZE];
            let filled: Vec<u8> = row.iter().copied().filter(|&v| v > 0).collect();
            assert_eq!(filled.len(), width);
            assert!(filled.iter().all(|&v| v == 255));
        }
    }

    #[test]
    fn black_is_at_the_bottom_and_white_at_the_top() {
        let scope = |code: u8| traces(&[code, code, code], 1, 1).unwrap();
        let row_of = |trace: &[u8]| (0..SIZE).find(|row| trace[row * SIZE] > 0);
        assert_eq!(row_of(&scope(0)[3]), Some(SIZE - 1));
        assert_eq!(row_of(&scope(255)[3]), Some(0));
    }

    #[test]
    fn a_picture_of_the_wrong_size_has_no_scopes() {
        assert!(traces(&[0, 0], 1, 1).is_none());
        assert!(traces(&[], 0, 0).is_none());
    }
}
