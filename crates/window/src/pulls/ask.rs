//! Questions about pull requests. Whatever other people will see is asked here first.

use gitnewton_core::pulls::{Merging, Pull, Verdict, Way};
use gpui::{
    AnyElement, ClickEvent, Context, Div, IntoElement, MouseButton, SharedString, div,
    prelude::{FluentBuilder, *},
    px, rgb, rgba,
};

use super::{Ask, Pick, Pulls, PullsEvent, list::tab, short_path};
use crate::{
    parts::{Tone, button, shadow, some, title},
    soft, solid,
};

/// The box of a question. In a low window its content scrolls, and the answers stay in view.
struct Plate {
    width: f32,
    content: Div,
    foot: Option<Div>,
}

impl Plate {
    fn foot(mut self, foot: Div) -> Self {
        self.foot = Some(foot);
        self
    }

    fn draw(self) -> Div {
        div()
            .w(px(self.width))
            .max_h_full()
            .py(px(24.0))
            .flex()
            .flex_col()
            .rounded(px(24.0))
            .bg(solid())
            .shadow(shadow())
            .child(
                div()
                    .id("question")
                    .min_h_0()
                    .px(px(24.0))
                    .overflow_y_scroll()
                    .child(self.content),
            )
            .children(
                self.foot
                    .map(|foot| div().flex_none().pt(px(12.0)).px(px(24.0)).child(foot)),
            )
    }
}

impl ParentElement for Plate {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.content.extend(elements);
    }
}

impl FluentBuilder for Plate {}

