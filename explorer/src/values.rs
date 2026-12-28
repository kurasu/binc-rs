//! Editing values that aren't only a line of text, and adding new ones

use crate::fields::Slot;
use crate::inspector::{Inspector, text_choices};
use crate::overlays::{Choice, Input};
use crate::references::{Wanted, pick};
use crate::store::Store;
use crate::theme::Theme;
use crate::widgets::{Marked, text_button};
use binc::array::{Array, ElementType};
use binc::attributes::{AttributeValue, Image};
use binc::node_id::NodeId;
use binc::time::Time;
use binc_view::input::{TYPES, Typed, parse_as, type_of};
use binc_view::search::Query;
use binc_view::units::set_value;
use binc_view::values::{is_picture, read_image, table};
use gpui::{
    AnyElement, App, AppContext, Context, Entity, PathPromptOptions, Pixels, Point, SharedString,
    Window, div, prelude::*, px,
};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use uuid::Uuid;

/// Choose the name of a new attribute, and then its type
pub fn pick_attribute(
    inspector: &Inspector,
    id: NodeId,
    position: Point<Pixels>,
    window: &mut Window,
    cx: &mut Context<Inspector>,
) {
    let (store, entity) = (inspector.parts.store.clone(), cx.entity());
    let find = move |text: &str, cx: &App| {
        let nodes = store.read(cx).shown().nodes();
        let has = |key: usize| {
            nodes
                .get(id)
                .is_some_and(|n| n.get_attribute(key).is_some())
        };
        let names = nodes.attribute_names.iter().filter(|(key, _)| !has(*key));
        let mut names: Vec<_> = names.map(|(_, name)| name.to_string()).collect();
        names.sort();
        let entity = entity.clone();
        text_choices(text, names, "Add", move |name, window, cx| {
            entity.update(cx, |this, cx| {
                pick_type(this, id, name.to_string(), Some(position), window, cx);
            });
        })
    };
    inspector.parts.overlays.update(cx, |overlays, cx| {
        overlays.pick(Some(position), "Name of the value", find, window, cx);
    });
}

/// The type of the same attribute elsewhere, which this one most likely has as well
fn usual_type(store: &Store, name: &str) -> Option<&'static str> {
    let nodes = store.shown().nodes();
    let key = nodes.attribute_names.get_index(name)?;
    let mut values = nodes.nodes().filter_map(|n| n.get_attribute(key));
    values.find_map(type_of)
}

/// Choose the type of an attribute, which is new or has another type now. A value stays if it can be one of the new type.
pub fn pick_type(
    inspector: &Inspector,
    id: NodeId,
    name: String,
    position: Option<Point<Pixels>>,
    window: &mut Window,
    cx: &mut Context<Inspector>,
) {
    let store = inspector.store(cx);
    let old = crate::conventions::attribute(store.shown().nodes(), id, &name);
    let old = old.map(ToString::to_string);
    let mut types: Vec<_> = TYPES.split(", ").chain(["array"]).collect();
    if let (Some(usual), None) = (usual_type(store, &name), &old) {
        types.retain(|t| *t != usual);
        types.insert(0, usual);
    }
    let entity = cx.entity();
    let find = move |text: &str, _: &App| {
        let query = Query::new(text);
        let types = types.iter().filter(|t| query.matches(t));
        let choices = types.map(|type_name| {
            let (entity, name, old, type_name) =
                (entity.clone(), name.clone(), old.clone(), *type_name);
            Choice::new(type_name, about(type_name), None, move |window, cx| {
                entity.update(cx, |this, cx| {
                    set_type(
                        this,
                        id,
                        &name,
                        type_name,
                        old.as_deref(),
                        position,
                        window,
                        cx,
                    );
                });
            })
        });
        choices.collect()
    };
    inspector.parts.overlays.update(cx, |overlays, cx| {
        overlays.pick(position, "Type of the value", find, window, cx);
    });
}

