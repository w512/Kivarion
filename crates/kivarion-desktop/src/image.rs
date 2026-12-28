//! Pictures come from databases and sites of other people. GPUI decodes them
//! without limits, follows the paths named in an SVG and never comes back from
//! a damaged GIF, so each is looked at before it gets there.
use gpui::ImageFormat;
use image::{AnimationDecoder, ImageReader, codecs::gif, codecs::webp};
use kivarion_core::image_type;
use std::{
    io::Cursor,
    sync::atomic::{AtomicBool, Ordering},
};
use usvg::{ImageHrefResolver, Options, Tree};

/// Pixels of an icon, all frames together: 64 MB once decoded.
pub const ICON: u64 = 1 << 24;
/// The same for an attachment opened by hand.
pub const VIEW: u64 = 1 << 27;

fn named(kind: &str) -> Option<ImageFormat> {
    match kind {
        // GPUI knows it by another name.
        "image/x-icon" => Some(ImageFormat::Ico),
        kind => ImageFormat::from_mime_type(kind),
    }
}

/// The format, if the picture can be drawn safely.
pub fn check(data: &[u8], most: u64) -> Option<ImageFormat> {
    let format = named(image_type(data)?)?;
    let sound = match format {
        ImageFormat::Svg => closed(data, most),
        _ => fits(data, format, most),
    };
    sound.then_some(format)
}

fn fits(data: &[u8], format: ImageFormat, most: u64) -> bool {
    let format = match format {
        ImageFormat::Png => image::ImageFormat::Png,
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::Gif => image::ImageFormat::Gif,
        ImageFormat::Webp => image::ImageFormat::WebP,
        ImageFormat::Bmp => image::ImageFormat::Bmp,
        ImageFormat::Ico => image::ImageFormat::Ico,
        _ => return false,
    };
    let size = ImageReader::with_format(Cursor::new(data), format).into_dimensions();
    let Ok((width, height)) = size else {
        return false;
    };
    let one = u64::from(width) * u64::from(height);
    if one == 0 || one > most {
        return false;
    }
    match format {
        image::ImageFormat::Gif => {
            gif::GifDecoder::new(Cursor::new(data)).is_ok_and(|decoder| frames(decoder, most / one))
        }
        image::ImageFormat::WebP => webp::WebPDecoder::new(Cursor::new(data))
            .is_ok_and(|decoder| !decoder.has_animation() || frames(decoder, most / one)),
        _ => true,
    }
}

/// Every frame is whole, and there are no more than `most`.
fn frames<'a>(decoder: impl AnimationDecoder<'a>, most: u64) -> bool {
    let mut count = 0;
    for frame in decoder.into_frames() {
        count += 1;
        if frame.is_err() || count > most {
            return false;
        }
    }
    count > 0
}