impl Pulls {
    pub(super) fn question(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ask = self.ask.as_ref()?;
        let content = match ask {
            Ask::Merge { way, later } => self.merge_question(*way, *later, cx),
            Ask::Review(verdict) => self.review_question(*verdict, cx),
            Ask::Close => self
                .plate("Close this pull request?")
                .child(about("It is not merged. You can open it again later."))
                .foot(self.answers("Close pull request", Tone::Main, cx)),
            Ask::DeleteComment(comment) => self
                .plate("Delete this comment?")
                .child(about(
                    "It is gone for everybody, and can't be brought back.",
                ))
                .child(
                    div()
                        .p(px(12.0))
                        .rounded(px(12.0))
                        .bg(rgb(0x15171a))
                        .line_clamp(6)
                        .child(SharedString::from(comment.body.clone())),
                )
                .foot(self.answers("Delete comment", Tone::Danger, cx)),
            Ask::DeleteDrafts => self
                .plate("Drop your unsent comments?")
                .child(about("They are only here, and can't be brought back."))
                .foot(self.answers("Drop them", Tone::Danger, cx)),
            Ask::DeleteBranch => {
                let branch = self.pull.as_ref().map(|pull| pull.summary.head.clone());
                self.plate(&format!("Delete {}?", branch.unwrap_or_default()))
                    .child(about(
                        "The branch on GitHub is deleted. Its commits are merged, so nothing is lost. A branch on your PC stays.",
                    ))
                    .foot(self.answers("Delete branch", Tone::Danger, cx))
            }
            Ask::Edit { .. } => self
                .plate("Edit title and text")
                .child(self.title.clone())
                .child(self.body.clone())
                .foot(self.answers("Save", Tone::Main, cx)),
            Ask::New { base, head, draft } => self.new_question(base, head, *draft, cx),
            Ask::Pick(pick) => self.pick_question(*pick, cx),
        };
        Some(
            div()
                .id("behind pulls")
                .absolute()
                .inset(px(-20.0))
                .rounded(px(22.0))
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000099))
                .occlude()
                .child(
                    content
                        .draw()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                )
                .into_any_element(),
        )
    }

    fn plate(&self, heading: &str) -> Plate {
        Plate {
            width: (self.room - 40.0).clamp(300.0, 620.0),
            content: div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(title(heading.to_owned())),
            foot: None,
        }
    }

    /// The row with the final answer, and why it can't be given yet.
    fn answers(&self, yes: &str, tone: Tone, cx: &mut Context<Self>) -> Div {
        let why_not = self.cannot_confirm(cx);
        div()
            .mt(px(6.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(14.0))
                    .text_color(soft())
                    .child(match (&self.busy, why_not) {
                        (Some(busy), _) => format!("{busy}…"),
                        (None, why) => why.unwrap_or("").to_owned(),
                    }),
            )
            .child(self.close_ask("Cancel", cx))
            .child(button(
                "yes",
                yes.to_owned(),
                tone,
                why_not
                    .is_none()
                    .then(|| -> Box<dyn Fn(&_, &mut _, &mut _)> {
                        Box::new(cx.listener(|this, _: &ClickEvent, _, cx| this.confirm(cx)))
                    }),
            ))
    }

    fn close_ask(&self, text: &'static str, cx: &mut Context<Self>) -> impl IntoElement {
        button(
            "no",
            text,
            Tone::Plain,
            Some(Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.show_ask(None, cx);
            }))),
        )
    }

    fn merge_question(&self, way: Way, later: bool, cx: &mut Context<Self>) -> Plate {
        let (Some(home), Some(pull)) = (&self.home, &self.pull) else {
            return self.plate("Merge");
        };
        let ways = home.ways.iter().map(|one| {
            let one = *one;
            let (id, text) = match one {
                Way::Merge => ("merge commit", "Merge commit"),
                Way::Squash => ("squash", "Squash"),
                Way::Rebase => ("rebase", "Rebase"),
            };
            tab(id, text.into(), one == way).on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| this.ask_merge(one, later, cx)),
            )
        });
        let what = match way {
            Way::Merge => "All commits are added, with a merge commit on top.",
            Way::Squash => "All commits become one.",
            Way::Rebase => "Each commit is added on top, without a merge commit.",
        };
        let deletes = if home.deletes_merged {
            " GitHub then deletes the branch, as this repo is set up."
        } else {
            ""
        };
        let yes = match (later, way) {
            (true, _) => "Merge when ready",
            (_, Way::Merge) => "Merge",
            (_, Way::Squash) => "Squash and merge",
            (_, Way::Rebase) => "Rebase and merge",
        };
        self.plate(&format!(
            "Merge #{} into {}?",
            pull.summary.number, pull.summary.base
        ))
        .child(about(&format!(
            "{} with {} from {} go into {} of {}, for everybody.{}{deletes}",
            some(pull.changed_files as usize, "changed file"),
            some(pull.commits.len(), "commit"),
            pull.summary.head,
            pull.summary.base,
            home.name,
            if later {
                " GitHub does it as soon as nothing is missing."
            } else {
                ""
            },
        )))
        .children(merge_warning(pull).map(|text| {
            div()
                .px(px(14.0))
                .py(px(8.0))
                .rounded(px(12.0))
                .bg(rgb(0x3d3420))
                .text_size(px(15.0))
                .child(text)
        }))
        .child(div().flex().gap(px(6.0)).children(ways))
        .child(about(what))
        .when(way != Way::Rebase, |plate| {
            plate.child(self.title.clone()).child(self.body.clone())
        })
        .foot(self.answers(yes, Tone::Main, cx))
    }

    fn review_question(&self, verdict: Verdict, cx: &mut Context<Self>) -> Plate {
        let drafts = self.my_drafts().map_or(0, |drafts| drafts.list.len());
        let mine = match (&self.home, &self.pull) {
            (Some(home), Some(pull)) => home.me == pull.summary.author,
            _ => false,
        };
        let verdicts = [
            (Verdict::Comment, "only comment", "Only comment"),
            (Verdict::Approve, "approve", "Approve"),
            (Verdict::ChangesWanted, "changes", "Request changes"),
        ];
        // GitHub doesn't let people approve their own work.
        let verdicts = verdicts
            .into_iter()
            .filter(|(kind, ..)| !mine || *kind == Verdict::Comment)
            .map(|(kind, id, text)| {
                tab(id, text.into(), kind == verdict).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.ask_review(kind, cx)),
                )
            });
        let yes = match verdict {
            Verdict::Approve => "Approve",
            Verdict::ChangesWanted => "Request changes",
            _ => "Send review",
        };
        self.plate("Your review")
            .child(div().flex().flex_wrap().gap(px(6.0)).children(verdicts))
            .child(self.body.clone())
            .child(about(&match (drafts, mine) {
                (0, true) => "This is your own pull request, so you can't approve it.".to_owned(),
                (0, false) => {
                    "To comment on a line, click it under Files changed. It can wait there for this review.".to_owned()
                }
                (count, _) => format!(
                    "{} on lines {} sent with it.",
                    some(count, "comment"),
                    if count == 1 { "is" } else { "are" }
                ),
            }))
            .when(drafts > 0, |plate| {
                plate.child(div().flex().child(button(
                    "drop all",
                    "Drop those comments…",
                    Tone::Plain,
                    Some(Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.show_ask(Some(Ask::DeleteDrafts), cx);
                    }))),
                )))
            })
            .foot(self.answers(yes, Tone::Main, cx))
    }

    fn new_question(&self, base: &str, head: &str, draft: bool, cx: &mut Context<Self>) -> Plate {
        let branches = self.branches.clone();
        let column =
            |heading: &'static str, picked: &str, is_base: bool, cx: &mut Context<Self>| {
                let rows = branches.iter().flat_map(|names| names.iter());
                let rows: Vec<AnyElement> = rows
                    .enumerate()
                    .map(|(index, name)| {
                        let wanted = name.clone();
                        choice(index, name.clone(), name == picked)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(Ask::New { base, head, .. }) = &mut this.ask {
                                    *(if is_base { base } else { head }) = wanted.clone();
                                }
                                cx.notify();
                            }))
                            .into_any_element()
                    })
                    .collect();
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .mb(px(4.0))
                            .text_size(px(14.0))
                            .text_color(soft())
                            .child(heading),
                    )
                    .child(
                        div()
                            .id(heading)
                            .h(px(116.0))
                            .p(px(4.0))
                            .rounded(px(12.0))
                            .bg(rgb(0x15171a))
                            .overflow_y_scroll()
                            .when(rows.is_empty(), |list| {
                                list.child(div().p(px(8.0)).text_color(soft()).child("Reading…"))
                            })
                            .children(rows),
                    )
            };
        self.plate("New pull request")
            .child(
                div()
                    .flex()
                    .gap(px(12.0))
                    .child(column("The branch with your changes", head, false, cx))
                    .child(column("Goes into", base, true, cx)),
            )
            .children(self.push_first(cx))
            .child(self.title.clone())
            .child(self.body.clone())
            .child(
                div().flex().child(
                    tab(
                        "as draft",
                        if draft {
                            "☑ As a draft".into()
                        } else {
                            "☐ As a draft".into()
                        },
                        draft,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(Ask::New { draft, .. }) = &mut this.ask {
                            *draft = !*draft;
                        }
                        cx.notify();
                    })),
                ),
            )
            .foot(self.answers("Create pull request", Tone::Main, cx))
    }

    /// Offers to push the current branch, if GitHub doesn't have all of it.
    fn push_first(&self, cx: &mut Context<Self>) -> Option<Div> {
        let unpushed = self.to_push()?;
        let branch = unpushed.branch.clone();
        let text = match unpushed.commits {
            None => format!("{branch} is not on GitHub yet."),
            Some(1) => format!("1 commit of {branch} is not on GitHub yet."),
            Some(count) => format!("{count} commits of {branch} are not on GitHub yet."),
        };
        Some(
            div()
                .pl(px(14.0))
                .pr(px(8.0))
                .py(px(8.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .rounded(px(14.0))
                .bg(rgb(0x3d3420))
                .text_size(px(15.0))
                .child(div().flex_1().min_w_0().child(text))
                .child(button(
                    "push first",
                    "Push it",
                    Tone::Plain,
                    Some(Box::new(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.emit(PullsEvent::WantsPush(branch.clone()));
                    }))),
                )),
        )
    }

    fn pick_question(&self, pick: Pick, cx: &mut Context<Self>) -> Plate {
        let Some(pull) = &self.pull else {
            return self.plate("Pick");
        };
        let labels: Vec<String> = pull.summary.labels.iter().map(|l| l.name.clone()).collect();
        let base = vec![pull.summary.base.clone()];
        let (heading, on) = match pick {
            Pick::Base => ("The branch it goes into", &base),
            Pick::Labels => ("Labels", &labels),
            Pick::Assignees => ("Assignees", &pull.assignees),
            Pick::Reviewers => ("Ask for a review", &pull.asked),
        };
        let names: Vec<String> = match (&self.choices, pick) {
            (_, Pick::Base) => {
                let all = self.branches.iter().flat_map(|names| names.iter());
                all.filter(|name| **name != pull.summary.head)
                    .cloned()
                    .collect()
            }
            (None, _) => Vec::new(),
            (Some(all), Pick::Labels) => all.labels.iter().map(|l| l.name.clone()).collect(),
            (Some(all), Pick::Assignees) => all.people.clone(),
            // Nobody reviews their own work.
            (Some(all), Pick::Reviewers) => {
                let people = all.people.iter();
                people
                    .filter(|name| **name != pull.summary.author)
                    .cloned()
                    .collect()
            }
        };
        // Teams that were asked are not among the people.
        let extra = on.iter().filter(|name| !names.contains(name)).cloned();
        let all: Vec<String> = extra.chain(names.iter().cloned()).collect();
        let is_reading = match pick {
            Pick::Base => self.branches.is_none(),
            _ => self.choices.is_none(),
        };
        let rows: Vec<AnyElement> = all
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                let is_on = on.contains(&name);
                let text = format!("{} {}", if is_on { "☑" } else { "☐" }, short_path(&name));
                let text = if matches!(pick, Pick::Labels | Pick::Base) {
                    format!("{} {name}", if is_on { "☑" } else { "☐" })
                } else {
                    text
                };
                choice(index, text, is_on)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if pick != Pick::Base || !is_on {
                            this.toggle(pick, name.clone(), !is_on, cx);
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        let words = match (is_reading, rows.is_empty()) {
            (true, _) => Some("Reading…"),
            (false, true) => Some("There is nothing to pick from."),
            _ => None,
        };
        self.plate(heading)
            .child(about("A click changes it on GitHub at once."))
            .child(
                div()
                    .id("choices")
                    .max_h(px(320.0))
                    .p(px(4.0))
                    .rounded(px(12.0))
                    .bg(rgb(0x15171a))
                    .overflow_y_scroll()
                    .children(words.map(|text| div().p(px(8.0)).text_color(soft()).child(text)))
                    .children(rows),
            )
            .foot(
                div()
                    .mt(px(6.0))
                    .flex()
                    .justify_end()
                    .child(self.close_ask("Done", cx)),
            )
    }
}

fn merge_warning(pull: &Pull) -> Option<&'static str> {
    (pull.merging == Merging::ReadyChecksFail)
        .then_some("Not all checks have passed. This repo lets you merge it anyway.")
}

fn about(text: &str) -> Div {
    div()
        .text_size(px(15.0))
        .text_color(soft())
        .child(SharedString::from(text.to_owned()))
}

fn choice(index: usize, text: String, on: bool) -> gpui::Stateful<Div> {
    div()
        .id(index)
        .h(px(34.0))
        .px(px(10.0))
        .flex()
        .items_center()
        .rounded(px(10.0))
        .text_size(px(15.0))
        .cursor_pointer()
        .when(on, |row| row.bg(rgba(0xffffff26)))
        .hover(|row| row.bg(rgba(0xffffff1c)))
        .child(div().min_w_0().truncate().child(SharedString::from(text)))
}
