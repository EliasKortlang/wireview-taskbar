//! What the "More colors" panel holds while it's open: a color as hue, saturation and brightness (the
//! spectrum and slider work in those), and the hex code being typed.

use crate::model::Rgb;

/// Which color the panel is choosing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum For {
    Bars,
    Warning,
}

pub struct Picker {
    pub target: For,
    /// Hue in degrees (0..360), saturation and brightness (0..1).
    pub h: f32,
    pub s: f32,
    pub v: f32,
    /// The hex code without '#', as shown or as far as it's typed.
    pub hex: String,
    /// The hex box has the keyboard.
    pub typing: bool,
}

impl Picker {
    pub fn new(c: Rgb) -> Picker {
        let (r, g, b) = (c.0 as f32 / 255.0, c.1 as f32 / 255.0, c.2 as f32 / 255.0);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let d = max - min;
        let h = if d == 0.0 {
            0.0
        } else if max == r {
            (60.0 * (g - b) / d).rem_euclid(360.0)
        } else if max == g {
            60.0 * (b - r) / d + 120.0
        } else {
            60.0 * (r - g) / d + 240.0
        };
        let s = if max == 0.0 { 0.0 } else { d / max };
        Picker { target: For::Bars, h, s, v: max, hex: hex(c), typing: false }
    }

    pub fn for_target(mut self, target: For) -> Picker {
        self.target = target;
        self
    }

    pub fn rgb(&self) -> Rgb {
        hsv(self.h, self.s, self.v)
    }

    /// The color at full brightness: the slider's bright end.
    pub fn hue_color(&self) -> Rgb {
        hsv(self.h, self.s, 1.0)
    }

    /// A point in the spectrum, as fractions of its width and height.
    pub fn set_spectrum(&mut self, fx: f32, fy: f32) {
        self.h = fx.clamp(0.0, 1.0) * 360.0;
        self.s = 1.0 - fy.clamp(0.0, 1.0);
        self.hex = hex(self.rgb());
    }

    pub fn set_value(&mut self, f: f32) {
        self.v = f.clamp(0.0, 1.0);
        self.hex = hex(self.rgb());
    }

    pub fn type_char(&mut self, ch: char) {
        if ch.is_ascii_hexdigit() && self.hex.len() < 6 {
            self.hex.push(ch.to_ascii_uppercase());
            self.take_hex();
        }
    }

    pub fn backspace(&mut self) {
        self.hex.pop();
    }

    /// Typing stopped: a half-typed code goes back to the color's.
    pub fn end_typing(&mut self) {
        self.typing = false;
        self.hex = hex(self.rgb());
    }

    fn take_hex(&mut self) {
        if let Some(c) = crate::settings::parse_hex(&format!("#{}", self.hex)) {
            let typed = std::mem::take(&mut self.hex);
            *self = Picker { target: self.target, typing: self.typing, ..Picker::new(c) };
            self.hex = typed;
        }
    }
}

fn hex(c: Rgb) -> String {
    crate::settings::hex(c)[1..].to_string()
}

fn hsv(h: f32, s: f32, v: f32) -> Rgb {
    let c = v * s;
    let hp = (h.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    let byte = |f: f32| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    Rgb(byte(r), byte(g), byte(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_color_comes_back_unchanged() {
        for c in [Rgb(0xE8, 0x11, 0x23), Rgb(0x00, 0x78, 0xD4), Rgb(0x7E, 0x73, 0x5F), Rgb(0, 0, 0), Rgb(255, 255, 255), Rgb(0x10, 0x89, 0x3E)] {
            assert_eq!(Picker::new(c).rgb(), c);
        }
    }

    #[test]
    fn the_spectrum_runs_through_the_hues_left_to_right_and_fades_to_white_downwards() {
        let mut p = Picker::new(Rgb(0, 0, 0));
        p.set_value(1.0);
        p.set_spectrum(0.0, 0.0);
        assert_eq!(p.rgb(), Rgb(255, 0, 0));
        p.set_spectrum(1.0 / 3.0, 0.0);
        assert_eq!(p.rgb(), Rgb(0, 255, 0));
        p.set_spectrum(0.5, 1.0);
        assert_eq!(p.rgb(), Rgb(255, 255, 255));
        // Outside the box counts as its edge.
        p.set_spectrum(-1.0, 2.0);
        assert_eq!(p.rgb(), Rgb(255, 255, 255));
    }

    #[test]
    fn the_slider_darkens_the_color_and_keeps_its_hue() {
        let mut p = Picker::new(Rgb(0, 0x78, 0xD4));
        p.set_value(0.0);
        assert_eq!(p.rgb(), Rgb(0, 0, 0));
        p.set_value(1.0);
        assert_eq!(p.hue_color(), Picker::new(Rgb(0, 0x78, 0xD4)).hue_color());
    }

    #[test]
    fn the_hex_code_follows_the_color_and_a_typed_one_sets_it() {
        let mut p = Picker::new(Rgb(0xE8, 0x11, 0x23));
        assert_eq!(p.hex, "E81123");
        for _ in 0..6 {
            p.backspace();
        }
        for ch in "00g78d4x9".chars() {
            p.type_char(ch); // only hex digits, at most six
        }
        assert_eq!(p.hex, "0078D4");
        assert_eq!(p.rgb(), Rgb(0, 0x78, 0xD4));
        // A half-typed code leaves the color as it was, and is put right when typing stops.
        p.backspace();
        assert_eq!(p.rgb(), Rgb(0, 0x78, 0xD4));
        p.end_typing();
        assert_eq!(p.hex, "0078D4");
    }

    #[test]
    fn moving_in_the_spectrum_updates_the_hex_code() {
        let mut p = Picker::new(Rgb(0, 0, 0));
        p.set_value(1.0);
        p.set_spectrum(0.0, 0.0);
        assert_eq!(p.hex, "FF0000");
    }
}
