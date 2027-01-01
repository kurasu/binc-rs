//! The title bar and the edges of a window, where the desktop leaves them to programs, as GNOME does with Wayland.
//! The toolbar is the title bar then. Elsewhere, nothing of this is drawn.

use crate::icons::Icon;
use crate::theme::Theme;
use crate::widgets::{Marked, icon_button};
use gpui::{
    AnyElement, App, BoxShadow, CursorStyle, Decorations, Div, Global, MouseButton, Pixels, Point,
    ResizeEdge, Tiling, Window, WindowButton, WindowButtonLayout, WindowControls,
    WindowDecorations, black, div, prelude::*, px,
};

/// Around the window, for the shadow and to change the size with the mouse
const MARGIN: f32 = 10.;
const ROUNDING: f32 = 10.;
/// How far a corner reaches along the edges
const CORNER: f32 = 20.;

/// Desktops that draw title bars with Wayland, if a program doesn't
const WITH_TITLE_BARS: &[&str] = &["KDE", "sway", "Hyprland"];

/// Who should draw the title bar. This has to be asked for: GPUI doesn't tell when the desktop draws none.
pub fn wanted() -> Option<WindowDecorations> {
    let variable = |name| std::env::var(name).unwrap_or_default();
    let is_ours = cfg!(any(target_os = "linux", target_os = "freebsd"))
        && is_missing(
            &variable("WAYLAND_DISPLAY"),
            &variable("XDG_CURRENT_DESKTOP"),
        );
    is_ours.then_some(WindowDecorations::Client)
}

/// The desktop is a list, such as `ubuntu:GNOME`. A second title bar is better than none, so unknown ones count as
/// those without.
fn is_missing(wayland: &str, desktop: &str) -> bool {
    let has_bars = |name: &str| WITH_TITLE_BARS.iter().any(|d| d.eq_ignore_ascii_case(name));
    !wayland.is_empty() && !desktop.split(':').any(has_bars)
}

/// What only the desktop can do with a window
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Request {
    Move,
    Resize(ResizeEdge),
    Maximize,
    Minimize,
    Menu(Point<Pixels>),
}

/// A desktop without title bars, for tests. It only remembers what it was asked for.
pub struct Pretended {
    pub tiling: Tiling,
    pub layout: Option<WindowButtonLayout>,
    pub controls: WindowControls,
    pub asked: Vec<Request>,
}

impl Global for Pretended {}

pub fn ask(request: Request, window: &Window, cx: &mut App) {
    if cx.has_global::<Pretended>() {
        cx.global_mut::<Pretended>().asked.push(request);
        return;
    }
    match request {
        Request::Move => window.start_window_move(),
        Request::Resize(edge) => window.start_window_resize(edge),
        Request::Maximize => window.zoom_window(),
        Request::Minimize => window.minimize_window(),
        Request::Menu(at) => window.show_window_menu(at),
    }
}

/// What has to be drawn for a window now
#[derive(Clone, Copy)]
pub struct Frame {
    /// The sides at the edge of the screen or of another window. `None` if the desktop draws the title bar.
    tiling: Option<Tiling>,
    layout: Option<WindowButtonLayout>,
    controls: WindowControls,
}

impl Frame {
    pub fn of(window: &Window, cx: &App) -> Frame {
        if let Some(pretended) = cx.try_global::<Pretended>() {
            return Frame {
                tiling: Some(pretended.tiling),
                layout: pretended.layout,
                controls: pretended.controls,
            };
        }
        let tiling = match window.window_decorations() {
            Decorations::Server => None,
            Decorations::Client { .. } if window.is_fullscreen() => Some(Tiling::tiled()),
            Decorations::Client { tiling } => Some(tiling),
        };
        Frame {
            tiling,
            layout: cx.button_layout(),
            controls: window.window_controls(),
        }
    }

    pub fn is_ours(&self) -> bool {
        self.tiling.is_some()
    }

    pub fn can_maximize(&self) -> bool {
        self.controls.maximize
    }

    fn sides(&self) -> Tiling {
        self.tiling.unwrap_or_else(Tiling::tiled)
    }

    /// What is drawn in a corner needs the same rounding, because GPUI only cuts off rectangles
    pub fn round_top(&self, element: Div, radius: f32) -> Div {
        let sides = self.sides();
        element
            .when(!sides.top && !sides.left, |e| e.rounded_tl(px(radius)))
            .when(!sides.top && !sides.right, |e| e.rounded_tr(px(radius)))
    }

    pub fn round_bottom(&self, element: Div, radius: f32) -> Div {
        let sides = self.sides();
        element
            .when(!sides.bottom && !sides.left, |e| e.rounded_bl(px(radius)))
            .when(!sides.bottom && !sides.right, |e| e.rounded_br(px(radius)))
    }

    /// For everything that fills the window inside of its border
    pub fn round(&self, element: Div) -> Div {
        self.round_bottom(self.round_top(element, INSIDE), INSIDE)
    }

