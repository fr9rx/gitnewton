//! The solid panel on the right: a commit, or the changes that are not committed.

use std::sync::Arc;

use gitnewton_core::{
    read::{Change, Kind},
    tree::FileChange,
};
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, IntoElement, SharedString, div, prelude::*,
    px, rgb, rgba, uniform_list,
};

use crate::{
    MONO, added, ink,
    parts::{
        DIFF_LINE, Tone, button, close_button, counts, diff_line, quiet_button, shadow, some, title,
    },
    removed, soft, solid,
    workspace::{Dialog, DiffState, Shown, Workspace},
};

const ROW: f32 = 34.0;

/// A line in the list of changes.
#[derive(Clone)]
enum Row {
    Heading { staged: bool, count: usize },
    File { change: Change, staged: bool },
}

impl Workspace {
    fn plain_frame(&self, width: f64) -> Div {
        let panel = self.panel_width(width) as f32;
        let hidden = (1.0 - self.slid).powi(3);
        div()
            .absolute()
            .right(px(14.0 - hidden * (panel + 30.0)))
            .top(px(84.0))
            .bottom(px(14.0))
            .w(px(panel))
            .p(px(20.0))
            .flex()
            .flex_col()
            .rounded(px(22.0))
            .bg(solid())
            .shadow(shadow())
            .occlude()
    }

