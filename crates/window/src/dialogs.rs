//! Questions and menus in the middle of the window. The three actions that can lose work
//! show here exactly what would be lost.

use std::sync::Arc;

use gitnewton_core::{
    act::{DeleteBranch, Destination, Discard, DropStaged, ForcePush, LostFile, Step},
    diff::Line,
    layout::{Listed, track},
    read::{Local, LogEntry},
};
use gitnewton_glass::PanelStyle;
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, IntoElement, MouseButton, SharedString, div,
    prelude::*, px, rgb, rgba, uniform_list,
};

use crate::{
    MONO,
    parts::{DIFF_LINE, Tone, button, counts, diff_line, glass, shadow, some, title},
    soft, solid,
    workspace::{Dialog, Workspace},
};

/// Longer lists scroll.
const LIST: f32 = 200.0;

impl Workspace {
    pub(crate) fn dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.dialog.as_ref()?;
        let content = match dialog {
            Dialog::Repos => menu(460.0)
                .child(title("Your repos").mb(px(8.0)))
                .child(self.repo_list(cx)),
            Dialog::Branch(branch) => self.branch_menu(branch, cx),
            Dialog::NewBranch { at } => self.new_branch(at.as_ref(), cx),
            Dialog::Discard(plan, lines) => self.discard(plan, lines, cx),
            Dialog::DropStaged(plan, lines) => self.drop_staged(plan, lines, cx),
            Dialog::PushWhere {
                branch,
                own_name,
                followed,
            } => self.push_where(branch, own_name, followed, cx),
            Dialog::Delete(plan) => self.delete(plan, cx),
            Dialog::ForcePush(plan) => self.force(plan, cx),
            Dialog::Quit => self.quit(cx),
        };
        Some(
            div()
                .id("behind")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgba(0x00000073))
                .occlude()
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.close_dialog(window, cx);
                }))
                .child(
                    content
                        .occlude()
                        // A press inside must not close the dialog.
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                )
                .into_any_element(),
        )
    }

    fn cancel_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        button(
            "no",
            "Cancel",
            Tone::Plain,
            Some(Box::new(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_dialog(window, cx);
            }))),
        )
    }

    /// The row with the final answer.
    fn answers(&self, yes: &str, tone: Tone, cx: &mut Context<Self>) -> Div {
        div()
            .mt(px(18.0))
            .flex()
            .justify_end()
            .gap(px(10.0))
            .child(self.cancel_button(cx))
            .child(button(
                "yes",
                yes.to_owned(),
                tone,
                Some(Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.confirm(cx);
                }))),
            ))
    }

    // ---- branches

    fn branch_menu(&self, branch: &Listed, cx: &mut Context<Self>) -> Div {
        let about = match (&branch.upstream, branch.remote) {
            (_, true) => "Only on the remote".to_owned(),
            (Some(upstream), _) => track(upstream),
            (None, _) => "Only on this PC".into(),
        };
        let has_remote = self
            .open
            .as_ref()
            .is_some_and(|open| !open.snapshot.remotes.is_empty());
        let local = self.open.as_ref().and_then(|open| {
            let locals = &open.snapshot.refs.locals;
            let found = locals.iter().find(|local| local.name == branch.name);
            found.filter(|_| !branch.remote).cloned()
        });
        let start = branch.commit.map(|commit| {
            let commit = &self.motion.tree.commits[commit];
            (commit.id.clone(), commit.message.clone())
        });
        let diverged = branch
            .upstream
            .as_ref()
            .is_some_and(|up| !up.gone && up.behind > 0);

        let mut list = menu(360.0)
            .child(title(branch.name.clone()).truncate())
            .child(div().mb(px(8.0)).text_color(soft()).child(about));
        if !branch.current {
            let target = branch.clone();
            list = list.child(item(
                "switch",
                "Switch to it",
                cx.listener(move |this, _: &ClickEvent, _, cx| this.switch(&target, cx)),
            ));
        }
        if let Some(local) = local.clone().filter(|_| has_remote) {
            list = list.child(item(
                "push",
                "Push",
                cx.listener(move |this, _: &ClickEvent, _, cx| this.push(local.clone(), cx)),
            ));
        }
        if let Some(start) = start {
            list = list.child(item(
                "new",
                "New branch from here…",
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.ask_name(Some(start.clone()), window, cx);
                }),
            ));
        }
        if let Some(local) = local.clone().filter(|_| diverged) {
            list = list.child(
                item(
                    "force",
                    "Force push…",
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.ask_force_push(local.clone(), cx);
                    }),
                )
                .text_color(rgb(0xff8b7d)),
            );
        }
        if local.is_some() && !branch.current {
            let name = branch.name.clone();
            list = list.child(
                item(
                    "delete",
                    "Delete…",
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.ask_delete(name.clone(), cx);
                    }),
                )
                .text_color(rgb(0xff8b7d)),
            );
        }
        list
    }

    fn new_branch(&self, at: Option<&(String, String)>, cx: &mut Context<Self>) -> Div {
        let from = match at {
            Some((_, message)) => format!("It starts at \"{message}\", and you switch to it."),
            None => "It starts where you are now, and you switch to it.".into(),
        };
        plate(480.0)
            .child(title("New branch"))
            .child(
                div()
                    .mt(px(6.0))
                    .mb(px(14.0))
                    .text_color(soft())
                    .line_clamp(3)
                    .child(from),
            )
            .children(self.name.clone())
            .child(
                div()
                    .mt(px(18.0))
                    .flex()
                    .justify_end()
                    .gap(px(10.0))
                    .child(self.cancel_button(cx))
                    .child(button(
                        "create",
                        "Create branch",
                        Tone::Main,
                        Some(Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.create_branch(cx);
                        }))),
                    )),
            )
    }

    // ---- what can lose work

    fn quit(&self, cx: &mut Context<Self>) -> Div {
        plate(520.0)
            .child(title("Close without sending?"))
            .child(div().mt(px(6.0)).child(
                "You have written something on pull requests that is not sent. It is lost when the app closes.",
            ))
            .child(
                div()
                    .mt(px(18.0))
                    .flex()
                    .justify_end()
                    .gap(px(10.0))
                    .child(self.cancel_button(cx))
                    .child(button(
                        "quit",
                        "Close anyway",
                        Tone::Danger,
                        Some(Box::new(|_, window, _| window.remove_window())),
                    )),
            )
    }

    fn discard(&self, plan: &Discard, lines: &Arc<Vec<Line>>, cx: &mut Context<Self>) -> Div {
        let deleted = plan.files.iter().filter(|file| file.deletes).count();
        let about = match deleted {
            0 => "These changes are not in any commit. They can't be brought back.".to_owned(),
            1 => "These changes are not in any commit. They can't be brought back. One file is not in Git at all and is deleted.".into(),
            count => format!("These changes are not in any commit. They can't be brought back. {count} files are not in Git at all and are deleted."),
        };
        let heading = match &plan.files[..] {
            [file] => format!("Discard the changes in {}?", name_of(&file.change.path)),
            files => format!("Discard the changes in {}?", some(files.len(), "file")),
        };
        plate(680.0)
            .child(title(heading))
            .child(div().mt(px(6.0)).child(about))
            .children(lost_files(&plan.files, lines))
            .child(self.answers("Discard", Tone::Danger, cx))
    }

    fn drop_staged(
        &self,
        plan: &DropStaged,
        lines: &Arc<Vec<Line>>,
        cx: &mut Context<Self>,
    ) -> Div {
        let files = match &plan.files[..] {
            [file] => name_of(&file.change.path).to_owned(),
            files => some(files.len(), "file"),
        };
        let (heading, yes) = match plan.step {
            Step::Stage => (format!("Stage that {files} is gone?"), "Stage"),
            Step::Unstage => (format!("Unstage {files}?"), "Unstage"),
        };
        plate(680.0)
            .child(title(heading))
            .child(div().mt(px(6.0)).child(
                "The staged version differs from the one in the folder, and exists nowhere else. It can't be brought back. This is what was staged:",
            ))
            .children(lost_files(&plan.files, lines))
            .child(self.answers(yes, Tone::Danger, cx))
    }

    fn push_where(
        &self,
        branch: &Local,
        own_name: &Destination,
        followed: &Destination,
        cx: &mut Context<Self>,
    ) -> Div {
        let push = |id, text: String, tone, to: &Destination, cx: &mut Context<Self>| {
            let (branch, to) = (branch.clone(), to.clone());
            button(
                id,
                text,
                tone,
                Some(Box::new(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.push_to(branch.clone(), to.clone(), cx);
                }))),
            )
        };
        let there = &followed.branch;
        plate(560.0)
            .child(title(format!("Push {} where?", branch.name)))
            .child(div().mt(px(6.0)).child(format!(
                "It follows {there} on {}. Pushing it there changes {there} for everybody. Pushing it under its own name leaves {there} alone.",
                followed.remote
            )))
            .child(
                div()
                    .mt(px(18.0))
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(10.0))
                    .child(self.cancel_button(cx))
                    .child(push(
                        "followed",
                        format!("Push to {there}"),
                        Tone::Danger,
                        followed,
                        cx,
                    ))
                    .child(push(
                        "own name",
                        "Push under its own name".into(),
                        Tone::Main,
                        own_name,
                        cx,
                    )),
            )
    }

    fn delete(&self, plan: &DeleteBranch, cx: &mut Context<Self>) -> Div {
        let main = plan.main.as_deref().unwrap_or("the main branch");
        let about = if !plan.lost.is_empty() {
            format!(
                "It is not merged into {main}. {} would be lost, because no other branch has {}:",
                some(plan.lost_count, "commit"),
                if plan.lost_count == 1 { "it" } else { "them" }
            )
        } else if plan.merged {
            format!("All its commits are in {main}, so nothing is lost.")
        } else {
            format!(
                "It is not merged into {main}, but another branch or tag has its commits, so none are lost."
            )
        };
        plate(560.0)
            .child(title(format!("Delete {}?", plan.name)))
            .child(div().mt(px(6.0)).child(about))
            .children(commit_list(&plan.lost, plan.lost_count))
            .child(
                div()
                    .mt(px(10.0))
                    .text_size(px(15.0))
                    .text_color(soft())
                    .child("Only the branch on this PC is deleted. One on the remote stays."),
            )
            .child(self.answers("Delete branch", Tone::Danger, cx))
    }

    fn force(&self, plan: &ForcePush, cx: &mut Context<Self>) -> Div {
        let place = format!("{} on {}", plan.to.branch, plan.to.remote);
        let about = if plan.lost.is_empty() {
            format!("Nothing on {place} is lost. A normal push would work, too.")
        } else {
            format!(
                "{} on {place} would be replaced by your version:",
                some(plan.lost_count, "commit")
            )
        };
        plate(560.0)
            .child(title(format!("Force push {}?", plan.branch)))
            .child(div().mt(px(6.0)).child(about))
            .children(commit_list(&plan.lost, plan.lost_count))
            .child(
                div()
                    .mt(px(10.0))
                    .text_size(px(15.0))
                    .text_color(soft())
                    .child("If somebody has pushed since your last fetch, nothing happens."),
            )
            .child(self.answers("Force push", Tone::Danger, cx))
    }
}

