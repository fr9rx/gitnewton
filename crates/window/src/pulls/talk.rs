//! One pull request: its heading, conversation, commits and checks.

use gitnewton_core::pulls::{
    CheckState, Comment, Event, Merging, Pull, State, Thread, Verdict, Way, ago,
};
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, IntoElement, SharedString, div, list,
    prelude::*, px, rgb, rgba, uniform_list,
};

use super::{
    Ask, Pick, Pulls, Tab, TalkRow, Writing,
    list::{label, state_pill, tab},
    side_word,
};
use crate::{
    MONO, added,
    parts::{DIFF_LINE, Tone, button, counts, diff_line, quiet_button, some, title},
    prose::prose,
    removed, soft,
};

/// Text wider than this is hard to read.
const READABLE: f32 = 920.0;

impl Pulls {
    pub(super) fn pull_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let back = quiet_button(
            "back",
            "‹ All pull requests",
            cx.listener(|this, _: &ClickEvent, _, cx| this.back_to_list(cx)),
        );
        let frame = div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex().ml(px(-10.0)).mb(px(6.0)).child(back));
        let Some(pull) = &self.pull else {
            return match &self.pull_failed {
                Some(why) => frame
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
                            cx.listener(|this, _: &ClickEvent, _, cx| this.load_pull(cx)),
                        )),
                    ))),
                None => frame.child(div().text_color(soft()).child("Asking GitHub…")),
            };
        };
        frame
            .child(self.heading(pull, cx))
            .children((!pull.missing.is_empty()).then(|| {
                warning(format!(
                    "GitHub left something out, so comments or checks may be missing here: {}",
                    pull.missing
                ))
            }))
            .children(self.newer.is_some().then(|| {
                warning("There is a new version: new commits, or another branch it goes into. You still see the one you are working on.".into())
                    .child(button(
                        "newer",
                        "Show the new version",
                        Tone::Main,
                        Some(Box::new(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.show_newer(cx)),
                        )),
                    ))
            }))
            .child(self.tabs(pull, cx))
            .child(match self.tab {
                Tab::Talk => self.talk(cx).into_any_element(),
                Tab::Commits => self.commits(pull, cx).into_any_element(),
                Tab::Checks => self.checks(pull).into_any_element(),
                Tab::Files => self.files_view(cx).into_any_element(),
            })
    }

    fn heading(&self, pull: &Pull, cx: &mut Context<Self>) -> impl IntoElement {
        let summary = &pull.summary;
        let url = pull.url.clone();
        let can_write = self.home.as_ref().is_some_and(|home| home.can_write);
        let pick = |id: &'static str, text: String, pick: Pick, cx: &mut Context<Self>| {
            if can_write {
                quiet_button(
                    id,
                    text,
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.ask_pick(pick, cx)),
                )
                .into_any_element()
            } else {
                div()
                    .h(px(28.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .text_size(px(14.0))
                    .text_color(soft())
                    .child(text)
                    .into_any_element()
            }
        };
        let people = |none: &str, some: &str, list: &[String]| match list {
            [] => none.to_owned(),
            list => format!("{some}: {}", list.join(", ")),
        };
        div()
            .flex_none()
            .child(
                title(format!("{} #{}", summary.title, summary.number))
                    .mr(px(130.0))
                    .line_clamp(3),
            )
            .child(
                div()
                    .mt(px(8.0))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(15.0))
                    .child(state_pill(summary))
                    .child(div().text_color(soft()).child(match summary.state {
                        State::Merged if !pull.merged_by.is_empty() => format!(
                            "{} merged it, {} → {}",
                            pull.merged_by, summary.head, summary.base
                        ),
                        _ => format!(
                            "{} wants to merge {} from {} into {}",
                            summary.author,
                            some(pull.commits.len(), "commit"),
                            summary.head,
                            summary.base
                        ),
                    }))
                    .children(summary.labels.iter().map(label)),
            )
            .child(
                div()
                    .mt(px(4.0))
                    .ml(px(-10.0))
                    .flex()
                    .flex_wrap()
                    .when(pull.can_edit, |row| {
                        row.child(quiet_button(
                            "edit",
                            "Edit…",
                            cx.listener(|this, _: &ClickEvent, _, cx| this.ask_edit(cx)),
                        ))
                    })
                    .child(pick(
                        "reviewers",
                        people("Reviewers…", "Asked for review", &pull.asked),
                        Pick::Reviewers,
                        cx,
                    ))
                    .child(pick(
                        "assignees",
                        people("Assignees…", "Assigned", &pull.assignees),
                        Pick::Assignees,
                        cx,
                    ))
                    .when(can_write && summary.state == State::Open, |row| {
                        row.child(pick("base", "Goes into…".into(), Pick::Base, cx))
                    })
                    .when(can_write, |row| {
                        row.child(pick("labels", "Labels…".into(), Pick::Labels, cx))
                    })
                    .child(quiet_button(
                        "browser",
                        "Open in browser",
                        move |_, _, cx| {
                            cx.open_url(&url);
                        },
                    )),
            )
    }

    fn tabs(&self, pull: &Pull, cx: &mut Context<Self>) -> impl IntoElement {
        let failed = pull.checks.iter().filter(|c| c.state == CheckState::Failed);
        let checks = match failed.count() {
            0 => format!("Checks {}", pull.checks.len()),
            failed => format!("Checks, {failed} failed"),
        };
        let tabs = [
            (Tab::Talk, "talk", "Conversation".to_owned()),
            (
                Tab::Commits,
                "commits",
                format!("Commits {}", pull.commits.len()),
            ),
            (Tab::Checks, "checks", checks),
            (
                Tab::Files,
                "changed",
                format!("Files changed {}", pull.changed_files),
            ),
        ];
        let tabs = tabs.map(|(kind, id, text)| {
            tab(id, text.into(), self.tab == kind)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.show_tab(kind, cx)))
        });
        let waiting = self.my_drafts().map_or(0, |drafts| drafts.list.len());
        let review = match waiting {
            0 => "Review…".to_owned(),
            count => format!("Finish review, {}…", some(count, "comment")),
        };
        div()
            .flex_none()
            .mt(px(12.0))
            .pb(px(12.0))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .children(tabs)
            .child(counts(pull.added, pull.removed).ml(px(6.0)))
            .child(div().flex_1())
            .child(button(
                "review",
                review,
                if waiting > 0 { Tone::Main } else { Tone::Plain },
                Some(Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.ask_review(Verdict::Comment, cx);
                }))),
            ))
    }

    // ---- conversation

    fn talk(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        list(self.talk_list.clone(), move |index, _, cx| {
            view.update(cx, |this, cx| {
                div()
                    .id(index)
                    .w_full()
                    .max_w(px(READABLE))
                    .pb(px(12.0))
                    .child(this.talk_row(index, cx))
                    .into_any_element()
            })
        })
        .flex_1()
        .min_h_0()
        .w_full()
    }

    fn talk_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let (Some(pull), Some(row)) = (&self.pull, self.talk_rows.get(index)) else {
            return div().into_any_element();
        };
        match row {
            TalkRow::Body => {
                let summary = &pull.summary;
                let text = if pull.body.trim().is_empty() {
                    div()
                        .text_color(soft())
                        .child("No description.")
                        .into_any_element()
                } else {
                    prose("text", &pull.body).into_any_element()
                };
                card()
                    .child(byline(&summary.author, "opened this", &summary.created))
                    .child(text)
                    .into_any_element()
            }
            TalkRow::Event(index) => match &pull.events[*index] {
                Event::Comment(comment) => card()
                    .child(self.comment_view(comment, cx))
                    .into_any_element(),
                Event::Review {
                    author,
                    time,
                    verdict,
                    body,
                    ..
                } => {
                    let (what, color) = match verdict {
                        Verdict::Approve => ("approved this", added()),
                        Verdict::ChangesWanted => ("asked for changes", removed()),
                        Verdict::Comment => ("reviewed this", soft()),
                        Verdict::Dismissed => ("reviewed this, which was dismissed", soft()),
                    };
                    card()
                        .border_l_4()
                        .border_color(color)
                        .child(byline(author, what, time))
                        .when(!body.trim().is_empty(), |card| {
                            card.child(prose("text", body))
                        })
                        .into_any_element()
                }
                Event::Other { author, time, what } => div()
                    .px(px(16.0))
                    .flex()
                    .child(byline(author, what, time))
                    .into_any_element(),
            },
            TalkRow::Thread(index) => match pull.threads.get(*index) {
                Some(thread) => div()
                    .pl(px(24.0))
                    .child(self.thread_view(*index, thread, true, cx))
                    .into_any_element(),
                None => div().into_any_element(),
            },
            TalkRow::End => self.end(pull, cx).into_any_element(),
        }
    }

    /// A comment, or the editor when it is being changed.
    fn comment_view(&self, comment: &Comment, cx: &mut Context<Self>) -> AnyElement {
        if matches!(&self.writing, Some(Writing::Edit(edited)) if edited.id == comment.id) {
            return self.editor_view("Save", false, cx).into_any_element();
        }
        let (edited, deleted) = (comment.clone(), comment.clone());
        let what = if comment.edited {
            "commented, edited"
        } else {
            "commented"
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(byline(&comment.author, what, &comment.time).flex_1())
                    .when(comment.can_edit, |row| {
                        row.child(quiet_button(
                            "edit comment",
                            "Edit",
                            cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.write(Writing::Edit(edited.clone()), window, cx);
                            }),
                        ))
                    })
                    .when(comment.can_delete, |row| {
                        row.child(quiet_button(
                            "delete comment",
                            "Delete…",
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.show_ask(Some(Ask::DeleteComment(deleted.clone())), cx);
                            }),
                        ))
                    }),
            )
            .child(prose("text", &comment.body))
            .into_any_element()
    }

    /// Comments on a line. `in_talk` shows the code around it, too.
    pub(super) fn thread_view(
        &self,
        index: usize,
        thread: &Thread,
        in_talk: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let place = match &thread.spot {
            Some(spot) => format!("{}, {} {}", thread.path, side_word(spot.side), spot.line),
            None if thread.outdated => format!("{}, an older version", thread.path),
            None => thread.path.clone(),
        };
        let (resolved, reply_to) = (thread.clone(), thread.id.clone());
        let replies = matches!(&self.writing, Some(Writing::Reply(id)) if *id == thread.id);
        // A resolved one is short until somebody wants to read it.
        let edits = matches!(&self.writing, Some(Writing::Edit(edited))
            if thread.comments.iter().any(|comment| comment.id == edited.id));
        let short = thread.resolved && in_talk && thread.comments.len() > 1 && !edits;
        let shown = if short { 1 } else { thread.comments.len() };
        let hidden = thread.comments.len() - shown;
        card()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(14.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(soft())
                            .child(SharedString::from(place)),
                    )
                    .when(thread.resolved, |row| {
                        row.child(div().text_color(added()).child("Resolved"))
                    })
                    .when(in_talk && thread.spot.is_some(), |row| {
                        row.child(quiet_button(
                            "see",
                            "Show in the changes",
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.go_to_thread(index, cx);
                            }),
                        ))
                    }),
            )
            .when(in_talk && !thread.lines.is_empty(), |card| {
                card.child(
                    div()
                        .py(px(6.0))
                        .rounded(px(10.0))
                        .bg(rgb(0x15171a))
                        .overflow_hidden()
                        .font_family(MONO)
                        .text_size(px(14.0))
                        .line_height(px(DIFF_LINE))
                        .children(thread.lines.iter().map(diff_line)),
                )
            })
            .children(
                thread
                    .comments
                    .iter()
                    .take(shown)
                    .enumerate()
                    .map(|(index, comment)| div().id(index).child(self.comment_view(comment, cx))),
            )
            .when(hidden > 0, |card| {
                card.child(
                    div()
                        .text_size(px(14.0))
                        .text_color(soft())
                        .child(format!("And {} more", some(hidden, "comment"))),
                )
            })
            .map(|card| {
                if replies {
                    return card.child(self.editor_view("Reply", false, cx));
                }
                card.child(
                    div()
                        .ml(px(-10.0))
                        .flex()
                        .when(thread.can_reply, |row| {
                            row.child(quiet_button(
                                "reply",
                                "Reply",
                                cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.write(Writing::Reply(reply_to.clone()), window, cx);
                                }),
                            ))
                        })
                        .when(thread.can_resolve, |row| {
                            row.child(quiet_button(
                                "resolve",
                                if resolved.resolved {
                                    "Not resolved"
                                } else {
                                    "Resolve"
                                },
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.resolve(&resolved, cx);
                                }),
                            ))
                        }),
                )
            })
    }

    /// The small editor with its buttons. `can_wait` offers to keep it for a review.
    pub(super) fn editor_view(
        &self,
        send: &'static str,
        can_wait: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let empty = self.editor.read(cx).text().trim().is_empty();
        let free = !empty && self.busy.is_none();
        let begun = self.my_drafts().is_some();
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(self.editor.clone())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(8.0))
                    .child(button(
                        "stop",
                        "Cancel",
                        Tone::Plain,
                        Some(Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.stop_writing(cx)
                        }))),
                    ))
                    .when(can_wait, |row| {
                        row.child(button(
                            "wait",
                            if begun {
                                "Add to review"
                            } else {
                                "Start a review"
                            },
                            Tone::Plain,
                            (!empty).then(|| -> Box<dyn Fn(&_, &mut _, &mut _)> {
                                Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.send_writing(true, cx);
                                }))
                            }),
                        ))
                    })
                    .child(button(
                        "send",
                        send,
                        Tone::Main,
                        free.then(|| -> Box<dyn Fn(&_, &mut _, &mut _)> {
                            Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.send_writing(false, cx);
                            }))
                        }),
                    )),
            )
    }

    /// Below the conversation: merging, and a new comment.
    fn end(&self, pull: &Pull, cx: &mut Context<Self>) -> impl IntoElement {
        let can_write = self.home.as_ref().is_some_and(|home| home.can_write);
        let may_close = can_write || pull.can_edit;
        let empty = self.comment.read(cx).text().trim().is_empty();
        let free = !empty && self.busy.is_none();
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.merge_card(pull, can_write, cx))
            .child(
                card().child(self.comment.clone()).child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_end()
                        .gap(px(8.0))
                        .when(may_close && pull.summary.state == State::Open, |row| {
                            row.child(button(
                                "close pull",
                                "Close pull request…",
                                Tone::Plain,
                                Some(Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.show_ask(Some(Ask::Close), cx);
                                }))),
                            ))
                        })
                        .when(may_close && pull.summary.state == State::Closed, |row| {
                            row.child(button(
                                "reopen",
                                "Reopen pull request",
                                Tone::Plain,
                                Some(Box::new(
                                    cx.listener(|this, _: &ClickEvent, _, cx| this.reopen(cx)),
                                )),
                            ))
                        })
                        .child(button(
                            "comment",
                            "Comment",
                            Tone::Main,
                            free.then(|| -> Box<dyn Fn(&_, &mut _, &mut _)> {
                                Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.send_comment(cx);
                                }))
                            }),
                        )),
                ),
            )
            // Room for the messages at the bottom.
            .child(div().h(px(44.0)))
    }

    fn merge_card(&self, pull: &Pull, can_write: bool, cx: &mut Context<Self>) -> AnyElement {
        let act = |id: &'static str,
                   text: &str,
                   tone: Tone,
                   what: fn(&mut Self, &mut Context<Self>),
                   cx: &mut Context<Self>| {
            button(
                id,
                text.to_owned(),
                tone,
                Some(Box::new(
                    cx.listener(move |this, _: &ClickEvent, _, cx| what(this, cx)),
                )),
            )
        };
        let mut buttons = Vec::new();
        let summary = &pull.summary;
        let base = &summary.base;
        let (color, heading, about) = match summary.state {
            State::Merged => {
                let gone = if pull.head_exists {
                    if can_write && self.home.as_ref().is_some_and(|h| h.name == pull.head_repo) {
                        buttons.push(act(
                            "delete branch",
                            "Delete branch…",
                            Tone::Plain,
                            |this, cx| this.show_ask(Some(Ask::DeleteBranch), cx),
                            cx,
                        ));
                    }
                    format!("The branch {} is not needed any more.", summary.head)
                } else {
                    format!("The branch {} is deleted.", summary.head)
                };
                (rgb(0x9a72e0), format!("Merged into {base}"), gone)
            }
            State::Closed => (
                removed(),
                "Closed without merging".to_owned(),
                format!("Nothing of it is in {base}."),
            ),
            State::Open => {
                let gave_up = pull.merging == Merging::Unknown && self.asks >= super::MOST_ASKS;
                if gave_up {
                    buttons.push(act(
                        "check again",
                        "Check again",
                        Tone::Plain,
                        |this, cx| this.refresh(false, cx),
                        cx,
                    ));
                }
                let (color, heading, about) = match pull.merging {
                    Merging::Unknown if gave_up => (
                        soft(),
                        "GitHub has not said whether it can be merged",
                        "That takes it longer than usual.",
                    ),
                    Merging::Unknown => (
                        soft(),
                        "Checking whether it can be merged…",
                        "GitHub is working it out.",
                    ),
                    Merging::Ready => (
                        added(),
                        "Ready to merge",
                        "There are no conflicts, and nothing is missing.",
                    ),
                    Merging::ReadyChecksFail => (
                        rgb(0xffb84d),
                        "It can be merged, but not all checks have passed",
                        "Look at the checks first.",
                    ),
                    Merging::Conflicts => (
                        removed(),
                        "There are conflicts",
                        "Merge the base branch into this one on your PC, solve them in your editor, and push.",
                    ),
                    Merging::Behind => (
                        rgb(0xffb84d),
                        "The branch is behind",
                        "This repo wants it up to date with the base branch first.",
                    ),
                    Merging::Blocked => (
                        rgb(0xffb84d),
                        "It can't be merged yet",
                        "A review or a check that this repo requires is missing.",
                    ),
                    Merging::Draft => (
                        soft(),
                        "This is a draft",
                        "Mark it as ready before merging it.",
                    ),
                };
                if can_write || pull.can_edit {
                    if summary.draft {
                        buttons.push(act(
                            "ready",
                            "Ready for review",
                            Tone::Main,
                            |this, cx| this.set_draft(false, cx),
                            cx,
                        ));
                    } else {
                        buttons.push(act(
                            "draft",
                            "Make it a draft",
                            Tone::Plain,
                            |this, cx| this.set_draft(true, cx),
                            cx,
                        ));
                    }
                }
                if can_write && pull.merging == Merging::Behind {
                    buttons.push(act(
                        "update",
                        "Update the branch",
                        Tone::Plain,
                        Self::update_head,
                        cx,
                    ));
                }
                let auto = self.home.as_ref().is_some_and(|home| home.auto_merge);
                let waits = matches!(pull.merging, Merging::Blocked | Merging::Behind);
                if can_write && pull.auto_merge.is_some() {
                    buttons.push(act(
                        "stop auto",
                        "Turn auto-merge off",
                        Tone::Plain,
                        Self::stop_auto_merge,
                        cx,
                    ));
                } else if can_write && auto && waits {
                    buttons.push(act(
                        "auto",
                        "Merge when ready…",
                        Tone::Main,
                        |this, cx| {
                            if let Some(way) = this.usual_way() {
                                this.ask_merge(way, true, cx);
                            }
                        },
                        cx,
                    ));
                }
                let ready = matches!(pull.merging, Merging::Ready | Merging::ReadyChecksFail);
                if can_write && !summary.draft && !waits {
                    let text = match self.usual_way() {
                        Some(Way::Squash) => "Squash and merge…",
                        Some(Way::Rebase) => "Rebase and merge…",
                        _ => "Merge…",
                    };
                    let on_click = cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(way) = this.usual_way() {
                            this.ask_merge(way, false, cx);
                        }
                    });
                    buttons.push(button(
                        "merge",
                        text,
                        Tone::Main,
                        ready.then(|| -> Box<dyn Fn(&_, &mut _, &mut _)> { Box::new(on_click) }),
                    ));
                }
                let about = match pull.auto_merge {
                    Some(_) => format!("{about} It is merged by itself once it is ready."),
                    None => about.to_owned(),
                };
                (color, heading.to_owned(), about)
            }
        };
        card()
            .border_l_4()
            .border_color(color)
            .child(div().font_weight(FontWeight::BOLD).child(heading))
            .child(div().text_size(px(15.0)).text_color(soft()).child(about))
            .when(!buttons.is_empty(), |card| {
                card.child(
                    div()
                        .mt(px(4.0))
                        .flex()
                        .flex_wrap()
                        .gap(px(8.0))
                        .children(buttons),
                )
            })
            .into_any_element()
    }

    // ---- commits and checks

    fn commits(&self, pull: &std::sync::Arc<Pull>, cx: &mut Context<Self>) -> impl IntoElement {
        let (view, pull) = (cx.entity(), pull.clone());
        uniform_list("commit list", pull.commits.len(), move |range, _, _| {
            range
                .map(|index| {
                    let commit = &pull.commits[index];
                    let (view, id) = (view.clone(), commit.id.clone());
                    let first = commit.message.lines().next().unwrap_or("");
                    let short = commit.id.get(..8).unwrap_or(&commit.id);
                    line()
                        .id(index)
                        .cursor_pointer()
                        .hover(|row| row.bg(rgba(0xffffff14)))
                        .on_click(move |_: &ClickEvent, _, cx| {
                            view.update(cx, |this, cx| this.show_commit(Some(id.clone()), cx));
                        })
                        .child(two_lines(
                            first.to_owned(),
                            format!("{}, {}", commit.author, ago(&commit.time)),
                        ))
                        .child(
                            div()
                                .flex_none()
                                .font_family(MONO)
                                .text_size(px(14.0))
                                .text_color(soft())
                                .child(short.to_owned()),
                        )
                })
                .collect()
        })
        .flex_1()
        .min_h_0()
    }

    fn checks(&self, pull: &Pull) -> impl IntoElement {
        if pull.checks.is_empty() {
            return div()
                .text_color(soft())
                .child("No checks have run for the newest commit.")
                .into_any_element();
        }
        let checks = pull.checks.clone();
        uniform_list("check list", checks.len(), move |range, _, _| {
            range
                .map(|index| {
                    let check = &checks[index];
                    let (word, color) = match check.state {
                        CheckState::Running => ("Running", rgb(0xffb84d)),
                        CheckState::Passed => ("Passed", added()),
                        CheckState::Failed => ("Failed", removed()),
                        CheckState::Skipped => ("Skipped", soft()),
                    };
                    let url = check.url.clone();
                    line()
                        .id(index)
                        .child(
                            div()
                                .flex_none()
                                .w(px(74.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(color)
                                .child(word),
                        )
                        .child(two_lines(check.name.clone(), check.about.clone()))
                        .when(!url.is_empty(), |row| {
                            row.child(quiet_button(
                                "details",
                                "Open in browser",
                                move |_, _, cx| {
                                    cx.open_url(&url);
                                },
                            ))
                        })
                })
                .collect()
        })
        .flex_1()
        .min_h_0()
        .into_any_element()
    }
}

fn warning(text: String) -> Div {
    div()
        .flex_none()
        .mt(px(10.0))
        .px(px(14.0))
        .py(px(8.0))
        .flex()
        .items_center()
        .gap(px(12.0))
        .rounded(px(12.0))
        .bg(rgb(0x3d3420))
        .text_size(px(15.0))
        .child(div().flex_1().min_w_0().child(SharedString::from(text)))
}

pub(super) fn card() -> Div {
    div()
        .w_full()
        .min_w_0()
        .px(px(16.0))
        .py(px(12.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .rounded(px(14.0))
        .bg(rgb(0x2a2e36))
}

fn line() -> Div {
    div()
        .w_full()
        .h(px(58.0))
        .px(px(12.0))
        .flex()
        .items_center()
        .gap(px(12.0))
        .rounded(px(12.0))
}

fn two_lines(first: String, second: String) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(SharedString::from(first)),
        )
        .when(!second.is_empty(), |lines| {
            lines.child(
                div()
                    .truncate()
                    .text_size(px(14.0))
                    .text_color(soft())
                    .child(SharedString::from(second)),
            )
        })
}

/// `maria approved this, 3 hours ago`
fn byline(author: &str, what: &str, time: &str) -> Div {
    div()
        .min_w_0()
        .flex()
        .flex_wrap()
        .gap(px(5.0))
        .text_size(px(15.0))
        .child(
            div()
                .font_weight(FontWeight::BOLD)
                .child(SharedString::from(author.to_owned())),
        )
        .child(
            div()
                .min_w_0()
                .text_color(soft())
                .child(format!("{what}, {}", ago(time))),
        )
}
