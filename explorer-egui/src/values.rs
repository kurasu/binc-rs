//! Shows the values of attributes, where images and arrays need more than a line of text

use crate::app::{Application, GuiAction};
use crate::files::{self, Picked};
use binc::attributes::{AttributeValue, Image};
use binc::node_id::NodeId;
use binc::node_store::NodeStore;
use binc_repo::Error;
use binc_view::references::describe_value;
use binc_view::values::{Table, is_picture, picture, table};
use eframe::egui::{
    self, ColorImage, Context, Grid, RichText, TextureHandle, TextureOptions, Ui, Vec2,
};
use std::collections::HashMap;

/// The largest width and height of a picture. A larger one is shown smaller, so that it always fits into a texture.
const LARGEST: usize = 1024;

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
            let picture = picture(value, LARGEST).map(|picture| {
                let name = format!("{node}/{attribute}");
                let options = TextureOptions::LINEAR;
                let pixels = ColorImage::from_rgba_unmultiplied(picture.size, &picture.rgba);
                let texture = ui.ctx().load_texture(name, pixels, options);
                (picture.original, texture)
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

/// Show a value in a cell of a table. The nodes are those of its document.
pub fn show_value(
    ui: &mut Ui,
    pictures: &mut Pictures,
    nodes: &NodeStore,
    node: NodeId,
    attribute: usize,
    value: &AttributeValue,
    on_action: &mut impl FnMut(GuiAction),
) {
    ui.vertical(|ui| {
        let text = describe_value(nodes, value);
        match value {
            AttributeValue::Reference(reference)
                if reference.source.is_none() && nodes.get(reference.node).is_some() =>
            {
                if ui.link(text).clicked() {
                    let node = reference.node;
                    on_action(GuiAction::SelectNode { node });
                }
            }
            _ => _ = ui.label(text),
        }
        match value {
            value if is_picture(value) => pictures.show(ui, node, attribute, value),
            AttributeValue::Array(array) => {
                let Table {
                    rows,
                    more: [more_rows, more_columns],
                } = table(array);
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
    use binc::array::Array;
    use image::ImageFormat;
    use std::io::Cursor;

    /// The text that is shown for a value, and the number of pictures
    fn draw(pictures: &mut Pictures, value: &AttributeValue) -> String {
        draw_in(&NodeStore::default(), pictures, value)
    }

    fn draw_in(nodes: &NodeStore, pictures: &mut Pictures, value: &AttributeValue) -> String {
        let ctx = Context::default();
        let mut text = String::new();
        for _ in 0..2 {
            let output = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    show_value(ui, pictures, nodes, NodeId::new(1), 2, value, &mut |_| {});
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
    fn arrays_as_tables() {
        let mut pictures = Pictures::default();
        let numbers: Vec<i16> = (-3..3).collect();
        let array = Array::new(&[2, 3], &numbers).unwrap();
        let text = draw(&mut pictures, &array.into());
        assert!(text.ends_with("-3 -2 -1 0 1 2"), "{text}");
    }

    #[test]
    fn references() {
        use binc::source::Reference;
        let mut app = Application::new();
        let node = NodeId::new(1);
        let name = |tx: &mut binc::transaction::Transaction| tx.set_name(node, "Tomato");
        app.edit_document(|doc| doc.transact(name)).unwrap();
        let show = |reference: Reference| {
            draw_in(
                app.view().nodes(),
                &mut Pictures::default(),
                &reference.into(),
            )
        };
        assert_eq!(show(Reference::here(node)), "Tomato (#1)");
        assert_eq!(show(Reference::here(NodeId::new(9))), "#9");
        assert_eq!(show(Reference::to(3, node, "Walter")), "Walter (3#1)");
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