/// The files that would lose something, and the lines that would go.
fn lost_files(files: &[LostFile], lines: &Arc<Vec<Line>>) -> [AnyElement; 2] {
    let shown = lines.clone();
    [
        div()
            .id("lost files")
            .mt(px(12.0))
            .max_h(px(120.0))
            .overflow_y_scroll()
            .children(files.iter().map(|file| {
                div()
                    .py(px(3.0))
                    .flex()
                    .gap(px(10.0))
                    .text_size(px(15.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(file.change.path.clone())),
                    )
                    .when(file.deletes, |row| {
                        row.child(div().text_color(rgb(0xff8b7d)).child("deletes the file"))
                    })
                    .child(counts(file.added, file.removed))
            }))
            .into_any_element(),
        uniform_list("lost lines", shown.len(), move |range, _, _| {
            range.map(|index| diff_line(&shown[index])).collect()
        })
        .mt(px(10.0))
        .h(px((lines.len() as f32 * DIFF_LINE + 16.0).min(260.0)))
        .py(px(8.0))
        .rounded(px(12.0))
        .bg(rgb(0x15171a))
        .font_family(MONO)
        .text_size(px(14.0))
        .line_height(px(DIFF_LINE))
        .into_any_element(),
    ]
}

/// Commits that would be lost: the newest ones, and how many there are in all.
fn commit_list(commits: &[LogEntry], count: usize) -> Option<AnyElement> {
    if commits.is_empty() {
        return None;
    }
    let rows = commits.iter().map(|commit| {
        div()
            .py(px(4.0))
            .text_size(px(15.0))
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(SharedString::from(commit.message.clone())),
            )
            .child(div().truncate().text_color(soft()).child(format!(
                "{}, {}, {}",
                commit.author,
                commit.date,
                commit.id.get(..8).unwrap_or(&commit.id)
            )))
    });
    Some(
        div()
            .id("lost commits")
            .mt(px(12.0))
            .px(px(14.0))
            .py(px(6.0))
            .max_h(px(LIST))
            .overflow_y_scroll()
            .rounded(px(12.0))
            .bg(rgb(0x15171a))
            .children(rows)
            .children((count > commits.len()).then(|| {
                let more = some(count - commits.len(), "older commit");
                div().py(px(4.0)).child(format!("And {more}"))
            }))
            .into_any_element(),
    )
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// A glass box for choosing something.
fn menu(width: f32) -> Div {
    div()
        .relative()
        .w(px(width))
        .p(px(22.0))
        .flex()
        .flex_col()
        .child(glass(PanelStyle::new(26.0, 8.0)))
}

/// A solid box for text that has to be read well.
fn plate(width: f32) -> Div {
    div()
        .w(px(width))
        .p(px(24.0))
        .flex()
        .flex_col()
        .rounded(px(24.0))
        .bg(solid())
        .shadow(shadow())
}

fn item(
    id: &'static str,
    text: &'static str,
    on_click: impl Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .h(px(42.0))
        .px(px(12.0))
        .flex()
        .items_center()
        .rounded(px(14.0))
        .cursor_pointer()
        .hover(|row| row.bg(rgba(0xffffff21)))
        .on_click(on_click)
        .child(text)
}
