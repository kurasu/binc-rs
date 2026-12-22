//! Shows the values of attributes, where images and arrays need more than a line of text

use crate::app::Application;
use crate::files::{self, Picked};
use binc::array::{Array, ElementType};
use binc::attributes::{AttributeValue, Image};
use binc::node_id::NodeId;
use binc_repo::Error;
use eframe::egui::{
    self, Color32, ColorImage, Context, Grid, RichText, TextureHandle, TextureOptions, Ui, Vec2,
};
use image::{ImageFormat, ImageReader, Limits};
use std::collections::HashMap;
use std::io::Cursor;

/// The largest width and height of a picture. A larger one is shown smaller, so that it always fits into a texture.
const LARGEST: usize = 1024;
/// How many rows and columns of an array are shown
const ROWS: usize = 16;
const COLUMNS: usize = 8;

struct Entry {
    value: AttributeValue,
    /// The size of the whole picture, and what is shown, or why it can't be
    picture: Result<([usize; 2], TextureHandle), String>,
    is_used: bool,
}

/// The pictures on the screen, which are only made again when they have changed
#[derive(Default)]
pub struct Pictures(HashMap<(NodeId, usize), Entry>);

impl Pictures {
    /// Forget those that were not shown since the last time
    pub fn clean_up(&mut self) {
        self.0.retain(|_, e| std::mem::take(&mut e.is_used));
    }

    fn show(&mut self, ui: &mut Ui, node: NodeId, attribute: usize, value: &AttributeValue) {
        let key = (node, attribute);
        // Parts of an array that didn't change are the same memory, so comparing is fast
        let is_same = |e: &Entry| match (&e.value, value) {
            (AttributeValue::Image(a), AttributeValue::Image(b)) => a == b,
            (AttributeValue::Array(a), AttributeValue::Array(b)) => a == b,
            _ => false,
        };
        if !self.0.get(&key).is_some_and(is_same) {
            let picture = match value {
                AttributeValue::Image(image) => decode(image),
                AttributeValue::Array(array) => Ok(pixels(array)),
                _ => return,
            };
            let picture = picture.map(|(size, pixels)| {
                let name = format!("{node}/{attribute}");
                let options = TextureOptions::LINEAR;
                (size, ui.ctx().load_texture(name, pixels, options))
            });
            let value = value.clone();
            let entry = Entry {
                value,
                picture,
                is_used: true,
            };
            self.0.insert(key, entry);
        }
        let Some(entry) = self.0.get_mut(&key) else {
            return;
        };
        entry.is_used = true;
        match &entry.picture {
            Ok(([width, height], texture)) => {
                let largest = Vec2::splat(ui.available_width().clamp(100.0, 400.0));
                let image = egui::Image::new(texture).fit_to_original_size(1.0);
                ui.add(image.max_size(largest))
                    .on_hover_text(format!("{width} by {height} pixels"));
            }
            Err(reason) => _ = ui.label(reason),
        }
    }
}

fn decode(image: &Image) -> Result<([usize; 2], ColorImage), String> {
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
    reader.limits(limits);
    let decoded = reader
        .decode()
        .map_err(|e| format!("The image can't be shown: {e}"))?;
    let size = [decoded.width() as usize, decoded.height() as usize];
    let small = match size.iter().any(|s| *s > LARGEST) {
        true => decoded.thumbnail(LARGEST as u32, LARGEST as u32),
        false => decoded,
    };
    let small = small.into_rgba8();
    let small_size = [small.width() as usize, small.height() as usize];
    let pixels = ColorImage::from_rgba_unmultiplied(small_size, small.as_raw());
    Ok((size, pixels))
}

/// An array is shown as a picture if it has rows, columns, and 1 (grey), 3 (RGB) or 4 (RGBA) channels of bytes. The
/// file doesn't say that it is one.
fn is_picture(array: &Array) -> bool {
    array.element() == ElementType::U8
        && matches!(array.size(), [height, width, 1 | 3 | 4] if *height > 0 && *width > 0)
}

