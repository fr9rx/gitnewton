//! Draws the Markdown that people write on GitHub.

use std::ops::Range;
use std::sync::Arc;

use gitnewton_core::markdown::{Block, BlockKind, Span, parse};
use gpui::{
    AnyElement, Div, ElementId, FontStyle, FontWeight, HighlightStyle, InteractiveText,
    SharedString, StrikethroughStyle, StyledText, UnderlineStyle, div, prelude::*, px, rgb, rgba,
};

use crate::{MONO, ink, soft};

/// How far one level of list or quote moves text to the right.
const INDENT: f32 = 20.0;

/// `text` as GitHub would show it, as wide as its parent. `id` must be unique on screen.
pub fn prose(id: impl Into<ElementId>, text: &str) -> Div {
    let id = Arc::new(id.into());
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .w_full()
        .min_w_0()
        .text_size(px(15.0))
        .line_height(px(22.0))
        .text_color(ink())
        .children(parse(text).into_iter().enumerate().map(|(index, block)| {
            let id = ElementId::NamedChild(id.clone(), index.to_string().into());
            place(id, block)
        }))
}

/// Puts a block where it belongs: indented, behind a quote bar and after its mark.
fn place(id: ElementId, block: Block) -> Div {
    // The quote bar and the mark each stand for one level of depth.
    let own = u32::from(block.quoted) + u32::from(block.mark.is_some());
    let indent = block.depth.saturating_sub(own) as f32 * INDENT;
    let mark = block.mark.clone();
    let quoted = block.quoted;
    let content = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .child(draw(id, block));
    let row = div()
        .flex()
        .w_full()
        .min_w_0()
        .children(mark.map(|mark| {
            div()
                .flex_none()
                .min_w(px(INDENT))
                .pr(px(5.0))
                .child(SharedString::from(mark))
        }))
        .child(content);
    let row = if quoted {
        row.border_l_2()
            .border_color(rgba(0xffffff40))
            .pl(px(10.0))
            .text_color(soft())
    } else {
        row
    };
    div().w_full().min_w_0().pl(px(indent)).child(row)
}

/// The block itself, without what is around it.
fn draw(id: ElementId, block: Block) -> AnyElement {
    match block.kind {
        BlockKind::Rule => div()
            .w_full()
            .h(px(1.0))
            .bg(rgba(0xffffff30))
            .into_any_element(),
        BlockKind::Code => code(id, block.text).into_any_element(),
        BlockKind::Heading(level) => {
            let (size, line) = match level {
                1 => (20.0, 28.0),
                2 => (18.0, 26.0),
                _ => (16.0, 24.0),
            };
            div()
                .w_full()
                .text_size(px(size))
                .line_height(px(line))
                .font_weight(FontWeight::BOLD)
                .child(styled(id, block.text, &block.spans))
                .into_any_element()
        }
        BlockKind::Text | BlockKind::TableRow => div()
            .w_full()
            .child(styled(id, block.text, &block.spans))
            .into_any_element(),
    }
}

/// A code block: lines are never wrapped, long ones scroll sideways.
fn code(id: ElementId, text: String) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .w_full()
        .min_w_0()
        .overflow_x_scroll()
        // The up and down wheel keeps scrolling the page.
        .restrict_scroll_to_axis()
        .rounded(px(10.0))
        .bg(rgb(0x15171a))
        .font_family(MONO)
        .text_size(px(13.0))
        .line_height(px(20.0))
        .whitespace_nowrap()
        .child(
            div()
                .flex_none()
                .p(px(10.0))
                .child(SharedString::from(text)),
        )
}

/// Text with its bold, code and link parts. Links open in the browser.
fn styled(id: ElementId, text: String, spans: &[Span]) -> AnyElement {
    let highlights: Vec<(Range<usize>, HighlightStyle)> = spans
        .iter()
        .map(|span| (span.start..span.end, highlight(span)))
        .collect();
    let fonts: Vec<(Range<usize>, SharedString)> = spans
        .iter()
        .filter(|span| span.code)
        .map(|span| (span.start..span.end, MONO.into()))
        .collect();
    let (ranges, addresses): (Vec<Range<usize>>, Vec<String>) = spans
        .iter()
        .filter_map(|span| Some((span.start..span.end, span.link.clone()?)))
        .unzip();
    let text = StyledText::new(text)
        .with_highlights(highlights)
        .with_font_family_overrides(fonts);
    if ranges.is_empty() {
        return text.into_any_element();
    }
    InteractiveText::new(id, text)
        .on_click(ranges, move |index, _, cx| cx.open_url(&addresses[index]))
        .into_any_element()
}

/// How one span looks.
fn highlight(span: &Span) -> HighlightStyle {
    let link = span.link.as_ref().map(|_| rgb(0x7ab7ff));
    HighlightStyle {
        color: link.map(Into::into),
        font_weight: span.bold.then_some(FontWeight::BOLD),
        font_style: span.italic.then_some(FontStyle::Italic),
        background_color: span.code.then(|| rgba(0xffffff18).into()),
        underline: link.map(|color| UnderlineStyle {
            thickness: px(1.0),
            color: Some(color.into()),
            wavy: false,
        }),
        strikethrough: span.struck.then(|| StrikethroughStyle {
            thickness: px(1.0),
            ..Default::default()
        }),
        ..Default::default()
    }
}
