//! The app's icon ([`AppIcon`]), and the scaling the backends share.

use std::fmt;
use std::sync::Arc;

use crate::media::{check_pixels, raster_info};

/// The app's icon, passed to [`Settings::icon`](crate::Settings::icon).
///
/// Made from one square PNG file, which naui hands to each platform. 1024 × 1024
/// pixels suits every platform; at least 256 × 256 keeps it sharp. Cloning is cheap
/// (the data is shared).
#[derive(Clone, PartialEq, Eq)]
pub struct AppIcon {
    png: Arc<[u8]>,
    size: u32,
}

impl AppIcon {
    /// An icon from the contents of a PNG file, such as one embedded with
    /// `include_bytes!`.
    ///
    /// Returns `Err` when it is not a PNG file, or is not square. Only the file's
    /// header is read here; the platform decodes the pixels at startup, and a file
    /// broken past the header leaves the app without the icon.
    pub fn from_png(bytes: &[u8]) -> crate::Result<Self> {
        let refuse = |detail: String| crate::Error::new("read the app icon", detail);
        let info = raster_info(bytes)
            .filter(|info| info.mime == "image/png")
            .ok_or_else(|| refuse("it is not a PNG file".into()))?;
        if info.width != info.height {
            return Err(refuse(format!(
                "it must be square, and this one is {} x {} pixels",
                info.width, info.height
            )));
        }
        Ok(Self {
            png: bytes.into(),
            size: info.width,
        })
    }

    /// The contents of the PNG file.
    pub fn png(&self) -> &[u8] {
        &self.png
    }

    /// The length of a side in pixels.
    pub fn size(&self) -> u32 {
        self.size
    }
}

impl fmt::Debug for AppIcon {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AppIcon")
            .field("size", &self.size)
            .field("bytes", &self.png.len())
            .finish()
    }
}

/// Scales a square icon of `from` × `from` straight RGBA pixels to `to` × `to`, each
/// new pixel being the average of the area it covers. **For backends**: X11, Wayland
/// and Windows take an icon in the sizes it is shown at.
///
/// Colors are weighted by alpha, so transparent pixels do not darken the edges.
/// Returns `Err` when `rgba` does not fill `from`, or `to` is 0.
#[doc(hidden)]
pub fn scale_icon(rgba: &[u8], from: u32, to: u32) -> crate::Result<Vec<u8>> {
    check_pixels(from, from, rgba)?;
    if to == 0 {
        return Err(crate::Error::new("scale the app icon", "the size is 0"));
    }
    if from == to {
        return Ok(rgba.to_vec());
    }
    let ratio = f64::from(from) / f64::from(to);
    // 新しい 1 画素が覆う元の画素の範囲と、それぞれを覆う長さ。縦も横も同じ。
    let covers: Vec<Vec<(usize, f64)>> = (0..to)
        .map(|index| {
            let start = f64::from(index) * ratio;
            let end = start + ratio;
            (start as u32..(end.ceil() as u32).min(from))
                .filter_map(|at| {
                    let covered = end.min(f64::from(at + 1)) - start.max(f64::from(at));
                    (covered > 0.0).then_some((at as usize, covered))
                })
                .collect()
        })
        .collect();
    let mut scaled = Vec::with_capacity(to as usize * to as usize * 4);
    for rows in &covers {
        for columns in &covers {
            let mut color = [0.0; 3];
            let (mut alpha, mut area) = (0.0, 0.0);
            for &(y, height) in rows {
                for &(x, width) in columns {
                    let pixel = &rgba[(y * from as usize + x) * 4..][..4];
                    let weight = height * width;
                    let opaque = weight * f64::from(pixel[3]);
                    for (sum, &value) in color.iter_mut().zip(pixel) {
                        *sum += opaque * f64::from(value);
                    }
                    alpha += opaque;
                    area += weight;
                }
            }
            // `as u8` は 0〜255 に収める。覆う範囲が全部透明なら色は 0。
            scaled.extend(color.map(|sum| {
                if alpha > 0.0 {
                    (sum / alpha).round() as u8
                } else {
                    0
                }
            }));
            scaled.push((alpha / area).round() as u8);
        }
    }
    Ok(scaled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::encode_png;

    #[test]
    fn only_a_square_png_is_an_icon() {
        let png = encode_png(4, 4, &[9; 4 * 4 * 4]).unwrap();
        let icon = AppIcon::from_png(&png).unwrap();
        assert_eq!((icon.size(), icon.png()), (4, &png[..]));

        let wide = encode_png(4, 3, &[9; 4 * 3 * 4]).unwrap();
        let error = AppIcon::from_png(&wide).unwrap_err().to_string();
        assert!(error.contains("4 x 3"), "{error}");
        assert!(AppIcon::from_png(b"GIF89a\x04\x00\x04\x00").is_err());
        assert!(AppIcon::from_png(b"").is_err());
    }

    #[test]
    fn debug_does_not_print_the_file() {
        let png = encode_png(64, 64, &[9; 64 * 64 * 4]).unwrap();
        let text = format!("{:?}", AppIcon::from_png(&png).unwrap());
        assert!(text.len() < 80, "{text}");
    }

    #[test]
    fn scaling_averages_the_area() {
        // 左半分が黒、右半分が白。
        let row = [[0, 0, 0, 255], [255, 255, 255, 255]].concat();
        let image = row.repeat(2);
        assert_eq!(scale_icon(&image, 2, 1).unwrap(), [128, 128, 128, 255]);
        assert_eq!(scale_icon(&image, 2, 2).unwrap(), image);
        // 割り切れない縮小でも、端の色と不透明度は変わらない。
        let flat = [10, 20, 30, 255].repeat(7 * 7);
        assert_eq!(
            scale_icon(&flat, 7, 3).unwrap(),
            [10, 20, 30, 255].repeat(3 * 3)
        );
        // 拡大も同じ計算でできる。
        assert_eq!(
            scale_icon(&[1, 2, 3, 4], 1, 2).unwrap(),
            [1, 2, 3, 4].repeat(4)
        );
    }

    #[test]
    fn transparent_pixels_do_not_darken_the_edge() {
        // 赤と、色が黒の透明。
        let row = [[255, 0, 0, 255], [0, 0, 0, 0]].concat();
        assert_eq!(scale_icon(&row.repeat(2), 2, 1).unwrap(), [255, 0, 0, 128]);
        assert_eq!(scale_icon(&[0; 16], 2, 1).unwrap(), [0; 4]);
    }

    #[test]
    fn scaling_refuses_wrong_sizes() {
        assert!(scale_icon(&[0; 4], 2, 1).is_err());
        assert!(scale_icon(&[0; 4], 1, 0).is_err());
    }
}