    /// With the buttons that every panel over the tree has.
    fn panel_frame(&self, width: f64, cx: &mut Context<Self>) -> Div {
        self.plain_frame(width)
            .child(
                quiet_button(
                    "wide",
                    if self.wide { "Narrow" } else { "Wide" },
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.wide = !this.wide;
                        cx.notify();
                    }),
                )
                .absolute()
                .right(px(58.0))
                .top(px(20.0)),
            )
            .child(close_button(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_panel();
                cx.notify();
            })))
    }

    // ---- pull requests

    pub(crate) fn pulls_panel(&self, width: f64, cx: &mut Context<Self>) -> impl IntoElement {
        let room = self.panel_width(width) as f32 - 40.0;
        if let Some(pulls) = &self.pulls {
            pulls.update(cx, |pulls, _| pulls.room = room);
        }
        let content = match self.pulls.clone() {
            Some(pulls) => div().size_full().child(pulls),
            None => self.no_pulls(cx),
        };
        self.plain_frame(width)
            .child(div().absolute().inset_0().p(px(20.0)).child(content))
    }

    /// Why there are no pull requests here, and what to do about it.
    fn no_pulls(&self, cx: &mut Context<Self>) -> Div {
        let why = match &self.open {
            Some(open) => format!(
                "{} is only on this PC. Pull requests are on GitHub, so they show up here once the repo has a GitHub remote.",
                open.repo.name()
            ),
            None => "Open a repo that is on GitHub to see its pull requests.".to_owned(),
        };
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.0))
            .child(title("Pull requests"))
            .child(div().max_w(px(620.0)).text_color(soft()).child(why))
            .child(div().mt(px(8.0)).child(button(
                "another repo",
                "Open another repo…",
                Tone::Main,
                Some(Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.show_dialog(Some(Dialog::Repos));
                    cx.notify();
                }))),
            )))
    }

    // ---- a commit

    pub(crate) fn commit_panel(
        &self,
        width: f64,
        height: f64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let frame = self.panel_frame(width, cx);
        let tree = &self.motion.tree;
        let found = self
            .commit
            .as_ref()
            .and_then(|id| tree.commits.iter().position(|commit| commit.id == *id));
        let Some(index) = found else {
            return frame.child(title("This commit is gone")).child(
                div()
                    .mt(px(6.0))
                    .text_color(soft())
                    .child("No branch or tag leads to it any more."),
            );
        };
        let commit = &tree.commits[index];
        let branch = &tree.branches[commit.branch].name;
        let by = if branch.is_empty() {
            commit.author.clone()
        } else {
            format!("{} on {branch}", commit.author)
        };
        // Everything after the first line.
        let more = self.messages.get(&commit.id).and_then(|message| {
            let (_, more) = message.split_once('\n')?;
            let more = more.trim();
            (!more.is_empty()).then(|| more.to_owned())
        });
        let at = (commit.id.clone(), commit.message.clone());
        let files: Arc<Vec<FileChange>> = match self.files.get(&commit.id) {
            Some(files) => files.clone(),
            None => Arc::new(commit.files.clone().unwrap_or_default()),
        };
        frame
            .child(title(commit.message.clone()).mr(px(130.0)).line_clamp(3))
            .child(
                div()
                    .mt(px(6.0))
                    .text_size(px(15.0))
                    .text_color(soft())
                    .child(by)
                    .child(format!("{}, {}", commit.date, commit.short_id())),
            )
            .children(more.map(|more| {
                div()
                    .id("message")
                    .mt(px(10.0))
                    .max_h(px(height as f32 * 0.18))
                    .flex_none()
                    .overflow_y_scroll()
                    .text_size(px(15.0))
                    .child(SharedString::from(more))
            }))
            .when(self.open.is_some(), |panel| {
                panel.child(div().mt(px(12.0)).flex().child(button(
                    "branch here",
                    "New branch here…",
                    Tone::Plain,
                    Some(Box::new(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.ask_name(Some(at.clone()), window, cx);
                        },
                    ))),
                )))
            })
            .child(self.commit_files_list(commit.id.clone(), files, height, cx))
            .child(self.diff_view())
    }

    fn commit_files_list(
        &self,
        id: String,
        files: Arc<Vec<FileChange>>,
        height: f64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let picked = match &self.shown {
            Shown::CommitFile { file, .. } => Some(file.path.clone()),
            _ => None,
        };
        let tall = (files.len() as f32 * ROW).min(height as f32 * 0.24);
        let view = cx.entity();
        uniform_list("files", files.len(), move |range, _, _| {
            range
                .map(|index| {
                    let file = files[index].clone();
                    let (view, id) = (view.clone(), id.clone());
                    let count = counts(file.added, file.removed);
                    row(picked.as_ref() == Some(&file.path))
                        .id(index)
                        .cursor_pointer()
                        .child(path(&file.path, file.old_path.as_deref()))
                        .child(count)
                        .on_click(move |_: &ClickEvent, _, cx| {
                            view.update(cx, |this, cx| {
                                this.show_commit_file(id.clone(), file.clone(), cx);
                            });
                        })
                })
                .collect()
        })
        .mt(px(12.0))
        .h(px(tall))
        .flex_none()
    }

    // ---- changes

    pub(crate) fn changes_panel(
        &self,
        width: f64,
        height: f64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let changes = self.changes();
        let merging = self
            .open
            .as_ref()
            .is_some_and(|open| open.snapshot.status.merging);
        let mut rows = Vec::new();
        for staged in [true, false] {
            let part = changes.iter().filter(|change| {
                if staged {
                    change.staged.is_some()
                } else {
                    change.unstaged.is_some()
                }
            });
            let part: Vec<Row> = part
                .map(|change| Row::File {
                    change: change.clone(),
                    staged,
                })
                .collect();
            if !part.is_empty() {
                rows.push(Row::Heading {
                    staged,
                    count: part.len(),
                });
                rows.extend(part);
            }
        }
        let frame = self
            .panel_frame(width, cx)
            .child(title("Changes").mr(px(130.0)));
        if rows.is_empty() && !merging {
            return frame.child(
                div().mt(px(6.0)).text_color(soft()).child(
                    "Everything is committed. Files you change in your editor show up here.",
                ),
            );
        }
        frame
            .when(merging, |panel| {
                panel.child(
                    div()
                        .mt(px(8.0))
                        .px(px(14.0))
                        .py(px(8.0))
                        .rounded(px(12.0))
                        .bg(rgb(0x3d3420))
                        .text_size(px(15.0))
                        .child("A merge is going on. Solve conflicts in your editor, stage the files, then commit."),
                )
            })
            .child(self.change_list(Arc::new(rows), height, cx))
            .child(self.diff_view())
            .child(self.commit_box(cx))
    }

    fn change_list(
        &self,
        rows: Arc<Vec<Row>>,
        height: f64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let picked = match &self.shown {
            Shown::Change { change, staged } => Some((change.path.clone(), *staged)),
            _ => None,
        };
        let tall = (rows.len() as f32 * ROW).min(height as f32 * 0.32);
        let view = cx.entity();
        let list = rows.clone();
        uniform_list("changes", rows.len(), move |range, _, _| {
            range
                .map(|index| {
                    let act = |f: fn(&mut Self, Vec<Change>, &mut Context<Self>),
                               changes: Vec<Change>| {
                        let view = view.clone();
                        move |_: &ClickEvent, _: &mut gpui::Window, cx: &mut gpui::App| {
                            cx.stop_propagation();
                            let changes = changes.clone();
                            view.update(cx, |this, cx| f(this, changes, cx));
                        }
                    };
                    match &rows[index] {
                        Row::Heading { staged, count } => {
                            let all: Vec<Change> = rows
                                .iter()
                                .filter_map(|row| match row {
                                    Row::File { change, staged: s } if s == staged => {
                                        Some(change.clone())
                                    }
                                    _ => None,
                                })
                                .collect();
                            row(false)
                                .id(index)
                                .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(
                                    if *staged {
                                        format!("In the next commit: {}", some(*count, "file"))
                                    } else {
                                        format!("Not staged: {}", some(*count, "file"))
                                    },
                                ))
                                .map(|row| {
                                    if *staged {
                                        row.child(quiet_button(
                                            "all",
                                            "Unstage all",
                                            act(Self::unstage, all),
                                        ))
                                    } else {
                                        row.child(quiet_button(
                                            "discard all",
                                            "Discard all…",
                                            act(Self::ask_discard, all.clone()),
                                        ))
                                        .child(
                                            quiet_button("all", "Stage all", act(Self::stage, all)),
                                        )
                                    }
                                })
                        }
                        Row::File { change, staged } => {
                            let one = vec![change.clone()];
                            let is_picked = picked
                                .as_ref()
                                .is_some_and(|(path, s)| *path == change.path && s == staged);
                            let kind = if *staged {
                                change.staged
                            } else {
                                change.unstaged
                            };
                            let old_path = change.old_path.as_deref().filter(|_| *staged);
                            let (view, shown, side) = (view.clone(), change.clone(), *staged);
                            row(is_picked)
                                .id(index)
                                .cursor_pointer()
                                .child(kind_mark(kind))
                                .child(path(&change.path, old_path))
                                .on_click(move |_: &ClickEvent, _, cx| {
                                    view.update(cx, |this, cx| {
                                        this.show_change(shown.clone(), side, cx);
                                    });
                                })
                                .map(|row| {
                                    if *staged {
                                        row.child(quiet_button(
                                            "unstage",
                                            "Unstage",
                                            act(Self::unstage, one),
                                        ))
                                    } else {
                                        row.when(kind != Some(Kind::Conflict), |row| {
                                            row.child(quiet_button(
                                                "discard",
                                                "Discard…",
                                                act(Self::ask_discard, one.clone()),
                                            ))
                                        })
                                        .child(
                                            quiet_button("stage", "Stage", act(Self::stage, one)),
                                        )
                                    }
                                })
                        }
                    }
                })
                .collect()
        })
        .mt(px(10.0))
        .h(px(if list.is_empty() { 0.0 } else { tall }))
        .flex_none()
    }

    fn commit_box(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let why_not = self.cannot_commit(cx);
        let branch = self
            .open
            .as_ref()
            .and_then(|open| open.snapshot.status.branch.clone());
        let label = match branch {
            Some(branch) => format!("Commit to {branch}"),
            None => "Commit".into(),
        };
        let label = if label.chars().count() > 34 {
            "Commit".into()
        } else {
            label
        };
        div()
            .mt(px(14.0))
            .flex_none()
            .children(self.message.clone())
            .child(
                div()
                    .mt(px(10.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(14.0))
                            .text_color(soft())
                            .child(why_not.unwrap_or("Ctrl+Enter commits, too")),
                    )
                    .child(button(
                        "commit",
                        label,
                        Tone::Main,
                        why_not
                            .is_none()
                            .then(|| -> Box<dyn Fn(&_, &mut _, &mut _)> {
                                Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.commit_staged(cx);
                                }))
                            }),
                    )),
            )
    }

    // ---- diff

    fn diff_view(&self) -> AnyElement {
        let frame = div()
            .mt(px(12.0))
            .flex_1()
            .min_h(px(90.0))
            .rounded(px(12.0))
            .bg(rgb(0x15171a))
            .overflow_hidden();
        let words = |text: SharedString| {
            div()
                .p(px(16.0))
                .text_size(px(15.0))
                .text_color(soft())
                .child(text)
        };
        match &self.diff {
            DiffState::Loading => frame.child(words("Reading…".into())),
            DiffState::Failed(text) => frame.child(words(text.clone().into())),
            DiffState::Ready(lines) if lines.is_empty() => frame.child(words(
                match self.shown {
                    Shown::Nothing => "Pick a file to see what changed in it",
                    _ => "No lines changed in this file",
                }
                .into(),
            )),
            DiffState::Ready(lines) => {
                let lines = lines.clone();
                frame.child(
                    uniform_list("diff", lines.len(), move |range, _, _| {
                        range.map(|index| diff_line(&lines[index])).collect()
                    })
                    .track_scroll(&self.diff_scroll)
                    .size_full()
                    .py(px(12.0))
                    .font_family(MONO)
                    .text_size(px(14.0))
                    .line_height(px(DIFF_LINE)),
                )
            }
        }
        .into_any_element()
    }
}