fn about(type_name: &str) -> &'static str {
    match type_name {
        "string" => "text",
        "bool" => "true or false",
        "time" => "a day, a time or a length",
        "reference" => "another node",
        "i64" => "a whole number",
        "f64" => "a number",
        "image" => "from a file",
        "binary" => "from a file",
        "array" => "a table of numbers",
        _ => "",
    }
}

#[allow(clippy::too_many_arguments)]
fn set_type(
    inspector: &mut Inspector,
    id: NodeId,
    name: &str,
    type_name: &'static str,
    old: Option<&str>,
    position: Option<Point<Pixels>>,
    window: &mut Window,
    cx: &mut Context<Inspector>,
) {
    let store = inspector.parts.store.clone();
    let start: AttributeValue = match type_name {
        "image" | "binary" => return read_file(store, id, name, type_name == "image", cx),
        "array" => return new_array(inspector, id, name, window, cx),
        "reference" => {
            let name = name.to_string();
            let set = move |reference, _: &mut Window, cx: &mut App| {
                store.update(cx, |store, cx| {
                    store.try_edit(cx, |tx| tx.set_attribute(id, &name, reference));
                });
            };
            let parts = inspector.parts.clone();
            return pick(position, Wanted::Anything, Rc::new(set), &parts, window, cx);
        }
        "string" => "".into(),
        "bool" => false.into(),
        "uuid" => Uuid::new_v4().into(),
        "time" => match today() {
            Some(day) => day.into(),
            None => return,
        },
        // All numbers can be 0
        number => match parse_as(number, "0") {
            Ok(Typed::Value(value)) => value,
            _ => return,
        },
    };
    let kept = old.and_then(|text| match parse_as(type_name, text) {
        Ok(Typed::Value(value)) => Some(value),
        _ => None,
    });
    if old.is_some_and(|text| !text.is_empty()) && kept.is_none() {
        let text = format!("The value of {name} can't be one of the type {type_name}.");
        return store.update(cx, |store, cx| store.tell(text, cx));
    }
    let value = kept.unwrap_or(start);
    let has_field = !matches!(value, AttributeValue::Bool(_));
    let is_set = store.update(cx, |store, cx| {
        store.try_edit(cx, |tx| set_value(tx, id, name, value))
    });
    if has_field && is_set.is_some() {
        inspector.focus_next = Some((id, Slot::Value(name.to_string())));
    }
    cx.notify();
}

/// The day now, in UTC, since nothing here knows the time zone
pub fn today() -> Option<Time> {
    let moment = Time::moment(crate::services::now() as i64)?.to_string();
    moment.get(..10)?.parse().ok()
}

/// Replace a value by a file that the user chooses
pub fn read_file(store: Entity<Store>, id: NodeId, name: &str, is_image: bool, cx: &mut App) {
    let paths = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: None,
    });
    let name = name.to_string();
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(paths))) = paths.await
            && let Some(path) = paths.into_iter().next()
        {
            store.update(cx, |store, cx| {
                set_from_file(store, id, name, path, is_image, cx)
            });
        }
    })
    .detach();
}

/// A large file takes a while, so another thread reads it
pub fn set_from_file(
    _: &mut Store,
    id: NodeId,
    name: String,
    path: PathBuf,
    is_image: bool,
    cx: &mut Context<Store>,
) {
    // Files from Photos are in folders with very long names
    let shown = path.file_name().unwrap_or(path.as_os_str());
    let shown = shown.to_string_lossy().into_owned();
    let reading = cx.background_spawn(async move {
        let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
        match is_image {
            false => Ok((AttributeValue::from(bytes), false)),
            true => image_from_file(bytes),
        }
    });
    cx.spawn(async move |this, cx| {
        let result = reading.await;
        let _ = this.update(cx, |store, cx| match result {
            Ok((value, is_converted)) => {
                let done = store.try_edit(cx, |tx| tx.set_attribute(id, &name, value));
                if is_converted && done.is_some() {
                    let text = format!("{shown} was converted to JPEG, because documents can't have images in its format.");
                    store.tell(text, cx);
                }
            }
            Err(e) => store.tell(format!("{shown} can't be used: {e}"), cx),
        });
    })
    .detach();
}

