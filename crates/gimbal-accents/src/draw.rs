// SPDX-License-Identifier: GPL-3.0-or-later
//! The popup's picture (M7): a row of choices, the chosen one highlighted,
//! the number to type under each alternative. Drawn with cairo and Pango
//! (fontconfig finds a font for every accented letter), as cairo's ARGB32:
//! premultiplied, native-endian, which is wl_shm's ARGB8888.

use pangocairo::pango;

/// The colours: Gimbal's dark panel and its purple.
const BACKGROUND: (f64, f64, f64, f64) = (
    0x24 as f64 / 255.0,
    0x20 as f64 / 255.0,
    0x38 as f64 / 255.0,
    0.95,
);
const CHOSEN: (f64, f64, f64) = (
    0x7d as f64 / 255.0,
    0x57 as f64 / 255.0,
    0xc2 as f64 / 255.0,
);
const TEXT: (f64, f64, f64) = (
    0xf5 as f64 / 255.0,
    0xf3 as f64 / 255.0,
    0xfa as f64 / 255.0,
);
const NUMBER: (f64, f64, f64) = (
    0xc8 as f64 / 255.0,
    0xc0 as f64 / 255.0,
    0xdc as f64 / 255.0,
);

/// Sizes in logical pixels.
const PAD: f64 = 6.0;
const CELL_W: f64 = 40.0;
const CELL_H: f64 = 52.0;
const LETTER: f64 = 22.0;
const SMALL: f64 = 10.0;

pub struct Picture {
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub pixels: Vec<u8>,
}

fn rounded(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 3.0 * PI / 2.0);
    cr.close_path();
}

/// Text centred on `cx`, its middle at `cy`.
fn text(cr: &cairo::Context, s: &str, px: f64, cx: f64, cy: f64, rgb: (f64, f64, f64)) {
    let layout = pangocairo::functions::create_layout(cr);
    let mut font = pango::FontDescription::from_string("Sans");
    font.set_absolute_size(px * pango::SCALE as f64);
    layout.set_font_description(Some(&font));
    layout.set_text(s);
    let (w, h) = layout.pixel_size();
    cr.set_source_rgb(rgb.0, rgb.1, rgb.2);
    cr.move_to(cx - w as f64 / 2.0, cy - h as f64 / 2.0);
    pangocairo::functions::show_layout(cr, &layout);
}

/// The popup for these choices (the plain key first), `chosen` highlighted.
pub fn popup(choices: &[String], chosen: usize, scale: i32) -> Option<Picture> {
    let s = scale.max(1) as f64;
    let n = choices.len().max(1) as f64;
    let w = ((PAD * 2.0 + CELL_W * n) * s).ceil() as i32;
    let h = ((PAD * 2.0 + CELL_H) * s).ceil() as i32;
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).ok()?;
    {
        let cr = cairo::Context::new(&surface).ok()?;
        cr.scale(s, s);
        rounded(
            &cr,
            0.0,
            0.0,
            PAD * 2.0 + CELL_W * n,
            PAD * 2.0 + CELL_H,
            12.0,
        );
        cr.set_source_rgba(BACKGROUND.0, BACKGROUND.1, BACKGROUND.2, BACKGROUND.3);
        cr.fill().ok()?;
        for (i, choice) in choices.iter().enumerate() {
            let x = PAD + CELL_W * i as f64;
            if i == chosen {
                rounded(&cr, x + 1.0, PAD, CELL_W - 2.0, CELL_H, 8.0);
                cr.set_source_rgb(CHOSEN.0, CHOSEN.1, CHOSEN.2);
                cr.fill().ok()?;
            }
            let cx = x + CELL_W / 2.0;
            text(&cr, choice, LETTER, cx, PAD + 20.0, TEXT);
            // 1–9 pick an alternative straight away; the plain key has none.
            if (1..=9).contains(&i) {
                text(&cr, &i.to_string(), SMALL, cx, PAD + 42.0, NUMBER);
            }
        }
    }
    surface.flush();
    let stride = surface.stride();
    let pixels = surface.data().ok()?.to_vec();
    Some(Picture {
        width: w,
        height: h,
        stride,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (r, g, b, a) of a pixel, premultiplied.
    fn pixel(p: &Picture, x: i32, y: i32) -> [u8; 4] {
        let i = (y * p.stride + x * 4) as usize;
        let v = u32::from_ne_bytes([
            p.pixels[i],
            p.pixels[i + 1],
            p.pixels[i + 2],
            p.pixels[i + 3],
        ]);
        [(v >> 16) as u8, (v >> 8) as u8, v as u8, (v >> 24) as u8]
    }

    #[test]
    fn the_chosen_one_is_highlighted_and_it_scales() {
        let choices: Vec<String> = ["e", "é", "è"].map(String::from).to_vec();
        let p = popup(&choices, 1, 1).unwrap();
        assert_eq!(p.width, (PAD * 2.0 + CELL_W * 3.0) as i32);
        assert_eq!(p.height, (PAD * 2.0 + CELL_H) as i32);
        // The corner is see-through; the chosen cell's edge is purple; the
        // others are the panel's colour at its alpha.
        assert_eq!(pixel(&p, 0, 0)[3], 0);
        let chosen_edge = pixel(&p, (PAD + CELL_W + 4.0) as i32, (PAD + CELL_H - 4.0) as i32);
        assert_eq!(chosen_edge, [0x7d, 0x57, 0xc2, 0xff]);
        let other = pixel(&p, (PAD + 4.0) as i32, (PAD + CELL_H - 4.0) as i32);
        // cairo's rounding: within one step of 95 %.
        assert!(
            other[3].abs_diff((0.95f64 * 255.0).round() as u8) <= 1,
            "{other:?}"
        );
        // A letter was drawn in the first cell.
        let mut lit = 0;
        for y in 0..p.height {
            for x in PAD as i32..(PAD + CELL_W) as i32 {
                if pixel(&p, x, y)[0] > 0xc0 {
                    lit += 1;
                }
            }
        }
        assert!(lit > 10, "{lit}");
        let p2 = popup(&choices, 0, 2).unwrap();
        assert_eq!(p2.width, p.width * 2);
    }
}