fn pixels(array: &Array) -> ([usize; 2], ColorImage) {
    let &[height, width, channels] = array.size() else {
        return ([0, 0], ColorImage::default());
    };
    let step = height.max(width).div_ceil(LARGEST);
    let mut pixels = vec![];
    for y in (0..height).step_by(step) {
        let row = array.range(&[y, 0, 0], &[1, width, channels]);
        let row = row.map(|r| r.to_bytes()).unwrap_or_default();
        pixels.extend(row.chunks_exact(channels).step_by(step).map(|p| match *p {
            [r, g, b, a] => Color32::from_rgba_unmultiplied(r, g, b, a),
            [r, g, b] => Color32::from_rgb(r, g, b),
            _ => Color32::from_gray(p[0]),
        }));
    }
    let size = [width.div_ceil(step), height.div_ceil(step)];
    let source_size = [width, height];
    (source_size, ColorImage { size, pixels })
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

fn element_text(element: ElementType, bytes: &[u8]) -> String {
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

/// The first rows and columns, and whether there are more. With more than two dimensions, the others are 0.
fn table(array: &Array) -> (Vec<Vec<String>>, [bool; 2]) {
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
        return (vec![], more);
    };
    let bytes = part.to_bytes();
    let element = array.element();
    let elements = bytes.chunks_exact(element.size());
    let elements: Vec<_> = elements.map(|e| element_text(element, e)).collect();
    let rows = elements.chunks(columns.max(1)).map(<[_]>::to_vec);
    (rows.collect(), more)
}

/// Show a value in a cell of a table
pub fn show_value(
    ui: &mut Ui,
    pictures: &mut Pictures,
    node: NodeId,
    attribute: usize,
    value: &AttributeValue,
) {
    ui.vertical(|ui| {
        ui.label(value.to_string());
        match value {
            AttributeValue::Image(_) => pictures.show(ui, node, attribute, value),
            AttributeValue::Array(array) if is_picture(array) => {
                pictures.show(ui, node, attribute, value);
            }
            AttributeValue::Array(array) => {
                let (rows, [more_rows, more_columns]) = table(array);
                Grid::new(("array", node, attribute))
                    .striped(true)
                    .show(ui, |ui| {
                        for row in rows {
                            for text in row {
                                ui.label(RichText::new(text).monospace());
                            }
                            if more_columns {
                                ui.label("…");
                            }
                            ui.end_row();
                        }
                        if more_rows {
                            ui.label("…");
                        }
                    });
            }
            _ => {}
        }
    });
}

/// Let the user choose an image, which becomes the attribute "image" of a node
pub fn pick_image(app: &mut Application, ctx: &Context, node: NodeId) {
    let extensions = ["png", "jpg", "jpeg", "gif", "webp"];
    files::pick(app, ctx, "Images", &extensions, move |app, picked| {
        let data = match picked {
            Picked::Path(path) => std::fs::read(path)?,
            Picked::Bytes(bytes) => bytes,
        };
        set_image(app, node, data)
    });
}

fn set_image(app: &mut Application, node: NodeId, data: Vec<u8>) -> Result<(), Error> {
    let image = Image::new(data);
    let image = image.ok_or_else(|| std::io::Error::other("it is not PNG, JPEG, GIF or WebP"))?;
    app.edit_document(|doc| doc.transact(|tx| tx.set_attribute(node, "image", image)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text that is shown for a value, and the number of pictures
    fn draw(pictures: &mut Pictures, value: &AttributeValue) -> String {
        let ctx = Context::default();
        let mut text = String::new();
        for _ in 0..2 {
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    show_value(ui, pictures, NodeId::new(1), 2, value);
                });
            });
            text = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ");
        }
        text
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let red = image::Rgba([255, 0, 0, 255]);
        let mut bytes = Cursor::new(vec![]);
        let image = image::RgbaImage::from_pixel(width, height, red);
        image.write_to(&mut bytes, ImageFormat::Png).unwrap();
        bytes.into_inner()
    }

    #[test]
    fn images() {
        let mut pictures = Pictures::default();
        let image = Image::new(png(2000, 10)).unwrap();
        let (size, pixels) = decode(&image).unwrap();
        assert_eq!((size, pixels.size[0]), ([2000, 10], LARGEST));
        assert_eq!(pixels.pixels[0], Color32::RED);
        let text = draw(&mut pictures, &image.clone().into());
        assert!(text.starts_with("PNG") && !text.contains("can't"), "{text}");

        // A document can have anything there
        let mut damaged = image.clone();
        damaged.data = image.data[..40].into();
        let text = draw(&mut pictures, &damaged.into());
        assert!(text.contains("The image can't be shown"), "{text}");
        let unknown = Image {
            format: 77,
            data: image.data,
        };
        let text = draw(&mut pictures, &unknown.into());
        assert!(text.contains("This version can't show the image"), "{text}");

        assert_eq!(pictures.0.len(), 1);
        pictures.clean_up();
        assert_eq!(pictures.0.len(), 1);
        pictures.clean_up();
        assert!(pictures.0.is_empty());
    }

    #[test]
    fn arrays_as_pictures() {
        let mut bytes = vec![0u8; 4 * 3 * 4];
        bytes[..4].copy_from_slice(&[0, 255, 0, 255]);
        let array = Array::new(&[4, 3, 4], &bytes).unwrap();
        assert!(is_picture(&array));
        let (_, image) = pixels(&array);
        assert_eq!((image.size, image.pixels.len()), ([3, 4], 12));
        assert_eq!(image.pixels[..2], [Color32::GREEN, Color32::TRANSPARENT]);

        let large = Array::zeros(ElementType::U8, &[1, 5000, 3]).unwrap();
        let (size, image) = pixels(&large);
        assert_eq!((size, image.size), ([5000, 1], [1000, 1]));
        assert_eq!(image.pixels.len(), 1000);
        for size in [&[4, 3][..], &[4, 3, 2], &[0, 3, 4]] {
            assert!(!is_picture(&Array::zeros(ElementType::U8, size).unwrap()));
        }
    }

    #[test]
    fn arrays_as_tables() {
        let mut pictures = Pictures::default();
        let numbers: Vec<i16> = (-3..3).collect();
        let array = Array::new(&[2, 3], &numbers).unwrap();
        let text = draw(&mut pictures, &array.into());
        assert!(text.ends_with("-3 -2 -1 0 1 2"), "{text}");
        let list = Array::new(&[100], &[1.5f32; 100]).unwrap();
        let (rows, more) = table(&list);
        assert_eq!((rows.len(), rows[0].len(), more), (ROWS, 1, [true, false]));
        for size in [&[0][..], &[0, 5], &[5, 0], &[0, 2, 2], &[2, 1, 0]] {
            let array = Array::zeros(ElementType::F64, size).unwrap();
            assert!(table(&array).0.is_empty(), "{size:?}");
        }
        // 1, -2, the largest, the smallest, and infinity
        let numbers = [0x3C00, 0xC000, 0x7BFF, 0x0001, 0x7C00].map(half);
        let expected = [1.0, -2.0, 65504.0, 5.960_464_5e-8, f32::INFINITY];
        assert_eq!(numbers, expected);
        assert!(half(0x7C01).is_nan());
    }

    #[test]
    fn setting_an_image() {
        let mut app = Application::new();
        let node = NodeId::new(1);
        set_image(&mut app, node, png(3, 2)).unwrap();
        let key = app.view().nodes().attribute_names.get_index("image");
        let value = app.get(node).unwrap().get_attribute(key.unwrap());
        assert!(matches!(value, Some(AttributeValue::Image(i)) if i.format == Image::PNG));
        assert!(set_image(&mut app, node, b"text".to_vec()).is_err());
    }
}