/// The image, and whether it had to be converted. The name of a file doesn't matter: Photos also calls others `.jpeg`.
fn image_from_file(bytes: Vec<u8>) -> Result<(AttributeValue, bool), String> {
    let bytes: Arc<[u8]> = bytes.into();
    match read_image(bytes.clone()) {
        Ok(image) => Ok((image.into(), false)),
        Err(_) if bytes.is_empty() => Err("the file is empty".to_string()),
        Err(e) => match convert_to_jpeg(&bytes) {
            Some(image) => Ok((image.into(), true)),
            None => Err(e),
        },
    }
}

/// Macs can read HEIC, TIFF and the raw images of cameras, with a program that all of them have
fn convert_to_jpeg(bytes: &[u8]) -> Option<Image> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let folder = std::env::temp_dir().join(format!("binc-explorer-image-{}", Uuid::new_v4()));
    std::fs::create_dir(&folder).ok()?;
    let convert = || {
        let (from, to) = (folder.join("original"), folder.join("image.jpg"));
        std::fs::write(&from, bytes).ok()?;
        let mut sips = std::process::Command::new("/usr/bin/sips");
        sips.args(["-s", "format", "jpeg", "-s", "formatOptions", "90"]);
        let output = sips.arg(&from).arg("--out").arg(&to).output().ok()?;
        if !output.status.success() {
            log::info!("sips: {}", String::from_utf8_lossy(&output.stderr));
        }
        Image::new(std::fs::read(&to).ok()?)
    };
    let image = convert();
    let _ = std::fs::remove_dir_all(&folder);
    image
}

/// Write the bytes of a value to a file
fn write_file(
    store: Entity<Store>,
    name: String,
    bytes: impl AsRef<[u8]> + Send + 'static,
    cx: &mut App,
) {
    let folder = dirs::home_dir().unwrap_or_default();
    let path = cx.prompt_for_new_path(&folder, Some(&name));
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(path))) = path.await else {
            return;
        };
        let writing = cx.background_spawn(async move { std::fs::write(path, bytes) });
        if let Err(e) = writing.await {
            let text = format!("The file can't be written: {e}");
            store.update(cx, |store, cx| store.tell(text, cx));
        }
    })
    .detach();
}

pub fn file_buttons(
    inspector: &Inspector,
    id: NodeId,
    name: &str,
    value: &AttributeValue,
    cx: &App,
) -> AnyElement {
    let is_editable = inspector.store(cx).is_editable();
    let is_image = matches!(value, AttributeValue::Image(_));
    let store = inspector.parts.store.clone();
    let element_id = |what: &str| SharedString::from(format!("{what} {name}"));
    let replace = {
        let (store, name) = (store.clone(), name.to_string());
        text_button(element_id("replace"), "Replace…", cx)
            .on_click(move |_, _, cx| read_file(store.clone(), id, &name, is_image, cx))
    };
    let (value, name) = (value.clone(), name.to_string());
    let save = text_button(element_id("save"), "Save as file…", cx).on_click(move |_, _, cx| {
        let store = store.clone();
        match &value {
            AttributeValue::Image(image) => {
                let name = format!("{name}.{}", image.format_name().to_lowercase());
                write_file(store, name, image.data.clone(), cx);
            }
            AttributeValue::Binary(data) => write_file(store, name.clone(), data.to_vec(), cx),
            _ => {}
        }
    });
    div()
        .flex()
        .gap_1()
        .text_xs()
        .when(is_editable, |row| row.child(replace))
        .child(save)
        .into_any_element()
}

const MONOSPACED: &str = match cfg!(target_os = "macos") {
    true => "Menlo",
    false => "monospace",
};

