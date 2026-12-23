//! Small elements that are used in several places

use crate::icons::Icon;
use crate::theme::Theme;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, ElementId, Entity, Hsla, MouseButton, SharedString,
    Stateful, Svg, Window, div, prelude::*, px, svg,
};

/// Where elements were drawn last, for tests that click on them
#[derive(Default)]
pub struct Marks(pub std::collections::HashMap<String, gpui::Bounds<gpui::Pixels>>);

impl gpui::Global for Marks {}

pub trait Marked: ParentElement + Sized {
    /// Give an element a name for tests. Does nothing in a release.
    #[cfg(debug_assertions)]
    fn mark(self, name: impl FnOnce() -> String) -> Self {
        let name = name();
        let remember = move |bounds, _: &mut Window, cx: &mut App| {
            if cx.has_global::<Marks>() {
                cx.global_mut::<Marks>().0.insert(name, bounds);
            }
        };
        let mark = gpui::canvas(remember, |_, _, _, _| {});
        self.child(mark.absolute().top_0().left_0().size_full())
    }

    #[cfg(not(debug_assertions))]
    fn mark(self, _: impl FnOnce() -> String) -> Self {
        self
    }
}

impl<E: ParentElement> Marked for E {}

pub fn icon(icon: Icon, size: f32, color: Hsla) -> Svg {
    let icon = svg().path(icon.path()).size(px(size)).flex_none();
    icon.text_color(color)
}

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>();
        div()
            .max_w(px(420.))
            .px_2()
            .py_1()
            .rounded_md()
            .bg(theme.text)
            .text_color(theme.background)
            .text_xs()
            .child(self.0.clone())
    }
}

/// What an element says when the mouse rests on it
pub fn tooltip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tooltip(text.clone())).into()
}

/// A button with an icon. The tooltip says what it does.
pub fn icon_button(
    id: impl Into<ElementId>,
    kind: Icon,
    says: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.global::<Theme>();
    let hover = theme.hover;
    div()
        .id(id)
        .size(px(26.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        // What is behind it must not be selected or dragged
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .tooltip(tooltip(says))
        .child(icon(kind, 16., theme.text.opacity(0.75)))
}

/// A button that can't be used now looks different, and does nothing
pub fn enabled_if(
    button: Stateful<Div>,
    is_enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    match is_enabled {
        true => button.on_click(on_click),
        false => button.opacity(0.35).cursor_default(),
    }
}

/// A button for something that is on, or isn't
pub fn switched(button: Stateful<Div>, is_on: bool, cx: &App) -> Stateful<Div> {
    let theme = cx.global::<Theme>();
    button.when(is_on, |button| button.bg(theme.selected))
}

pub fn text_button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.global::<Theme>();
    let hover = theme.hover;
    div()
        .id(id)
        .px_2()
        .py(px(2.))
        .flex_none()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(text.into())
}

/// Something that can be clicked in a text
pub fn link(id: impl Into<ElementId>, text: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    let theme = cx.global::<Theme>();
    div()
        .id(id)
        .min_w_0()
        .truncate()
        .text_color(theme.accent)
        .cursor_pointer()
        .hover(|style| style.underline())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(text.into())
}

/// A short text with a background, such as a tag
pub fn chip(id: impl Into<ElementId>, text: impl Into<SharedString>, cx: &App) -> Stateful<Div> {
    let theme = cx.global::<Theme>();
    div()
        .id(id)
        .flex_none()
        .max_w(px(180.))
        .px(px(6.))
        .rounded_md()
        .bg(theme.hover)
        .text_xs()
        .text_color(theme.muted)
        .truncate()
        .child(text.into())
}

/// The frame around a field
pub fn field_box(field: &Entity<crate::field::Field>, window: &Window, cx: &App) -> Div {
    let theme = cx.global::<Theme>();
    let is_focused = field.read(cx).is_focused(window);
    div()
        .flex_1()
        .min_w_0()
        .px(px(6.))
        .py(px(2.))
        .rounded_md()
        .border_1()
        .border_color(if is_focused {
            theme.accent
        } else {
            theme.border
        })
        .bg(theme.background)
        .child(field.clone())
}

/// The title of a part of a panel, with buttons at its end
pub fn heading(
    text: impl Into<SharedString>,
    buttons: impl IntoIterator<Item = AnyElement>,
    cx: &App,
) -> Div {
    let theme = cx.global::<Theme>();
    div()
        .flex()
        .items_center()
        .gap_1()
        .min_h(px(26.))
        .text_color(theme.muted)
        .child(
            div()
                .flex_1()
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(text.into()),
        )
        .children(buttons)
}
