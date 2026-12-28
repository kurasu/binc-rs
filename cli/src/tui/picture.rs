//! Pictures in the terminal. They are decoded and scaled in another thread, because that can take long.

use binc::attributes::AttributeValue;
use binc_view::values::picture;
use image::{DynamicImage, RgbaImage};
use ratatui::layout::Size;
use ratatui_image::Resize;
use ratatui_image::picker::Picker;
use ratatui_image::protocol::Protocol;
use std::sync::Arc;

/// Larger ones are made smaller, because no terminal has more pixels
const LARGEST: usize = 4096;

/// A picture in the size in which it is shown
pub struct Picture {
    value: AttributeValue,
    space: Size,
    /// The width and height in pixels, and what to draw. Or why it can't be shown. `None` as long as it isn't ready.
    pub result: Option<Result<(usize, usize, Protocol), String>>,
}

impl Picture {
    pub fn new(value: AttributeValue, space: Size) -> Picture {
        Picture {
            value,
            space,
            result: None,
        }
    }

    /// Whether it is this picture in this size. The same memory has the same contents, so this is fast.
    pub fn is(&self, value: &AttributeValue, space: Size) -> bool {
        let is_same = match (&self.value, value) {
            (AttributeValue::Image(a), AttributeValue::Image(b)) => {
                a.format == b.format && Arc::ptr_eq(&a.data, &b.data)
            }
            // Parts that didn't change are the same memory here as well
            (AttributeValue::Array(a), AttributeValue::Array(b)) => a == b,
            _ => false,
        };
        is_same && self.space == space
    }

    /// Get a picture ready
    pub fn draw(picker: &Picker, value: AttributeValue, space: Size) -> Picture {
        let result = picture(&value, LARGEST).and_then(|picture| {
            let [width, height] = picture.original;
            let [w, h] = picture.size.map(|s| s as u32);
            let pixels = RgbaImage::from_raw(w, h, picture.rgba).unwrap_or_default();
            let pixels = DynamicImage::ImageRgba8(pixels);
            let protocol = picker.new_protocol(pixels, space, Resize::Fit(None));
            let protocol = protocol.map_err(|e| format!("The image can't be shown: {e}"))?;
            Ok((width, height, protocol))
        });
        Picture {
            result: Some(result),
            ..Picture::new(value, space)
        }
    }
}
