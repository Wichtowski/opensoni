//! Draws the tray icon: white headphones with the battery percentage over the pads.
//!
//! The percentage is drawn in a pixel font and coloured by charge, green at
//! 100% to red at 0% in steps of 4%.
//! Pure pixel code, so it can be tested without a tray. Output is ARGB32 in
//! network byte order, which is what StatusNotifierItem pixmaps expect.

/// Square sizes the tray can pick from. Each is drawn natively.
pub const SIZES: [u32; 4] = [22, 32, 48, 64];

/// Percent per colour step.
const STEP: u8 = 4;
/// The glyph fills this share of the icon.
const GLYPH_SCALE: f32 = 1.0;
/// Samples per axis for anti-aliasing.
const SAMPLES: u32 = 4;

const LINE: [f32; 3] = [0.94, 0.94, 0.95];
const HALO_ALPHA: f32 = 0.5;
const TEXT_OUTLINE_ALPHA: f32 = 0.75;
/// Digit height as a share of the icon.
const TEXT_HEIGHT: f32 = 0.42;

// Geometry in a unit square, y pointing down.
const CENTER: (f32, f32) = (0.5, 0.48);
const BAND_RADIUS: f32 = 0.355;
const BAND_WIDTH: f32 = 0.12;
const CUP_HALF_WIDTH: f32 = 0.14;
const CUP_TOP: f32 = 0.54;
const CUP_BOTTOM: f32 = 0.96;
const CUP_CORNER: f32 = 0.07;
const HALO: f32 = 0.03;

/// 5-row digit glyphs: width, then one row per entry with the leftmost column
/// in the highest of `width` bits. "1" is two columns wide so "100" fits at 22 px.
const DIGITS: [(u32, [u8; 5]); 10] = [
    (3, [0b111, 0b101, 0b101, 0b101, 0b111]),
    (2, [0b01, 0b11, 0b01, 0b01, 0b01]),
    (3, [0b111, 0b001, 0b111, 0b100, 0b111]),
    (3, [0b111, 0b001, 0b111, 0b001, 0b111]),
    (3, [0b101, 0b101, 0b111, 0b001, 0b001]),
    (3, [0b111, 0b100, 0b111, 0b001, 0b111]),
    (3, [0b111, 0b100, 0b111, 0b101, 0b111]),
    (3, [0b111, 0b001, 0b010, 0b010, 0b010]),
    (3, [0b111, 0b101, 0b111, 0b101, 0b111]),
    (3, [0b111, 0b101, 0b111, 0b001, 0b111]),
];

fn length(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

/// Signed distance to the headband: the upper half of a ring plus short legs into the cups.
fn band(x: f32, y: f32) -> f32 {
    let (cx, cy) = CENTER;
    let (dx, dy) = (x - cx, y - cy);
    let arc = if dy <= 0.0 {
        (length(dx, dy) - BAND_RADIUS).abs()
    } else {
        // Legs: vertical segments from the arc ends down to the cups.
        let leg_x = dx.abs() - BAND_RADIUS;
        length(leg_x, (dy - (CUP_TOP - cy).max(0.0)).max(0.0))
    };
    arc - BAND_WIDTH / 2.0
}

/// Signed distance to the two ear cups (rounded rectangles under the band ends).
fn cups(x: f32, y: f32) -> f32 {
    let (cx, _) = CENTER;
    let half_height = (CUP_BOTTOM - CUP_TOP) / 2.0;
    let qx = ((x - cx).abs() - BAND_RADIUS).abs() - (CUP_HALF_WIDTH - CUP_CORNER);
    let qy = (y - (CUP_TOP + half_height)).abs() - (half_height - CUP_CORNER);
    length(qx.max(0.0), qy.max(0.0)) + qx.max(qy).min(0.0) - CUP_CORNER
}

fn outline(x: f32, y: f32) -> f32 {
    band(x, y).min(cups(x, y))
}

/// Number colour for `percent`, quantised to 4% steps: hue 120° (green) down to 0° (red).
pub fn level_colour(percent: u8) -> [f32; 3] {
    let step = percent.min(100) / STEP * STEP;
    let hue = 120.0 * f32::from(step) / 100.0;
    hsv(hue, 0.85, 0.95)
}

fn hsv(hue: f32, saturation: f32, value: f32) -> [f32; 3] {
    let chroma = value * saturation;
    let sector = hue / 60.0;
    let x = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
    let (r, g, b) = match sector as u32 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        _ => (0.0, chroma, x),
    };
    let m = value - chroma;
    [r + m, g + m, b + m]
}

