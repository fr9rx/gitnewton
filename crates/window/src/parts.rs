//! Small pieces that several parts of the window use.

use gitnewton_core::diff::{Line, LineKind};
use gitnewton_glass::{PanelStyle, paint_panel};
use gpui::{
    AnyElement, App, Bounds, BoxShadow, ClickEvent, Div, ElementId, FontWeight, Pixels, Rgba,
    SharedString, Stateful, Window, canvas, div, point, prelude::*, px, rgb, rgba,
};

use crate::{added, ink, removed, soft};

pub const DIFF_LINE: f32 = 22.4;

/// Fills its parent with a glass panel.
pub fn glass(style: PanelStyle) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| paint_panel(window, bounds, style),
    )
    .absolute()
    .inset_0()
}

pub fn shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: gpui::black().opacity(0.45),
        offset: point(px(0.0), px(14.0)),
        blur_radius: px(20.0),
        spread_radius: px(0.0),
        inset: false,
    }]
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// The one thing most people want here.
    Main,
    Plain,
    /// It can lose work.
    Danger,
}

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A button with text. Without `on_click` it is greyed out.
pub fn button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    tone: Tone,
    on_click: Option<OnClick>,
) -> Stateful<Div> {
    let (fill, hovered, color) = match tone {
        Tone::Main => (rgb(0xf3f4f1), rgb(0xffffff), rgb(0x191b1f)),
        Tone::Plain => (rgba(0xffffff17), rgba(0xffffff2b), ink()),
        Tone::Danger => (rgb(0xb3372c), rgb(0xcc4a3e), rgb(0xffffff)),
    };
    let enabled = on_click.is_some();
    div()
        .id(id)
        .flex_none()
        .h(px(36.0))
        .px(px(16.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(18.0))
        .text_size(px(15.0))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .bg(fill)
        .text_color(color)
        .child(text.into())
        .when(!enabled, |button| button.opacity(0.45))
        .when_some(on_click, |button, on_click| {
            button
                .cursor_pointer()
                .hover(move |button| button.bg(hovered))
                .on_click(on_click)
        })
}

/// A button without a background, for lists and corners.
pub fn quiet_button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(28.0))
        .px(px(10.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(14.0))
        .text_size(px(14.0))
        .text_color(soft())
        .whitespace_nowrap()
        .cursor_pointer()
        .hover(|button| button.bg(rgba(0xffffff21)).text_color(ink()))
        .on_click(on_click)
        .child(text.into())
}

pub fn close_button(
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id("close")
        .absolute()
        .right(px(12.0))
        .top(px(12.0))
        .size(px(44.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(22.0))
        .text_size(px(24.0))
        .cursor_pointer()
        .hover(|button| button.bg(rgb(0x363a43)))
        .on_click(on_click)
        .child("×")
}

pub fn title(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(22.0))
        .line_height(px(26.4))
        .font_weight(FontWeight::BOLD)
        .child(text.into())
}

/// `+3 −1` in their colours.
pub fn counts(added_lines: u32, removed_lines: u32) -> Div {
    div()
        .flex_none()
        .flex()
        .gap(px(6.0))
        .child(div().text_color(added()).child(format!("+{added_lines}")))
        .child(
            div()
                .text_color(removed())
                .child(format!("−{removed_lines}")),
        )
}

/// `3 files`, `1 file`
pub fn some(count: usize, thing: &str) -> String {
    format!("{count} {thing}{}", if count == 1 { "" } else { "s" })
}

pub fn diff_line(line: &Line) -> AnyElement {
    let (mark, text, fill) = match line.kind {
        LineKind::Same => (" ", ink(), None),
        LineKind::Added => ("+", added(), Some(rgb(0x17301d))),
        LineKind::Removed => ("-", removed(), Some(rgb(0x3a1e1c))),
        LineKind::Note => ("", soft(), Some(rgb(0x1d2026))),
    };
    let number = match line.number {
        0 => String::new(),
        number => number.to_string(),
    };
    div()
        .h(px(DIFF_LINE))
        .w_full()
        .px(px(14.0))
        .flex()
        .whitespace_nowrap()
        .overflow_hidden()
        .text_color(text)
        .when_some(fill, |row, fill| row.bg(fill))
        .child(
            div()
                .flex_none()
                .w(px(54.0))
                .text_color(rgb(0x7d838d))
                .child(number),
        )
        .child(SharedString::from(format!("{mark} {}", line.text)))
        .into_any_element()
}

/// The branch colour with a third of white, for text on glass.
pub fn lighter(color: u32) -> Rgba {
    let mut color = rgb(color);
    for part in [&mut color.r, &mut color.g, &mut color.b] {
        *part = *part * 0.65 + 0.35;
    }
    color
}
