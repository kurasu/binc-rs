//! Images and arrays, which need more than a line of text

use binc::array::{Array, ElementType};
use binc::attributes::{AttributeValue, Image};
use binc::unit::Decimal;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use std::io::Cursor;
use std::sync::Arc;

/// How many rows and columns of an array are shown
pub const ROWS: usize = 16;
pub const COLUMNS: usize = 8;

/// An image, or an array that looks like one, ready to be drawn
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    /// The width and height of the original
    pub original: [usize; 2],
    /// The width and height of what is here, which can be smaller
    pub size: [usize; 2],
    /// Rows from top to bottom, with 4 bytes for each pixel: red, green, blue, and alpha that is not multiplied
    pub rgba: Vec<u8>,
}

/// The first rows and columns of an array
pub struct Table {
    pub rows: Vec<Vec<String>>,
    /// Whether there are more rows, and more columns
    pub more: [bool; 2],
}

/// The image in a file. The error says what the file is instead, whatever its name is.
pub fn read_image(bytes: impl Into<Arc<[u8]>>) -> Result<Image, String> {
    let bytes = bytes.into();
    Image::new(bytes.clone()).ok_or_else(|| {
        let start = &bytes[..bytes.len().min(4)];
        let found = match &bytes[..] {
            [] => "is empty".to_string(),
            [_, _, _, _, b'f', b't', b'y', b'p', brand @ ..] => match brand.get(..4) {
                Some(b"avif" | b"avis") => "is an AVIF image".to_string(),
                Some(b"heic" | b"heix" | b"heim" | b"heis" | b"mif1" | b"msf1") => {
                    "is a HEIC image".to_string()
                }
                _ => "is a video, or an image that isn't known here".to_string(),
            },
            [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => {
                "is a TIFF or raw image".to_string()
            }
            [b'%', b'P', b'D', b'F', ..] => "is a PDF".to_string(),
            _ => format!("begins with {start:02X?}"),
        };
        format!("the file {found}. It has to be a PNG, JPEG, GIF or WebP image")
    })
}

/// Whether a value can be shown as a picture. An image from a document can still turn out to be damaged.
pub fn is_picture(value: &AttributeValue) -> bool {
    match value {
        AttributeValue::Image(_) => true,
        AttributeValue::Array(array) => is_pixels(array),
        _ => false,
    }
}

/// The picture for a value, or why it can't be shown. A width or height above `largest` is made smaller. This can take
/// long.
pub fn picture(value: &AttributeValue, largest: usize) -> Result<Picture, String> {
    match value {
        AttributeValue::Image(image) => decode(image, largest),
        AttributeValue::Array(array) if is_pixels(array) => Ok(pixels(array, largest)),
        _ => Err("This is not an image".to_string()),
    }
}

fn decode(image: &Image, largest: usize) -> Result<Picture, String> {
    let format = match image.format {
        Image::PNG => ImageFormat::Png,
        Image::JPEG => ImageFormat::Jpeg,
        Image::GIF => ImageFormat::Gif,
        Image::WEBP => ImageFormat::WebP,
        _ => return Err("This version can't show the image".to_string()),
    };
    // A few bytes can claim to be an enormous image
    let mut limits = Limits::default();
    limits.max_image_width = Some(1 << 15);
    limits.max_image_height = Some(1 << 15);
    limits.max_alloc = Some(1 << 28);
    let mut reader = ImageReader::with_format(Cursor::new(&image.data[..]), format);
    reader.limits(limits.clone());
    let decode = || {
        let mut decoder = reader.into_decoder()?;
        limits.reserve(decoder.total_bytes())?;
        // Cameras store pictures as the sensor has them, with a note on how to turn them
        let orientation = decoder.orientation();
        let mut decoded = DynamicImage::from_decoder(decoder)?;
        if let Ok(orientation) = orientation {
            decoded.apply_orientation(orientation);
        }
        Ok(decoded)
    };
    let decoded =
        decode().map_err(|e: image::ImageError| format!("The image can't be shown: {e}"))?;
    let original = [decoded.width() as usize, decoded.height() as usize];
    let small = match original.iter().any(|s| *s > largest) {
        true => decoded.thumbnail(largest as u32, largest as u32),
        false => decoded,
    };
    let small = small.into_rgba8();
    Ok(Picture {
        original,
        size: [small.width() as usize, small.height() as usize],
        rgba: small.into_raw(),
    })
}

/// An array is shown as a picture if it has rows, columns, and 1 (grey), 3 (RGB) or 4 (RGBA) channels of bytes. The
/// file doesn't say that it is one.
fn is_pixels(array: &Array) -> bool {
    array.element() == ElementType::U8
        && matches!(array.size(), [height, width, 1 | 3 | 4] if *height > 0 && *width > 0)
}

fn pixels(array: &Array, largest: usize) -> Picture {
    let &[height, width, channels] = array.size() else {
        unreachable!("it was checked before");
    };
    let step = height.max(width).div_ceil(largest);
    let mut rgba = vec![];
    for y in (0..height).step_by(step) {
        let row = array.range(&[y, 0, 0], &[1, width, channels]);
        let row = row.map(|r| r.to_bytes()).unwrap_or_default();
        for pixel in row.chunks_exact(channels).step_by(step) {
            rgba.extend(match *pixel {
                [r, g, b, a] => [r, g, b, a],
                [r, g, b] => [r, g, b, 255],
                _ => [pixel[0], pixel[0], pixel[0], 255],
            });
        }
    }
    Picture {
        original: [width, height],
        size: [width.div_ceil(step), height.div_ceil(step)],
        rgba,
    }
}

/// IEEE 754 with 16 bits, which Rust doesn't have yet
fn half(bits: u16) -> f32 {
    let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
    let fraction = f32::from(bits & 0x3FF);
    match (bits >> 10) & 0x1F {
        0 => sign * fraction * 2f32.powi(-24),
        31 if fraction == 0.0 => sign * f32::INFINITY,
        31 => f32::NAN,
        exponent => sign * (1024.0 + fraction) * 2f32.powi(i32::from(exponent) - 25),
    }
}

/// So many digits of a whole number are behind the point
fn element_text(element: ElementType, bytes: &[u8], digits: u8) -> String {
    let text = number_text(element, bytes);
    match text.parse::<i128>() {
        Ok(number) if digits > 0 => Decimal::new(number, digits).to_string(),
        _ => text,
    }
}

fn number_text(element: ElementType, bytes: &[u8]) -> String {
    macro_rules! number {
        ($type:ty) => {
            bytes
                .try_into()
                .map(|b| <$type>::from_be_bytes(b).to_string())
                .unwrap_or_default()
        };
    }
    match element {
        ElementType::Bool => (bytes != [0]).to_string(),
        ElementType::U8 => number!(u8),
        ElementType::U16 => number!(u16),
        ElementType::U32 => number!(u32),
        ElementType::U64 => number!(u64),
        ElementType::I8 => number!(i8),
        ElementType::I16 => number!(i16),
        ElementType::U24 => bytes
            .try_into()
            .map(|b| AttributeValue::U24(b).to_string())
            .unwrap_or_default(),
        ElementType::I24 => bytes
            .try_into()
            .map(|b| AttributeValue::I24(b).to_string())
            .unwrap_or_default(),
        ElementType::I32 => number!(i32),
        ElementType::I64 => number!(i64),
        ElementType::F16 => bytes
            .try_into()
            .map(|b| half(u16::from_be_bytes(b)).to_string())
            .unwrap_or_default(),
        ElementType::F32 => number!(f32),
        ElementType::F64 => number!(f64),
    }
}

/// The start of an array. With more than two dimensions, the others are 0. The digits are those behind the point, see
/// [`digits_of`](crate::units::digits_of).
pub fn table(array: &Array, digits: u8) -> Table {
    let size = array.size();
    let axes = size.len();
    let mut count = vec![1; axes];
    // One dimension is a list from top to bottom
    let column_axis = (axes > 1).then(|| axes - 1);
    let row_axis = axes.saturating_sub(2);
    count[row_axis] = size[row_axis].min(ROWS);
    if let Some(axis) = column_axis {
        count[axis] = size[axis].min(COLUMNS);
    }
    let columns = column_axis.map_or(1, |axis| count[axis]);
    let more = [
        size[row_axis] > ROWS,
        column_axis.is_some_and(|axis| size[axis] > COLUMNS),
    ];
    // Fails if one of the others has the size 0, so there is nothing to show
    let Ok(part) = array.range(&vec![0; axes], &count) else {
        return Table { rows: vec![], more };
    };
    let bytes = part.to_bytes();
    let element = array.element();
    let elements = bytes.chunks_exact(element.size());
    let elements: Vec<_> = elements.map(|e| element_text(element, e, digits)).collect();
    let rows = elements.chunks(columns.max(1)).map(<[_]>::to_vec);
    Table {
        rows: rows.collect(),
        more,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images() {
        let red = image::Rgba([255, 0, 0, 255]);
        let mut bytes = Cursor::new(vec![]);
        let wide = image::RgbaImage::from_pixel(2000, 10, red);
        wide.write_to(&mut bytes, ImageFormat::Png).unwrap();
        let image = Image::new(bytes.into_inner()).unwrap();
        let small = picture(&image.clone().into(), 1024).unwrap();
        assert_eq!((small.original, small.size[0]), ([2000, 10], 1024));
        assert_eq!(small.rgba[..4], red.0);
        // A document can have anything there
        let mut damaged = image.clone();
        damaged.data = image.data[..40].into();
        assert!(is_picture(&damaged.clone().into()));
        assert!(picture(&damaged.into(), 1024).is_err());
        let data = image.data;
        assert!(picture(&Image { format: 77, data }.into(), 1024).is_err());
    }

    #[test]
    fn photos_are_turned() {
        let wide = image::RgbImage::from_pixel(40, 10, image::Rgb([255, 0, 0]));
        let mut bytes = Cursor::new(vec![]);
        wide.write_to(&mut bytes, ImageFormat::Jpeg).unwrap();
        let bytes = bytes.into_inner();
        // The same with Exif, where the orientation (0x0112) is 6: turn it to the right
        let exif = b"\xFF\xE1\x00\x22Exif\0\0MM\x00\x2A\x00\x00\x00\x08\x00\x01\x01\x12\x00\x03\x00\x00\x00\x01\x00\x06\x00\x00\x00\x00\x00\x00";
        let turned = [&bytes[..2], exif, &bytes[2..]].concat();
        for (bytes, size) in [(bytes, [40, 10]), (turned, [10, 40])] {
            let shown = picture(&read_image(bytes).unwrap().into(), 1024).unwrap();
            assert_eq!((shown.original, shown.size), (size, size));
        }
    }

    #[test]
    fn other_files() {
        for (bytes, found) in [
            (&b""[..], "is empty"),
            (b"\0\0\0\x24ftypheic\0\0", "HEIC"),
            (b"\0\0\0\x24ftyp", "video"),
            (b"MM\0\x2A\0", "TIFF"),
            (b"\xFF", "[FF]"),
        ] {
            let error = read_image(bytes).unwrap_err();
            assert!(error.contains(found), "{error}");
        }
    }

    #[test]
    fn arrays_as_pictures() {
        let mut bytes = vec![0u8; 4 * 3 * 4];
        bytes[..4].copy_from_slice(&[0, 255, 0, 255]);
        let array = Array::new(&[4, 3, 4], &bytes).unwrap();
        let shown = picture(&array.into(), 1024).unwrap();
        assert_eq!((shown.size, shown.rgba), ([3, 4], bytes));

        let large = Array::zeros(ElementType::U8, &[1, 5000, 3]).unwrap();
        let shown = picture(&large.into(), 1024).unwrap();
        assert_eq!((shown.original, shown.size), ([5000, 1], [1000, 1]));
        assert_eq!(shown.rgba.len(), 4000);
        for size in [&[4, 3][..], &[4, 3, 2], &[0, 3, 4]] {
            let array = Array::zeros(ElementType::U8, size).unwrap();
            assert!(!is_picture(&array.into()));
        }
    }

    #[test]
    fn arrays_as_tables() {
        let list = Array::new(&[100], &[1.5f32; 100]).unwrap();
        let list = table(&list, 0);
        assert_eq!((list.rows.len(), list.rows[0].len()), (ROWS, 1));
        assert_eq!(list.more, [true, false]);
        for size in [&[0][..], &[0, 5], &[5, 0], &[0, 2, 2], &[2, 1, 0]] {
            let array = Array::zeros(ElementType::F64, size).unwrap();
            assert!(table(&array, 0).rows.is_empty(), "{size:?}");
        }
        let prices = Array::new(&[2, 1], &[1999i64, -5]).unwrap();
        assert_eq!(table(&prices, 2).rows, [["19.99"], ["-0.05"]]);
        // 1, -2, the largest, the smallest, and infinity
        let numbers = [0x3C00, 0xC000, 0x7BFF, 0x0001, 0x7C00].map(half);
        let expected = [1.0, -2.0, 65504.0, 5.960_464_5e-8, f32::INFINITY];
        assert_eq!(numbers, expected);
        assert!(half(0x7C01).is_nan());
    }
}
