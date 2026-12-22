//! Pictures in the terminal. They are decoded and scaled in another thread, because that can take long.

use binc::attributes::Image;
use image::{DynamicImage, ImageFormat, ImageReader, Limits};
use ratatui::layout::Size;
use ratatui_image::Resize;
use ratatui_image::picker::Picker;
use ratatui_image::protocol::Protocol;
use std::io::Cursor;
use std::sync::Arc;

/// A picture in the size in which it is shown
pub struct Picture {
    image: Image,
    space: Size,
    /// The width and height in pixels, and what to draw. Or why it can't be shown. `None` as long as it isn't ready.
    pub result: Option<Result<(u32, u32, Protocol), String>>,
}

impl Picture {
    pub fn new(image: Image, space: Size) -> Picture {
        Picture {
            image,
            space,
            result: None,
        }
    }

    /// Whether it is this picture in this size. The same memory has the same contents, so this is fast.
    pub fn is(&self, image: &Image, space: Size) -> bool {
        self.space == space
            && self.image.format == image.format
            && Arc::ptr_eq(&self.image.data, &image.data)
    }

    /// Get a picture ready
    pub fn draw(picker: &Picker, image: Image, space: Size) -> Picture {
        let result = decode(&image).and_then(|decoded| {
            let (width, height) = (decoded.width(), decoded.height());
            let protocol = picker.new_protocol(decoded, space, Resize::Fit(None));
            let protocol = protocol.map_err(|e| format!("The image can't be shown: {e}"))?;
            Ok((width, height, protocol))
        });
        Picture {
            result: Some(result),
            ..Picture::new(image, space)
        }
    }
}

/// The explorer does the same, and this moves to a crate for both
fn decode(image: &Image) -> Result<DynamicImage, String> {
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
    let decoded = reader.decode();
    decoded.map_err(|e| format!("The image can't be shown: {e}"))
}