/// Premultiplied RGBA, composited back to front.
#[derive(Clone, Copy, Default)]
struct Pixel([f32; 4]);

impl Pixel {
    fn over(&mut self, colour: [f32; 3], alpha: f32) {
        let keep = 1.0 - alpha;
        for channel in 0..3 {
            self.0[channel] = colour[channel] * alpha + self.0[channel] * keep;
        }
        self.0[3] = alpha + self.0[3] * keep;
    }

    fn argb(self) -> [u8; 4] {
        let alpha = self.0[3];
        let straight = |channel: f32| {
            if alpha <= 0.0 {
                0
            } else {
                ((channel / alpha).clamp(0.0, 1.0) * 255.0).round() as u8
            }
        };
        [
            (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
            straight(self.0[0]),
            straight(self.0[1]),
            straight(self.0[2]),
        ]
    }
}

/// Lit pixels of `text` at integer `scale`, relative to its top-left corner.
fn glyph_pixels(digits: &[usize], scale: u32) -> Vec<(u32, u32)> {
    let mut pixels = Vec::new();
    let mut origin = 0;
    for digit in digits {
        let (width, rows) = DIGITS[*digit];
        for (row, bits) in rows.iter().enumerate() {
            for column in 0..width {
                if bits & (1 << (width - 1 - column)) != 0 {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            pixels.push((origin + column * scale + dx, row as u32 * scale + dy));
                        }
                    }
                }
            }
        }
        origin += (width + 1) * scale;
    }
    pixels
}

/// Places the percentage inside the headphones: the largest pixel scale whose
/// digits, plus a one-pixel outline, stay clear of the strokes. `None` if it can't fit.
fn place_text(percent: u8, size: u32) -> Option<Vec<(u32, u32)>> {
    let digits: Vec<usize> = percent
        .to_string()
        .bytes()
        .map(|digit| usize::from(digit - b'0'))
        .collect();
    let columns: u32 = digits.iter().map(|digit| DIGITS[*digit].0 + 1).sum::<u32>() - 1;
    // Digits about 40% of the icon tall, shrunk only if the number is too wide.
    let target = ((size as f32 * TEXT_HEIGHT / 5.0).round() as u32).max(1);
    let scale = (1..=target)
        .rev()
        .find(|scale| columns * scale + 2 <= size)?;
    let (width, height) = (columns * scale, 5 * scale);
    let left = (size - width) / 2;
    // Centre the number on the ear pads, keeping its outline inside the icon.
    let pads = 0.5 + ((CUP_TOP + CUP_BOTTOM) / 2.0 - 0.5) * GLYPH_SCALE;
    let ideal = (pads * size as f32 - height as f32 / 2.0).round() as u32;
    let top = ideal.min(size - 1 - height).max(1);
    Some(
        glyph_pixels(&digits, scale)
            .into_iter()
            .map(|(x, y)| (left + x, top + y))
            .collect(),
    )
}

