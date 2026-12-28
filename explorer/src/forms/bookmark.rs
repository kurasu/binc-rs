//! The form for `binc.bookmark`, and the bookmarks in other things, which are their links

use super::{field_row, form, note, others, picture, warning};
use crate::app;
use crate::conventions::{ADDED, BOOKMARK, ICON, TimeUse, URL, children, text, time};
use crate::fields::Slot;
use crate::icons::Icon;
use crate::inspector::{Inspector, remove_button, row, unknown_value};
use crate::overlays::{Parts, Run};
use crate::places::Place;
use crate::services::Services;
use crate::theme::Theme;
use crate::tree::node_title;
use crate::widgets::{Marked, heading, icon, link, text_button};
use binc::node_id::NodeId;
use binc::node_store::Node;
use binc_conventions::bookmark::{Address, Opening, complete};
use binc_repo::View;
use binc_view::changes::format_time;
use gpui::{AnyElement, App, Context, Window, div, prelude::*, px};
use std::rc::Rc;

pub fn render(
    inspector: &mut Inspector,
    view: &View,
    node: &Node,
    window: &mut Window,
    cx: &mut Context<Inspector>,
) -> AnyElement {
    let theme = cx.global::<Theme>().clone();
    let (nodes, id, at) = (view.nodes(), node.id, (view, node.id));
    let url = text(nodes, id, URL).unwrap_or("");
    let mut rows = vec![field_row(
        "Address",
        at,
        Slot::Text(URL.into()),
        inspector,
        window,
        cx,
    )];
    rows.extend(about_address(inspector, id, url, cx));

    let added = Slot::Time(ADDED.into(), TimeUse::Moment);
    let when = time(nodes, id, ADDED).filter(|time| TimeUse::Moment.accepts(time));
    let when = when.map(|time| {
        let text = u64::try_from(time.value()).ok().and_then(format_time);
        let text = text.unwrap_or_else(|| time.to_string());
        div()
            .pt(px(3.))
            .text_color(theme.muted)
            .child(text)
            .into_any_element()
    });
    let when = when.or_else(|| unknown_value(view, id, &added, cx));
    rows.extend(when.map(|when| row("Added", when, cx)));
    let icon = picture(inspector, view, id, ICON, 48., cx);
    rows.push(row("Icon", icon, cx));
    let text = Slot::Text("text".into());
    rows.push(field_row("Text", at, text, inspector, window, cx));
    rows.extend(others(view, node, &[], cx));
    form(rows)
}

/// Where the address leads to, with a button to open it, or what is wrong with it
fn about_address(inspector: &Inspector, id: NodeId, url: &str, cx: &App) -> Option<AnyElement> {
    if url.is_empty() {
        return None;
    }
    let muted = cx.global::<Theme>().muted;
    let Some(address) = Address::read(url) else {
        let line = div().flex_1().min_w_0().flex().flex_col().items_start();
        let line = line.child(warning("This isn't a whole address.", cx));
        let whole = complete(url).filter(|_| inspector.store(cx).is_editable());
        let button = whole.map(|whole| {
            let store = inspector.parts.store.clone();
            link("complete address", format!("Use {whole}"), cx)
                .text_xs()
                .mark(|| "complete address".to_string())
                .on_click(move |_, _, cx| {
                    store.update(cx, |store, cx| {
                        store.try_edit(cx, |tx| tx.set_string(id, URL, &whole));
                    });
                })
        });
        return Some(row("", line.children(button), cx));
    };
    if address.opening == Opening::Never {
        let text = "Addresses of this kind are never opened, because they could run something or read files.";
        return Some(row("", div().flex_1().min_w_0().child(note(text, cx)), cx));
    }
    let host = address.host.clone().map(|host| {
        let host = div().text_color(muted).child(format!("on {host}"));
        host.mark(|| "host".to_string())
    });
    let line = div().flex_1().min_w_0().flex().flex_wrap().gap_2();
    let line = line.items_center();
    let line = line.child(open_button(id, address, &inspector.parts, cx));
    Some(row("", line.children(host), cx))
}

fn open_button(id: NodeId, address: Address, parts: &Parts, cx: &App) -> AnyElement {
    let parts = parts.clone();
    text_button(("open", id.index()), "Open", cx)
        .mark(|| format!("open {id}"))
        .on_click(move |_, window, cx| open(&address, &parts, window, cx))
        .into_any_element()
}

fn open(address: &Address, parts: &Parts, window: &mut Window, cx: &mut App) {
    let url = address.url.clone();
    match address.opening {
        Opening::Never => {}
        Opening::Directly if address.is_binc() => {
            // A node can come after the document, as its id
            let (document, node) = url.split_once('#').unwrap_or((&url, ""));
            let node = node.parse().ok().map(NodeId::new);
            match Place::parse(document) {
                Ok(place) => app::show(place, node, cx),
                Err(error) => parts.store.update(cx, |store, cx| {
                    store.tell(format!("{url} can't be opened: {error}"), cx);
                }),
            }
        }
        Opening::Directly => cx.global::<Services>().open_url(&url, cx),
        Opening::AfterAsking => {
            let text = format!("Another program opens it:\n{url}");
            let nothing: Run = Rc::new(|_, _| {});
            let open: Run = Rc::new(move |_, cx| {
                cx.global::<Services>().open_url(&url, cx);
            });
            let answers = vec![("Cancel", nothing), ("Open", open)];
            parts.overlays.update(cx, |overlays, cx| {
                overlays.ask("Open this address?", text, answers, window, cx);
            });
        }
    }
}

/// The bookmarks directly in something else, with a button for more
pub fn links(
    inspector: &Inspector,
    view: &View,
    id: NodeId,
    cx: &mut Context<Inspector>,
) -> AnyElement {
    let theme = cx.global::<Theme>().clone();
    let nodes = view.nodes();
    let is_editable = inspector.store(cx).is_editable();
    let add = text_button("add link", "Add link", cx)
        .mark(|| "add link".to_string())
        .on_click(cx.listener(move |this, _, window, cx| {
            let store = this.parts.store.clone();
            let new = store.update(cx, |store, cx| store.add_typed(BOOKMARK, id, cx));
            if new.is_some() {
                // The new one is selected now, and needs a name
                window.defer(cx, |window, cx| {
                    window.dispatch_action(Box::new(crate::tree::Rename), cx);
                });
            }
        }));
    let rows = children(nodes, id, BOOKMARK).into_iter().filter_map(|id| {
        let address = text(nodes, id, URL).and_then(Address::read);
        let address = address.filter(|address| address.opening != Opening::Never);
        let host = address.as_ref().and_then(|address| address.host.clone());
        let store = inspector.parts.store.clone();
        let name = link(("link", id.index()), node_title(view, view.get(id)?), cx)
            .text_color(theme.text)
            .on_click(move |_, _, cx| store.update(cx, |store, cx| store.select(id, cx)));
        let host = host.map(|host| div().text_xs().text_color(theme.muted).child(host));
        let name = div().flex_1().min_w_0().child(name).children(host);
        let open = address.map(|address| open_button(id, address, &inspector.parts, cx));
        let row = div().flex().items_center().gap_2();
        let row = row.child(icon(Icon::Link, 15., theme.muted)).child(name);
        Some(row.children(open).when(is_editable, |row| {
            row.child(remove_button(id, "Remove", &inspector.parts, cx))
        }))
    });
    let rows: Vec<_> = rows.collect();
    let add = is_editable.then(|| add.into_any_element());
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(heading("Links", add, cx))
        .children(rows)
        .into_any_element()
}
