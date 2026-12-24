//! The list of pull requests.

use gitnewton_core::pulls::{Checks, Decision, Filter, Label, State, Summary, ago};
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, IntoElement, Rgba, SharedString, div,
    prelude::*, px, rgb, rgba, uniform_list,
};

use super::Pulls;
use crate::{
    added, ink,
    parts::{Tone, button, quiet_button, some, title},
    removed, soft,
};

const ROW: f32 = 64.0;

impl Pulls {
    pub(super) fn list_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let home = self.home.as_ref();
        let filters = [
            (Filter::Open, "Open"),
            (Filter::Merged, "Merged"),
            (Filter::Closed, "Closed"),
            (Filter::All, "All"),
        ];
        let filters = filters.map(|(filter, name)| {
            tab(name, name.into(), self.filter == filter).on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| this.set_filter(filter, cx)),
            )
        });
        let can_make = home.is_some();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(title("Pull requests").mr(px(130.0)))
            .child(
                div()
                    .mt(px(2.0))
                    .text_size(px(15.0))
                    .text_color(soft())
                    .child(match home {
                        Some(home) => SharedString::from(home.name.clone()),
                        None => "GitHub".into(),
                    }),
            )
            .child(
                div()
                    .mt(px(14.0))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .children(filters)
                    .child(div().flex_1().min_w(px(180.0)).child(self.search.clone()))
                    .child(button(
                        "new pull",
                        "New pull request…",
                        Tone::Main,
                        can_make.then(|| -> Box<dyn Fn(&_, &mut _, &mut _)> {
                            Box::new(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.emit(super::PullsEvent::WantsNew);
                            }))
                        }),
                    )),
            )
            .child(self.list_body(cx))
    }

    fn list_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let words = |text: String| {
            div()
                .mt(px(24.0))
                .text_color(soft())
                .child(text)
                .into_any_element()
        };
        if self.page.pulls.is_empty() {
            if let Some(why) = &self.failed {
                return div()
                    .mt(px(20.0))
                    .child(
                        div()
                            .p(px(14.0))
                            .rounded(px(14.0))
                            .bg(rgb(0x3a1e1c))
                            .child(why.clone()),
                    )
                    .child(div().mt(px(12.0)).flex().child(button(
                        "again",
                        "Try again",
                        Tone::Plain,
                        Some(Box::new(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.load_list(cx)),
                        )),
                    )))
                    .into_any_element();
            }
            if self.listing {
                return words("Asking GitHub…".into());
            }
            let kind = match self.filter {
                Filter::Open => "open ",
                Filter::Merged => "merged ",
                Filter::Closed => "closed ",
                Filter::All => "",
            };
            return words(format!("There are no {kind}pull requests that match."));
        }
        let pulls = self.page.pulls.clone();
        let more = usize::from(self.page.next.is_some());
        let listing = self.listing;
        let view = cx.entity();
        let count = pulls.len();
        let about = if more > 0 {
            format!("{count} of {}", self.page.total)
        } else {
            some(count, "pull request")
        };
        div()
            .mt(px(12.0))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .mb(px(6.0))
                    .text_size(px(14.0))
                    .text_color(soft())
                    .child(if listing {
                        format!("{about}, asking GitHub…")
                    } else {
                        about
                    }),
            )
            .child(
                uniform_list("pulls", count + more, move |range, _, _| {
                    range
                        .map(|index| {
                            let view = view.clone();
                            let Some(pull) = pulls.get(index) else {
                                return div()
                                    .id(index)
                                    .h(px(ROW))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(quiet_button("more", "Show more", move |_, _, cx| {
                                        view.update(cx, |this, cx| this.load_more(cx));
                                    }));
                            };
                            let number = pull.number;
                            row(pull).id(index).on_click(move |_: &ClickEvent, _, cx| {
                                view.update(cx, |this, cx| this.open_pull(number, cx));
                            })
                        })
                        .collect()
                })
                .flex_1()
                .min_h_0(),
            )
            .into_any_element()
    }
}

fn row(pull: &Summary) -> Div {
    let checks = match pull.checks {
        Checks::None => None,
        Checks::Running => Some(("Checks run", rgb(0xffb84d))),
        Checks::Passed => Some(("Checks passed", added())),
        Checks::Failed => Some(("Checks failed", removed())),
    };
    let decision = match pull.decision {
        Decision::None => None,
        Decision::Needed => Some(("Review needed", soft())),
        Decision::Approved => Some(("Approved", added())),
        Decision::ChangesWanted => Some(("Changes requested", removed())),
    };
    let signs = [decision, checks].into_iter().flatten();
    let signs = signs.filter(|_| pull.state == State::Open);
    div()
        .w_full()
        .h(px(ROW))
        .px(px(12.0))
        .flex()
        .items_center()
        .gap(px(12.0))
        .rounded(px(12.0))
        .cursor_pointer()
        .hover(|row| row.bg(rgba(0xffffff14)))
        .child(div().flex_none().w(px(66.0)).flex().child(state_pill(pull)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(SharedString::from(pull.title.clone())),
                        )
                        .children(pull.labels.iter().take(3).map(label)),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(14.0))
                        .text_color(soft())
                        .child(format!(
                            "#{} by {}, {}, {} → {}",
                            pull.number,
                            pull.author,
                            ago(&pull.created),
                            pull.head,
                            pull.base
                        )),
                ),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .items_end()
                .text_size(px(14.0))
                .children(signs.map(|(text, color)| div().text_color(color).child(text))),
        )
        .when(pull.comments > 0, |row| {
            row.child(
                div()
                    .flex_none()
                    .text_size(px(14.0))
                    .text_color(soft())
                    .child(some(pull.comments as usize, "comment")),
            )
        })
}

pub(super) fn state_pill(pull: &Summary) -> Div {
    let (text, color) = match pull.state {
        State::Open if pull.draft => ("Draft", rgb(0x59606b)),
        State::Open => ("Open", rgb(0x24713a)),
        State::Merged => ("Merged", rgb(0x6f46b8)),
        State::Closed => ("Closed", rgb(0xa33a30)),
    };
    pill(text.into(), color, rgb(0xffffff))
}

pub(super) fn pill(text: SharedString, fill: Rgba, color: Rgba) -> Div {
    div()
        .flex_none()
        .h(px(22.0))
        .px(px(9.0))
        .flex()
        .items_center()
        .rounded(px(11.0))
        .bg(fill)
        .text_color(color)
        .text_size(px(13.0))
        .line_height(px(18.0))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .child(text)
}

pub(super) fn label(label: &Label) -> Div {
    let fill = rgb(label.color);
    let light = fill.r * 0.3 + fill.g * 0.59 + fill.b * 0.11;
    let color = if light > 0.55 {
        rgb(0x191b1f)
    } else {
        rgb(0xffffff)
    };
    pill(label.name.clone().into(), fill, color)
}

/// One of several choices, of which one is on.
pub(super) fn tab(id: &'static str, text: SharedString, on: bool) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(34.0))
        .px(px(14.0))
        .flex()
        .items_center()
        .rounded(px(17.0))
        .text_size(px(15.0))
        .whitespace_nowrap()
        .cursor_pointer()
        .text_color(if on { ink() } else { soft() })
        .when(on, |tab| {
            tab.bg(rgba(0xffffff26)).font_weight(FontWeight::MEDIUM)
        })
        .hover(|tab| tab.bg(rgba(0xffffff1c)))
        .child(text)
}
