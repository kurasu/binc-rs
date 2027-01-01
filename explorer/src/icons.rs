//! Icons, drawn for this application on a grid of 24. GPUI paints them in the color of the text.

use gpui::{AssetSource, SharedString};
use std::borrow::Cow;

macro_rules! icons {
    ($($name:ident = $path:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Icon { $($name),* }

        const ALL: &[(Icon, &str, &str)] = &[$((Icon::$name, concat!(stringify!($name), ".svg"), $path)),*];
    };
}

icons! {
    Plus = "M12 5v14M5 12h14";
    Copy = "M9 9h11v11H9zM5 15H4V4h11v1";
    Close = "M6 6l12 12M18 6 6 18";
    Right = "M9.5 6l6 6-6 6";
    Left = "M14.5 6l-6 6 6 6";
    Down = "M6 9.5l6 6 6-6";
    Up = "M12 19V5M6 11l6-6 6 6";
    Back = "M19 12H5M11 6l-6 6 6 6";
    Dot = "M12 12h.01";
    Box = "M5 5h14v14H5z";
    Checked = "M5 5h14v14H5zM8 12l3 3 5-6";
    Started = "M5 5h14v14H5zM12 8v8M8 12h8";
    Cancelled = "M5 5h14v14H5zM8.5 12h7";
    Unknown = "M5 5h14v14H5zM12 8v5M12 16h.01";
    Person = "M12 4a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM4.5 20.5c.8-4 3.7-6 7.5-6s6.7 2 7.5 6";
    Calendar = "M4 6h16v14H4zM4 10.5h16M8 3.5v4M16 3.5v4";
    Comment = "M4 5h16v11h-9l-4 4v-4H4z";
    Search = "M10.5 4a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13zM15.5 15.5 20.5 20.5";
    Undo = "M8 5 4 9l4 4M4 9h10a5.5 5.5 0 0 1 0 11h-3";
    Redo = "M16 5l4 4-4 4M20 9H10a5.5 5.5 0 0 0 0 11h3";
    Sun = "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM12 2.5v2M12 19.5v2M2.5 12h2M19.5 12h2M5.3 5.3l1.4 1.4M17.3 17.3l1.4 1.4M5.3 18.7l1.4-1.4M17.3 6.7l1.4-1.4";
    Moon = "M19.5 14.5A8 8 0 0 1 9.5 4.5a8 8 0 1 0 10 10z";
    Tree = "M4 5h9M8 12h12M8 19h12M5.5 8v11";
    Columns = "M4 5h16v14H4zM9.5 5v14M14.7 5v14";
    History = "M4 12a8 8 0 1 0 2.5-5.8M4 4v4h4M12 8v4.5l3 2";
    Menu = "M4 7h16M4 12h16M4 17h16";
    Folder = "M3.5 6h6l2 2.5h9V19h-17z";
    File = "M6 3.5h8l4 4V20.5H6zM14 3.5v4h4";
    Server = "M4 5h16v6H4zM4 13h16v6H4zM7.5 8h.01M7.5 16h.01";
    Places = "M4 5h16v14H4zM9.5 5v14";
    Pencil = "M5 19l1-4L16 5l3 3L9 18z";
    Link = "M10 14l4-4M9 11l-3 3a3.5 3.5 0 0 0 5 5l2-2M15 13l3-3a3.5 3.5 0 0 0-5-5l-2 2";
    Trash = "M4.5 7h15M9 7V4h6v3M6.5 7l1 13h9l1-13M10.2 11v5M13.8 11v5";
    Large = "M9 4H4v5M15 20h5v-5M4 4l6.5 6.5M20 20l-6.5-6.5";
    Following = "M5 5v14M9.5 12H20M15.5 7.5 20 12l-4.5 4.5";
    Minimize = "M6.5 12h11";
    Maximize = "M6.5 6.5h11v11h-11z";
    Restore = "M6 9h9v9H6zM9 9V6h9v9h-3";
    Refresh = "M20 12a8 8 0 1 1-2.5-5.8M20 4v4h-4";
}

impl Icon {
    pub fn path(self) -> SharedString {
        let entry = ALL.iter().find(|(icon, _, _)| *icon == self);
        SharedString::new_static(entry.map_or("", |(_, name, _)| name))
    }
}

pub struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let entry = ALL.iter().find(|(_, name, _)| *name == path);
        Ok(entry.map(|(icon, _, path)| {
            // Dots are lines without a length, and are hard to see otherwise
            let width = if matches!(icon, Icon::Dot) { 4. } else { 1.7 };
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round"><path d="{path}"/></svg>"#
            );
            Cow::Owned(svg.into_bytes())
        }))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ALL.iter().map(|(icon, _, _)| icon.path()).collect())
    }
}