fn row(picked: bool) -> Div {
    div()
        .w_full()
        .h(px(ROW))
        .px(px(10.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .rounded(px(10.0))
        .text_size(px(15.0))
        .when(picked, |row| row.bg(rgba(0xffffff1c)))
}

/// A file's name, then its folder.
fn path(path: &str, old_path: Option<&str>) -> Div {
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
    let mut about = folder.to_owned();
    if let Some(old) = old_path {
        about = format!("{about}  was {old}");
    }
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .gap(px(8.0))
        .child(
            div()
                .flex_none()
                .max_w(px(300.0))
                .truncate()
                .child(SharedString::from(name.to_owned())),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(soft())
                .child(SharedString::from(about.trim().to_owned())),
        )
}

fn kind_mark(kind: Option<Kind>) -> Div {
    let (letter, color) = match kind {
        Some(Kind::Added | Kind::Untracked) => ("+", added()),
        Some(Kind::Deleted) => ("−", removed()),
        Some(Kind::Conflict) => ("!", rgb(0xffb84d)),
        Some(Kind::Renamed) => ("→", rgb(0x7ab7ff)),
        Some(Kind::Modified) | None => ("•", ink()),
    };
    div()
        .flex_none()
        .w(px(14.0))
        .text_color(color)
        .font_weight(FontWeight::BOLD)
        .child(letter)
}