/// Whether an SVG needs nothing but itself. The parser of GPUI decides what
/// is a reference, so nothing can be hidden from it by the way it is written.
fn closed(data: &[u8], most: u64) -> bool {
    let refused = AtomicBool::new(false);
    let refuse = || refused.store(true, Ordering::Relaxed);
    let inner = ImageHrefResolver::default_data_resolver();
    let options = Options {
        image_href_resolver: ImageHrefResolver {
            resolve_data: Box::new(|kind, data, options| {
                let sound = match image_type(&data) {
                    // Its own references come here too.
                    Some("image/svg+xml") => true,
                    Some(kind) => named(kind).is_some_and(|format| fits(&data, format, most)),
                    // A packed SVG among them, which could unpack to anything.
                    None => false,
                };
                if !sound {
                    refuse();
                    return None;
                }
                inner(kind, data, options)
            }),
            resolve_string: Box::new(|_, _| {
                refuse();
                None
            }),
        },
        ..Options::default()
    };
    Tree::from_data(data, &options).is_ok() && !refused.load(Ordering::Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gif(side: u16, frames: usize) -> Vec<u8> {
        let [low, high] = side.to_le_bytes();
        let mut data = b"GIF89a".to_vec();
        data.extend([low, high, low, high, 0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
        for _ in 0..frames {
            data.extend([0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0]);
        }
        data.push(0x3b);
        data
    }

    fn raster(format: image::ImageFormat) -> Vec<u8> {
        let mut data = Cursor::new(vec![]);
        // An icon file is read only with transparency, a JPEG has none.
        let picture = image::DynamicImage::new_rgba8(8, 8);
        let picture = match format {
            image::ImageFormat::Jpeg => picture.into_rgb8().into(),
            _ => picture,
        };
        picture.write_to(&mut data, format).unwrap();
        data.into_inner()
    }

    fn svg(inside: &str) -> Vec<u8> {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
                width="8" height="8">{inside}</svg>"#
        )
        .into_bytes()
    }

    #[test]
    fn ordinary_pictures_pass() {
        use image::ImageFormat as Kind;
        for kind in [
            Kind::Png,
            Kind::Jpeg,
            Kind::Gif,
            Kind::WebP,
            Kind::Bmp,
            Kind::Ico,
        ] {
            assert!(check(&raster(kind), ICON).is_some(), "{kind:?}");
        }
        assert_eq!(check(&gif(8, 3), ICON), Some(ImageFormat::Gif));
        assert_eq!(
            check(&svg("<rect width='8' height='8'/>"), ICON),
            Some(ImageFormat::Svg)
        );
        assert_eq!(check(b"text", ICON), None);
    }

    #[test]
    fn a_damaged_gif_is_refused() {
        let whole = gif(8, 2);
        // Without its last byte too: GPUI would wait for it forever.
        for end in 13..whole.len() {
            assert_eq!(check(&whole[..end], ICON), None, "{end}");
        }
    }

    #[test]
    fn a_small_file_cannot_unpack_to_a_huge_picture() {
        assert_eq!(check(&gif(65535, 1), VIEW), None);
        assert!(check(&gif(1024, 16), ICON).is_some());
        assert_eq!(check(&gif(1024, 17), ICON), None);
        let mut png = raster(image::ImageFormat::Png);
        png[16..24].copy_from_slice(&[0, 0, 0xff, 0xff, 0, 0, 0xff, 0xff]);
        // With the checksum of the header, which is read first.
        let sum = png[12..29].iter().fold(!0_u32, |sum, byte| {
            (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
                (sum >> 1) ^ (0xedb8_8320 & (sum & 1).wrapping_neg())
            })
        });
        png[29..33].copy_from_slice(&(!sum).to_be_bytes());
        assert_eq!(check(&png, VIEW), None);
    }

    #[test]
    fn an_svg_reaches_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.png");
        std::fs::write(&file, raster(image::ImageFormat::Png)).unwrap();
        let file = file.to_str().unwrap();
        let nested = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='8' \
                      height='8'%3E%3Crect width='8' height='8'/%3E%3C/svg%3E";
        let image = |link: &str| svg(&format!(r#"<image width="8" height="8" {link}/>"#));
        assert!(check(&image(&format!(r#"href="{nested}""#)), ICON).is_some());
        for link in [
            format!(r#"href="{file}""#),
            format!(r#"xlink:href="{file}""#),
            r#"href="&#47;no/such.png""#.into(),
            r#"href="\\server\share\a.png""#.into(),
            r#"href="https://example.com/a.png""#.into(),
            r#"href="data:image/svg+xml;base64,H4sIAAAA""#.into(),
        ] {
            assert_eq!(check(&image(&link), ICON), None, "{link}");
        }
        let filter = format!(
            r#"<filter id="f"><feImage href="{file}"/></filter>
               <rect width="8" height="8" filter="url(#f)"/>"#
        );
        assert_eq!(check(&svg(&filter), ICON), None);
    }
}