/// Bytes with an unknown meaning
pub fn binary(inspector: &Inspector, id: NodeId, name: &str, data: &[u8], cx: &App) -> AnyElement {
    let theme = cx.global::<Theme>();
    let lines = data.chunks(8).take(4).map(|bytes| {
        let numbers = bytes.iter().map(|b| format!("{b:02x} "));
        let is_shown = |b: &&u8| b.is_ascii_graphic() || **b == b' ';
        let text = bytes
            .iter()
            .map(|b| if is_shown(&b) { *b as char } else { '·' });
        let numbers: String = numbers.collect();
        format!("{numbers:<24} {}", text.collect::<String>())
    });
    let value = AttributeValue::from(data.to_vec());
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(match data.len() {
            1 => "1 byte".to_string(),
            n => format!("{n} bytes"),
        })
        .child(
            div()
                .font_family(MONOSPACED)
                .text_xs()
                .text_color(theme.muted)
                .children(lines),
        )
        .child(file_buttons(inspector, id, name, &value, cx))
        .into_any_element()
}

/// The start of an array as a table, where each element can be changed
pub fn array(
    inspector: &mut Inspector,
    id: NodeId,
    key: usize,
    name: &str,
    array: &Array,
    cx: &mut Context<Inspector>,
) -> AnyElement {
    let value = AttributeValue::Array(array.clone());
    let picture = is_picture(&value).then(|| inspector.drawn(id, key, &value, 240., cx));
    let theme = cx.global::<Theme>().clone();
    let is_editable = inspector.store(cx).is_editable();
    let table = table(array);
    let columns = table.rows.first().map_or(0, Vec::len);
    let axes = array.size().len();
    let cell_width = px(64.);
    let head = div().flex().children((0..columns).map(|column| {
        div()
            .w(cell_width)
            .flex_none()
            .px_1()
            .text_color(theme.muted)
            .child(column.to_string())
    }));
    let mut lines = vec![];
    let count = table.rows.len();
    for (row, texts) in table.rows.iter().enumerate() {
        let cells = texts.iter().enumerate().map(|(column, text)| {
            let mut position = vec![0; axes];
            if let Some(last) = position.last_mut() {
                *last = if axes > 1 { column } else { row };
            }
            if axes > 1 {
                position[axes - 2] = row;
            }
            let (name, current, element) = (name.to_string(), text.clone(), array.element());
            let selector = format!("cell {row} {column}");
            div()
                .id(SharedString::from(format!("cell {name} {row} {column}")))
                .mark(|| selector)
                .w(cell_width)
                .flex_none()
                .px_1()
                .border_t_1()
                .border_r_1()
                .when(row + 1 == count, |cell| cell.border_b_1())
                .border_color(theme.border)
                .truncate()
                .child(text.clone())
                .when(is_editable, |cell| {
                    let hover = theme.hover;
                    cell.cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let at = (position.clone(), current.clone());
                            edit_element(this, id, &name, element, at, window, cx);
                        }))
                })
        });
        let cells: Vec<_> = cells.collect();
        lines.push(
            div()
                .flex()
                .child(
                    div()
                        .w(px(28.))
                        .flex_none()
                        .text_color(theme.muted)
                        .child(row.to_string()),
                )
                .children(cells),
        );
    }
    let more = match table.more {
        [false, false] => None,
        [true, false] => Some("Only the first rows are shown"),
        [false, true] => Some("Only the first columns are shown"),
        [true, true] => Some("Only the first rows and columns are shown"),
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(value.to_string())
        .children(picture)
        .child(
            div()
                .id(SharedString::from(format!("table {name}")))
                .text_xs()
                .overflow_x_scroll()
                .child(div().flex().child(div().w(px(28.)).flex_none()).child(head))
                .children(lines),
        )
        .children(more.map(|more| div().text_xs().text_color(theme.muted).child(more)))
        .into_any_element()
}