/// Renders one `size`×`size` icon for `percent` (clamped to 100).
pub fn render(percent: u8, size: u32) -> Vec<u8> {
    let percent = percent.min(100);
    let colour = level_colour(percent);
    let samples = (SAMPLES * SAMPLES) as f32;

    let mut canvas: Vec<Pixel> = Vec::with_capacity((size * size) as usize);
    for row in 0..size {
        for column in 0..size {
            let (mut halo, mut line) = (0.0f32, 0.0f32);
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let px = (column as f32 + (sx as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    let py = (row as f32 + (sy as f32 + 0.5) / SAMPLES as f32) / size as f32;
                    let x = 0.5 + (px - 0.5) / GLYPH_SCALE;
                    let y = 0.5 + (py - 0.5) / GLYPH_SCALE;
                    let distance = outline(x, y);
                    if distance <= HALO {
                        halo += 1.0;
                    }
                    if distance <= 0.0 {
                        line += 1.0;
                    }
                }
            }
            let mut pixel = Pixel::default();
            pixel.over([0.0; 3], HALO_ALPHA * halo / samples);
            pixel.over(LINE, line / samples);
            canvas.push(pixel);
        }
    }

    if let Some(text) = place_text(percent, size) {
        let index = |x: u32, y: u32| (y * size + x) as usize;
        for &(x, y) in &text {
            for (dx, dy) in [
                (-1i64, 0i64),
                (1, 0),
                (0, -1),
                (0, 1),
                (-1, -1),
                (1, 1),
                (-1, 1),
                (1, -1),
            ] {
                let (ox, oy) = (x as i64 + dx, y as i64 + dy);
                if (0..size as i64).contains(&ox) && (0..size as i64).contains(&oy) {
                    canvas[index(ox as u32, oy as u32)].over([0.0; 3], TEXT_OUTLINE_ALPHA);
                }
            }
        }
        for &(x, y) in &text {
            canvas[index(x, y)] = Pixel::default();
            canvas[index(x, y)].over(colour, 1.0);
        }
    }

    canvas.into_iter().flat_map(Pixel::argb).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(icon: &[u8], size: u32, x: u32, y: u32) -> [u8; 4] {
        let at = ((y * size + x) * 4) as usize;
        [icon[at], icon[at + 1], icon[at + 2], icon[at + 3]]
    }

    fn count(icon: &[u8], keep: impl Fn([u8; 4]) -> bool) -> usize {
        icon.chunks(4)
            .filter(|p| keep([p[0], p[1], p[2], p[3]]))
            .count()
    }

    #[test]
    fn every_size_is_square_argb_and_every_number_fits() {
        for size in SIZES {
            for percent in [0, 7, 41, 99, 100] {
                let icon = render(percent, size);
                assert_eq!(icon.len(), (size * size * 4) as usize);
                assert_eq!(pixel(&icon, size, 0, 0)[0], 0, "corner at {size}px");
                assert!(
                    place_text(percent, size).is_some(),
                    "{percent}% doesn't fit at {size}px"
                );
            }
        }
    }

    #[test]
    fn headphones_are_white_and_the_number_takes_the_level_colour() {
        let size = 64;
        let opaque = |[a, ..]: [u8; 4]| a == 255;
        let green = |p: [u8; 4]| opaque(p) && p[2] > 200 && p[1] < 120 && p[3] < 120;
        let red = |p: [u8; 4]| opaque(p) && p[1] > 200 && p[2] < 120 && p[3] < 120;
        let white = |p: [u8; 4]| opaque(p) && p[1] > 230 && p[2] > 230 && p[3] > 230;
        assert!(count(&render(100, size), green) > 10);
        assert!(count(&render(0, size), red) > 10);
        assert_eq!(count(&render(0, size), green), 0);
        assert!(count(&render(50, size), white) > 200, "white headphones");
        // The number sits in the lower half, over the pads.
        let text = place_text(41, size).unwrap();
        assert!(text.iter().all(|&(_, y)| y > size / 2));
    }

    #[test]
    fn colour_runs_green_to_red_in_four_percent_steps() {
        let [r, g, _] = level_colour(100);
        assert!(g > 0.8 && r < 0.3, "100% should be green");
        let [r, g, _] = level_colour(0);
        assert!(r > 0.8 && g < 0.3, "0% should be red");
        assert_eq!(level_colour(96), level_colour(99));
        assert_ne!(level_colour(95), level_colour(96));
        assert_eq!(level_colour(0), level_colour(3));
    }
}
