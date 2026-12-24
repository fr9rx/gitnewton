//! What a pull request changes: every file's diff in one long list, with the comments on
//! its lines.

use gitnewton_core::{
    diff::{Line, LineKind},
    pulls::{File, Spot},
};
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, IntoElement, SharedString, div, list, prelude::*,
    px, rgb, rgba, uniform_list,
};

use super::{FileRow, FilesState, Pulls, Writing, short_path, side_word, talk::card};
use crate::{
    MONO, added, ink,
    parts::{DIFF_LINE, counts, quiet_button, some},
    prose::prose,
    removed, soft,
};

/// The list of files needs a panel that is wide enough.
const ROOM_FOR_LIST: f32 = 860.0;

impl Pulls {
    pub(super) fn files_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let words = |text: String| {
            div()
                .flex_1()
                .text_color(soft())
                .child(text)
                .into_any_element()
        };
        let files = match &self.files {
            FilesState::Loading => return words("Reading the changes…".into()),
            FilesState::Failed(why) => return words(why.clone()),
            FilesState::Ready(files) if files.is_empty() => {
                return words("No files are changed.".into());
            }
            FilesState::Ready(files) => files.clone(),
        };
        let view = cx.entity();
        let rows = list(self.file_list.clone(), move |index, _, cx| {
            view.update(cx, |this, cx| {
                div()
                    .id(index)
                    .w_full()
                    .child(this.file_row(index, cx))
                    .into_any_element()
            })
        });
        let view = cx.entity();
        let count = files.len();
        let names = uniform_list("file names", count, move |range, _, _| {
            range
                .map(|index| {
                    let file = &files[index];
                    let view = view.clone();
                    div()
                        .id(index)
                        .w_full()
                        .h(px(32.0))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .rounded(px(10.0))
                        .text_size(px(14.0))
                        .cursor_pointer()
                        .hover(|row| row.bg(rgba(0xffffff14)))
                        .on_click(move |_: &ClickEvent, _, cx| {
                            view.update(cx, |this, cx| this.go_to_file(index, cx));
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(SharedString::from(short_path(&file.path).to_owned())),
                        )
                        .child(counts(file.added, file.removed))
                })
                .collect()
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(self.commit.as_ref().map(|commit| {
                let short = commit.get(..8).unwrap_or(commit).to_owned();
                div()
                    .flex_none()
                    .mb(px(10.0))
                    .flex()
                    .items_center()
                    .text_size(px(15.0))
                    .child(format!(
                        "Only {} from commit {short}. Comments are in the whole set of changes.",
                        some(count, "file")
                    ))
                    .child(quiet_button(
                        "all changes",
                        "Show all changes",
                        cx.listener(|this, _: &ClickEvent, _, cx| this.show_commit(None, cx)),
                    ))
            }))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(px(14.0))
                    .when(self.room > ROOM_FOR_LIST, |row| {
                        row.child(names.flex_none().w(px(240.0)).h_full())
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .rounded(px(12.0))
                            .overflow_hidden()
                            .bg(rgb(0x15171a))
                            .child(rows.size_full()),
                    ),
            )
            .into_any_element()
    }

    fn file_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let nothing = || div().into_any_element();
        let (FilesState::Ready(files), Some(row)) = (&self.files, self.file_rows.get(index)) else {
            return nothing();
        };
        match row {
            FileRow::Head(file) => self.file_head(&files[*file], cx).into_any_element(),
            FileRow::Line(file, line) => {
                let file = &files[*file];
                self.line_view(&file.path, &file.lines[*line], cx)
            }
            FileRow::Thread(index) => {
                let pull = self.pull.as_ref();
                match pull.and_then(|pull| pull.threads.get(*index)) {
                    Some(thread) => note(self.thread_view(*index, thread, false, cx)),
                    None => nothing(),
                }
            }
            FileRow::Draft(index) => {
                let index = *index;
                let drafts = self.my_drafts();
                let Some(draft) = drafts.and_then(|drafts| drafts.list.get(index)) else {
                    return nothing();
                };
                let head = self.pull.as_ref().map(|pull| &pull.head_commit);
                let place = format!(
                    "{}, {} {}",
                    draft.spot.path,
                    side_word(draft.spot.side),
                    draft.spot.line
                );
                let about = if drafts.map(|drafts| &drafts.commit) == head {
                    "Not sent yet. It goes with your review."
                } else {
                    "Not sent yet, and written on an older version. It goes with your review, to that version."
                };
                note(
                    card()
                        .border_1()
                        .border_color(rgb(0xffb84d))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .text_size(px(14.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_color(rgb(0xffb84d))
                                        .child(about)
                                        .child(div().text_color(soft()).child(place)),
                                )
                                .child(quiet_button(
                                    "drop",
                                    "Drop",
                                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.drop_draft(index, cx);
                                    }),
                                )),
                        )
                        .child(prose("text", &draft.body)),
                )
            }
            FileRow::Editor => {
                let place = match &self.writing {
                    Some(Writing::Line(spot)) => {
                        format!("On {} {}", side_word(spot.side), spot.line)
                    }
                    _ => String::new(),
                };
                note(
                    card()
                        .child(div().text_size(px(14.0)).text_color(soft()).child(place))
                        .child(self.editor_view("Comment now", true, cx)),
                )
            }
        }
    }

    fn file_head(&self, file: &File, cx: &mut Context<Self>) -> impl IntoElement {
        let folded = self.folded.contains(&file.path);
        let path = file.path.clone();
        let name = match &file.old_path {
            Some(old) => format!("{}  was {old}", file.path),
            None => file.path.clone(),
        };
        div()
            .id("head")
            .w_full()
            .min_h(px(42.0))
            .px(px(14.0))
            .py(px(8.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .bg(rgb(0x2a2e36))
            .border_t_1()
            .border_color(rgb(0x15171a))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.fold(&path, cx)))
            .child(
                div()
                    .flex_none()
                    .w(px(12.0))
                    .text_color(soft())
                    .child(if folded { "+" } else { "−" }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::MEDIUM)
                    .child(SharedString::from(name)),
            )
            .child(counts(file.added, file.removed))
    }

    /// Long lines wrap here: a review must not miss what is at their end.
    fn line_view(&self, path: &str, line: &Line, cx: &mut Context<Self>) -> AnyElement {
        let (mark, color, fill) = match line.kind {
            LineKind::Same => (" ", ink(), None),
            LineKind::Added => ("+", added(), Some(rgb(0x17301d))),
            LineKind::Removed => ("-", removed(), Some(rgb(0x3a1e1c))),
            LineKind::Note => ("", soft(), Some(rgb(0x1d2026))),
        };
        let number = match line.number {
            0 => String::new(),
            number => number.to_string(),
        };
        let spot = Spot::of(path, line).filter(|_| self.commit.is_none());
        div()
            .id("line")
            .group("line")
            .w_full()
            .min_h(px(DIFF_LINE))
            .pr(px(14.0))
            .flex()
            .font_family(MONO)
            .text_size(px(14.0))
            .line_height(px(DIFF_LINE))
            .text_color(color)
            .when_some(fill, |row, fill| row.bg(fill))
            .child(div().flex_none().w(px(26.0)).when(spot.is_some(), |place| {
                place.child(
                    div()
                        .ml(px(4.0))
                        .size(px(20.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.0))
                        .bg(rgb(0xf3f4f1))
                        .text_color(rgb(0x191b1f))
                        .opacity(0.0)
                        .group_hover("line", |button| button.opacity(1.0))
                        .child("+"),
                )
            }))
            .child(
                div()
                    .flex_none()
                    .w(px(54.0))
                    .text_color(rgb(0x7d838d))
                    .child(number),
            )
            .child(div().flex_none().w(px(16.0)).child(mark))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(SharedString::from(line.text.to_string())),
            )
            .when_some(spot, |row, spot| {
                row.cursor_pointer().on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        this.write(Writing::Line(spot.clone()), window, cx);
                    },
                ))
            })
            .into_any_element()
    }
}

/// Something between the lines of a diff.
fn note(content: impl IntoElement) -> AnyElement {
    div()
        .w_full()
        .max_w(px(860.0))
        .pl(px(34.0))
        .pr(px(14.0))
        .py(px(8.0))
        .child(content)
        .into_any_element()
}