    /// The buttons at the left and right end of the title bar, as they are set for this desktop
    pub fn buttons(
        &self,
        close: impl Fn(&mut Window, &mut App) + Clone + 'static,
        cx: &App,
    ) -> (Vec<AnyElement>, Vec<AnyElement>) {
        if !self.is_ours() {
            return (vec![], vec![]);
        }
        let usual = [
            WindowButton::Minimize,
            WindowButton::Maximize,
            WindowButton::Close,
        ];
        let layout = self.layout.unwrap_or(WindowButtonLayout {
            left: [None; 3],
            right: usual.map(Some),
        });
        let is_maximized = self.sides() == Tiling::tiled();
        let button = |kind: WindowButton| {
            let (icon, says) = match kind {
                WindowButton::Minimize if self.controls.minimize => (Icon::Minimize, "Minimize"),
                WindowButton::Maximize if self.controls.maximize && is_maximized => {
                    (Icon::Restore, "Make smaller again")
                }
                WindowButton::Maximize if self.controls.maximize => (Icon::Maximize, "Maximize"),
                WindowButton::Close => (Icon::Close, "Close"),
                _ => return None,
            };
            let close = close.clone();
            let button = icon_button(kind.id(), icon, says, cx)
                .mark(|| format!("window {}", kind.id()))
                .on_click(move |_, window, cx| match kind {
                    WindowButton::Minimize => ask(Request::Minimize, window, cx),
                    WindowButton::Maximize => ask(Request::Maximize, window, cx),
                    WindowButton::Close => close(window, cx),
                });
            Some(button.into_any_element())
        };
        let side = |kinds: [Option<WindowButton>; 3]| {
            kinds.into_iter().flatten().filter_map(button).collect()
        };
        (side(layout.left), side(layout.right))
    }

    /// The window with its border, shadow and edges. Without them, only the content.
    pub fn around(&self, content: Div, window: &mut Window, cx: &App) -> AnyElement {
        let Some(sides) = self.tiling else {
            return content.into_any_element();
        };
        // Menus stay inside of it
        let margin = if sides == Tiling::tiled() { 0. } else { MARGIN };
        window.set_client_inset(px(margin));
        let theme = cx.global::<Theme>();
        let content = self.round_bottom(self.round_top(content, ROUNDING), ROUNDING);
        let content = content
            .border_color(theme.border)
            .when(!sides.top, |c| c.border_t_1())
            .when(!sides.bottom, |c| c.border_b_1())
            .when(!sides.left, |c| c.border_l_1())
            .when(!sides.right, |c| c.border_r_1())
            .when(!sides.is_tiled(), |c| {
                let shadow = BoxShadow::new(px(0.), px(1.), black().opacity(0.35));
                c.shadow(vec![shadow.blur_radius(px(MARGIN / 2.))])
            });
        div()
            .size_full()
            .relative()
            .when(!sides.top, |d| d.pt(px(MARGIN)))
            .when(!sides.bottom, |d| d.pb(px(MARGIN)))
            .when(!sides.left, |d| d.pl(px(MARGIN)))
            .when(!sides.right, |d| d.pr(px(MARGIN)))
            .child(content)
            .children(edges(sides).into_iter().flat_map(edge))
            .into_any_element()
    }
}

/// The radius inside of the border
pub const INSIDE: f32 = ROUNDING - 1.;

/// The edges that can be dragged. Corners come last, so that they are above the others.
fn edges(tiling: Tiling) -> Vec<ResizeEdge> {
    let (top, bottom) = (!tiling.top, !tiling.bottom);
    let (left, right) = (!tiling.left, !tiling.right);
    let all = [
        (top, ResizeEdge::Top),
        (bottom, ResizeEdge::Bottom),
        (left, ResizeEdge::Left),
        (right, ResizeEdge::Right),
        (top && left, ResizeEdge::TopLeft),
        (top && right, ResizeEdge::TopRight),
        (bottom && left, ResizeEdge::BottomLeft),
        (bottom && right, ResizeEdge::BottomRight),
    ];
    let free = all.into_iter().filter(|(is_free, _)| *is_free);
    free.map(|(_, edge)| edge).collect()
}

fn edge(edge: ResizeEdge) -> impl Iterator<Item = Div> {
    let (margin, corner) = (px(MARGIN), px(CORNER));
    let strip = || div().absolute();
    // A corner is two strips, and what is between them belongs to the window
    let strips = match edge {
        ResizeEdge::Top => vec![strip().top_0().left_0().w_full().h(margin)],
        ResizeEdge::Bottom => vec![strip().bottom_0().left_0().w_full().h(margin)],
        ResizeEdge::Left => vec![strip().top_0().left_0().h_full().w(margin)],
        ResizeEdge::Right => vec![strip().top_0().right_0().h_full().w(margin)],
        ResizeEdge::TopLeft => vec![
            strip().top_0().left_0().w(corner).h(margin),
            strip().top_0().left_0().w(margin).h(corner),
        ],
        ResizeEdge::TopRight => vec![
            strip().top_0().right_0().w(corner).h(margin),
            strip().top_0().right_0().w(margin).h(corner),
        ],
        ResizeEdge::BottomLeft => vec![
            strip().bottom_0().left_0().w(corner).h(margin),
            strip().bottom_0().left_0().w(margin).h(corner),
        ],
        ResizeEdge::BottomRight => vec![
            strip().bottom_0().right_0().w(corner).h(margin),
            strip().bottom_0().right_0().w(margin).h(corner),
        ],
    };
    let cursor = match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    };
    strips.into_iter().map(move |strip| {
        strip
            .cursor(cursor)
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                ask(Request::Resize(edge), window, cx);
            })
            .mark(|| format!("edge {edge:?}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_draws_the_title_bar() {
        assert!(is_missing("wayland-0", "GNOME"));
        assert!(is_missing("wayland-0", "ubuntu:GNOME"));
        assert!(is_missing("wayland-0", ""));
        assert!(!is_missing("wayland-0", "KDE"));
        assert!(!is_missing("wayland-1", "sway"));
        // With X11, the window manager does
        assert!(!is_missing("", "GNOME"));
    }

    #[test]
    fn edges_at_the_screen_stay() {
        assert_eq!(edges(Tiling::default()).len(), 8);
        assert_eq!(edges(Tiling::tiled()), []);
        // The left half of the screen
        let half = Tiling {
            right: false,
            ..Tiling::tiled()
        };
        assert_eq!(edges(half), [ResizeEdge::Right]);
    }
}
