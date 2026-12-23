//! What somebody types, as values and paths

use binc::attributes::{AttributeValue, Image};
use binc_view::input::Typed;
use std::path::PathBuf;
use std::time::SystemTime;

/// In milliseconds since 1970
pub fn now() -> u64 {
    let time = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
    time.as_millis() as u64
}

/// A path as somebody types it
pub fn typed_path(text: &str) -> PathBuf {
    let text = text.trim();
    match (text.strip_prefix('~'), dirs::home_dir()) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
            home.join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(text),
    }
}

/// A value from a text, or from the file that it names. References need the document, see `references`
pub fn read_value(typed: Typed) -> Result<AttributeValue, String> {
    let read = |path: &str| {
        let path = typed_path(path);
        std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
    };
    match typed {
        Typed::Value(value) => Ok(value),
        Typed::Binary(path) => Ok(read(&path)?.into()),
        Typed::Image(path) => {
            let image = Image::new(read(&path)?);
            let error = "The file is not a PNG, JPEG, GIF or WebP image";
            Ok(image.ok_or(error)?.into())
        }
        Typed::Reference(_) => Err("a reference can't be used here".to_string()),
    }
}