/// The bytes of one element that somebody has typed
fn parse_element(element: ElementType, size: &[usize], text: &str) -> Result<Array, String> {
    macro_rules! typed {
        ($($kind:ident $number:ty),*) => {
            match element {
                $(ElementType::$kind => {
                    let number = text.trim().parse::<$number>();
                    let number = number.map_err(|_| format!("“{text}” is not a number of the type {}", element.name()))?;
                    let count = size.iter().product::<usize>();
                    Array::new(size, &vec![number; count])
                })*
                ElementType::Bool => {
                    let value = text.trim().parse::<bool>();
                    let value = value.map_err(|_| format!("“{text}” is not true or false"))?;
                    Array::new(size, &vec![value; size.iter().product()])
                }
                ElementType::U24 | ElementType::I24 | ElementType::F16 => {
                    return Err(format!("Elements of the type {} can't be typed here", element.name()));
                }
            }
        };
    }
    let array = typed!(
        U8 u8, U16 u16, U32 u32, U64 u64, I8 i8, I16 i16, I32 i32, I64 i64, F32 f32, F64 f64
    );
    array.map_err(|e| e.to_string())
}

fn edit_element(
    inspector: &Inspector,
    id: NodeId,
    name: &str,
    element: ElementType,
    (position, text): (Vec<usize>, String),
    window: &mut Window,
    cx: &mut Context<Inspector>,
) {
    let (store, attribute) = (inspector.parts.store.clone(), name.to_string());
    let places: Vec<_> = position.iter().map(ToString::to_string).collect();
    let title = format!("{name}, element {}", places.join(", "));
    let accept = move |texts: &[SharedString], _: &mut Window, cx: &mut App| {
        let array = parse_element(element, &vec![1; position.len()], &texts[0])?;
        store.update(cx, |store, cx| {
            store.edit(cx, |tx| tx.update_array(id, &attribute, &position, &array))
        })
    };
    let inputs = vec![Input::new("Value", text)];
    inspector.parts.overlays.update(cx, |overlays, cx| {
        overlays.dialog(title, "", inputs, "Set", accept, window, cx);
    });
}

const ELEMENTS: [ElementType; 11] = [
    ElementType::Bool,
    ElementType::U8,
    ElementType::U16,
    ElementType::U32,
    ElementType::U64,
    ElementType::I8,
    ElementType::I16,
    ElementType::I32,
    ElementType::I64,
    ElementType::F32,
    ElementType::F64,
];

fn new_array(
    inspector: &Inspector,
    id: NodeId,
    name: &str,
    window: &mut Window,
    cx: &mut Context<Inspector>,
) {
    let (store, name) = (inspector.parts.store.clone(), name.to_string());
    let names: Vec<_> = ELEMENTS.iter().map(|e| e.name()).collect();
    let title = format!("A table for {name}");
    let text = format!(
        "All numbers are 0 at first. The types are {}.",
        names.join(", ")
    );
    let accept = move |texts: &[SharedString], _: &mut Window, cx: &mut App| {
        let mut elements = ELEMENTS.iter();
        let element = elements.find(|e| e.name() == texts[0].trim());
        let element = element.ok_or("There is no such type")?;
        let sizes = texts[1]
            .split(['x', '×', ',', ' '])
            .filter(|s| !s.is_empty());
        let sizes: Result<Vec<usize>, _> = sizes.map(str::parse).collect();
        let sizes = sizes.map_err(|_| "Write the size as 3 x 2, or 10 for a list")?;
        let array = Array::zeros(*element, &sizes).map_err(|e| e.to_string())?;
        store.update(cx, |store, cx| {
            store.edit(cx, |tx| tx.set_attribute(id, &name, array))
        })
    };
    let inputs = vec![Input::new("Type", "f64"), Input::new("Size", "3 x 2")];
    inspector.parts.overlays.update(cx, |overlays, cx| {
        overlays.dialog(title, text, inputs, "Add", accept, window, cx);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements() {
        let one = parse_element(ElementType::F32, &[1, 1], " 1.5 ").unwrap();
        assert_eq!(one.elements::<f32>(), Some(vec![1.5]));
        assert!(parse_element(ElementType::U8, &[1], "300").is_err());
        let numbers = &ELEMENTS[1..];
        assert!(numbers.iter().all(|e| parse_element(*e, &[1], "7").is_ok()));
        assert!(parse_element(ElementType::Bool, &[1], "true").is_ok());
        assert!(today().is_some());
    }
}
