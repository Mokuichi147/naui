//! The text color on a solid fill, where the platform names none (AppKit and UIKit).
//!
//! The system's own badges put white on red, and white on the system's green or
//! orange cannot be read. So white is used where it stands out enough, and black
//! elsewhere.

/// The least contrast white text needs to be used. WCAG's minimum for bold and large
/// text and for parts of the UI; `systemRed` and the default accent color pass it,
/// as on the system's own badges.
const ENOUGH: f64 = 3.0;

fn linear(channel: f64) -> f64 {
    if channel <= 0.040_45 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

/// Whether text on the sRGB color (0 to 1 each) should be white rather than black.
pub(crate) fn white_on(red: f64, green: f64, blue: f64) -> bool {
    let luminance = 0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue);
    1.05 / (luminance + 0.05) >= ENOUGH
}

#[cfg(test)]
mod tests {
    use super::*;

    fn white(rgb: u32) -> bool {
        let channel = |shift: u32| f64::from((rgb >> shift) & 0xff) / 255.0;
        white_on(channel(16), channel(8), channel(0))
    }

    #[test]
    fn white_only_where_it_can_be_read() {
        assert!(white(0x000000));
        assert!(white(0xFF3B30), "systemRed");
        assert!(white(0x007AFF), "the default accent color");
        assert!(!white(0x34C759), "systemGreen");
        assert!(!white(0xFF9500), "systemOrange");
        assert!(!white(0xFFCC00), "a yellow accent color");
        assert!(!white(0xFFFFFF));
    }
}
