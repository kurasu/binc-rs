//! Pictures in the document, ready to be drawn. Reading one can take long, so another thread does it.

use binc::attributes::AttributeValue;
use binc::node_id::NodeId;
use binc_view::values::{Picture, picture};
use gpui::{App, AppContext, Context, RenderImage, SharedString, Task};
use image::{Frame, RgbaImage};
use std::collections::HashMap;
use std::sync::Arc;

/// Larger ones are made smaller
const LARGEST: usize = 1024;

pub enum State {
    Reading(#[allow(dead_code)] Task<()>),
    Ready {
        image: Arc<RenderImage>,
        original: [usize; 2],
    },
    Failed(SharedString),
}

struct Entry {
    value: AttributeValue,
    state: State,
    is_used: bool,
}

#[derive(Default)]
pub struct Pictures(HashMap<(NodeId, usize), Entry>);

fn is_same(a: &AttributeValue, b: &AttributeValue) -> bool {
    match (a, b) {
        // This is asked for every frame, and the bytes never change
        (AttributeValue::Image(a), AttributeValue::Image(b)) => Arc::ptr_eq(&a.data, &b.data),
        (a, b) => a.is_same(b),
    }
}

impl Pictures {
    /// The picture for an attribute. It is read again only if the value is another one.
    pub fn get(
        &mut self,
        node: NodeId,
        attribute: usize,
        value: &AttributeValue,
        cx: &mut Context<Self>,
    ) -> &State {
        let key = (node, attribute);
        let is_known = (self.0.get(&key)).is_some_and(|entry| is_same(&entry.value, value));
        if !is_known {
            if let Some(old) = self.0.remove(&key) {
                forget(old, cx);
            }
            let read = value.clone();
            let reading = cx.background_spawn(async move { picture(&read, LARGEST) });
            let task = cx.spawn(async move |this, cx| {
                let result = reading.await;
                let _ = this.update(cx, |pictures, cx| {
                    if let Some(entry) = pictures.0.get_mut(&key) {
                        entry.state = match result {
                            Ok(picture) => ready(picture),
                            Err(e) => State::Failed(e.into()),
                        };
                    }
                    cx.notify();
                });
            });
            let entry = Entry {
                value: value.clone(),
                state: State::Reading(task),
                is_used: true,
            };
            self.0.insert(key, entry);
        }
        let entry = self.0.get_mut(&key).expect("it was added");
        entry.is_used = true;
        &entry.state
    }

    /// Free those that were not shown since the last time
    pub fn sweep(&mut self, cx: &mut App) {
        let unused = self.0.extract_if(|_, entry| !entry.is_used);
        for (_, entry) in unused.collect::<Vec<_>>() {
            forget(entry, cx);
        }
        self.0.values_mut().for_each(|entry| entry.is_used = false);
    }
}

fn forget(entry: Entry, cx: &mut App) {
    if let State::Ready { image, .. } = entry.state {
        cx.drop_image(image, None);
    }
}

fn ready(picture: Picture) -> State {
    let Picture {
        original,
        size: [width, height],
        mut rgba,
    } = picture;
    // GPUI wants blue first
    let (pixels, _) = rgba.as_chunks_mut::<4>();
    pixels.iter_mut().for_each(|pixel| pixel.swap(0, 2));
    match RgbaImage::from_raw(width as u32, height as u32, rgba) {
        Some(image) => State::Ready {
            image: Arc::new(RenderImage::new([Frame::new(image)])),
            original,
        },
        None => State::Failed("The image can't be shown".into()),
    }
}
