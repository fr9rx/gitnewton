//! How the window looks: the tree, the glass around it and the messages on top.

use std::sync::Arc;

use gitnewton_core::{git::Cancel, layout::track, read::Kind};
use gitnewton_glass::PanelStyle;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, FontWeight, IntoElement, MouseButton,
    PathBuilder, Pixels, Render, SharedString, Window, canvas, div, point, prelude::*, px, rgb,
    rgba, uniform_list,
};

use crate::{
    SANS, background,
    grow::grow,
    ink,
    intro::Intro,
    motion::{BAR_HEIGHT, Motion, TIP_HEIGHT, TIP_WIDTH, Target, Tip},
    parts::{Tone, button, counts, glass, lighter, quiet_button, shadow, some, title},
    soft, solid,
    tree_view::TreeFrame,
    workspace::{Dialog, Panel, Workspace},
};

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        let (width, height) = (f32::from(size.width) as f64, f32::from(size.height) as f64);
        self.motion.resize(width, height);
        if self.focus.is_none() {
            self.set_up(window, cx);
        }
        let toolbar = self.toolbar(cx);
        self.advance(window, cx);

        let has_tree = !self.motion.tree.commits.is_empty();
        let has_repo = self.open.is_some() || self.is_sample();
        let panel = self.panel.filter(|_| self.slid > 0.0 && has_repo);
        if panel != Some(Panel::Pulls)
            && let (Some(pulls), Some(focus)) = (&self.pulls, &self.focus)
            && pulls.read(cx).has_keyboard(window, cx)
        {
            focus.clone().focus(window, cx);
        }
        let window = div()
            .size_full()
            .relative()
            .overflow_hidden()
            .when_some(self.focus.as_ref(), |window, focus| {
                window.track_focus(focus)
            })
            .on_key_down(cx.listener(Self::on_key))
            .bg(background())
            .font_family(SANS)
            .text_size(px(16.0))
            .line_height(px(22.4))
            .text_color(ink());
        if self.intro.as_ref().is_some_and(Intro::hides_app) {
            return window.children(self.opening(cx));
        }
        window
            .child(self.tree(cx))
            .when(has_repo && !has_tree, |window| {
                window.child(self.no_commits_yet(cx))
            })
            .when(has_repo, |window| {
                window
                    .child(self.sidebar(cx))
                    .child(toolbar)
                    .children(self.motion.tip().map(|tip| self.tip(tip, cx)))
            })
            .when(!has_repo, |window| window.child(self.welcome(cx)))
            .children(panel.map(|panel| match panel {
                Panel::Commit => self.commit_panel(width, height, cx).into_any_element(),
                Panel::Changes => self.changes_panel(width, height, cx).into_any_element(),
                Panel::Pulls => self.pulls_panel(width, cx).into_any_element(),
            }))
            .children(self.dialog(cx))
            .children(self.message_box(cx))
            .children(self.opening(cx))
    }
}

/// A small speaker, with waves when sound is on and a cross when it is off.
fn paint_speaker(bounds: Bounds<Pixels>, on: bool, window: &mut Window) {
    let center = bounds.center();
    let at = |x: f32, y: f32| center + point(px(x), px(y));
    let color = if on { ink() } else { soft() };
    let mut body = PathBuilder::fill();
    let corners = [
        (-10.0, -3.0),
        (-6.0, -3.0),
        (-1.0, -7.5),
        (-1.0, 7.5),
        (-6.0, 3.0),
        (-10.0, 3.0),
    ];
    body.add_polygon(&corners.map(|(x, y)| at(x, y)), true);
    let mut lines = PathBuilder::stroke(px(1.8));
    if on {
        lines.move_to(at(3.0, -3.5));
        lines.curve_to(at(3.0, 3.5), at(6.0, 0.0));
        lines.move_to(at(6.0, -6.5));
        lines.curve_to(at(6.0, 6.5), at(12.0, 0.0));
    } else {
        lines.move_to(at(3.0, -3.5));
        lines.line_to(at(10.0, 3.5));
        lines.move_to(at(10.0, -3.5));
        lines.line_to(at(3.0, 3.5));
    }
    for path in [body, lines] {
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}

impl Workspace {
    fn opening(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let intro = self.intro.clone()?;
        let is_in_front = intro.is_in_front();
        let picture = canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| intro.paint(bounds, window, cx),
        );
        Some(
            div()
                .absolute()
                .inset_0()
                .when(is_in_front, |cover| {
                    cover.occlude().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.skip_intro();
                            cx.notify();
                        }),
                    )
                })
                .child(picture.size_full())
                .into_any_element(),
        )
    }

    fn tree(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let opacities: Vec<f32> = (0..self.motion.tree.branches.len())
            .map(|branch| self.motion.name_opacity(branch))
            .collect();
        let frame = TreeFrame {
            picture: self.picture.clone(),
            view: self.motion.view(),
            text_zoom: self.text_zoom,
            light: self.motion.light(),
            moves: self.motion.newton.moves(),
            name_opacity: Box::new(move |branch| opacities[branch]),
            names: self.names.clone(),
        };
        div()
            .id("tree")
            .absolute()
            .inset_0()
            .map(|tree| {
                if self.motion.dragging() {
                    tree.cursor_grabbing()
                } else if self.motion.target().is_some() {
                    tree.cursor_pointer()
                } else {
                    tree.cursor_grab()
                }
            })
            .on_mouse_move(cx.listener(Self::on_move))
            .on_hover(cx.listener(Self::on_hover))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_press))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_release))
            .on_scroll(cx.listener(Self::on_scroll))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| frame.paint(bounds, window, cx),
                )
                .size_full(),
            )
    }

    // ---- sidebar

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .left(px(14.0))
            .top(px(14.0))
            .bottom(px(14.0))
            .w(px(226.0))
            .px(px(10.0))
            .py(px(18.0))
            .flex()
            .flex_col()
            .occlude()
            .child(glass(PanelStyle::new(26.0, 5.0)))
            .child(self.tabs(cx).mb(px(10.0)))
            .child(self.sidebar_top(cx))
            .child(if self.open.is_some() {
                self.branch_list(cx).into_any_element()
            } else {
                self.sample_list(cx).into_any_element()
            })
    }

    /// The two halves of the app. They are always there, also without a repo.
    fn tabs(&self, cx: &mut Context<Self>) -> Div {
        let tab = |id: &'static str, on: bool| {
            div()
                .id(id)
                .h(px(34.0))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .rounded(px(17.0))
                .text_size(px(15.0))
                .whitespace_nowrap()
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .text_color(if on { ink() } else { soft() })
                .when(on, |tab| tab.bg(rgba(0xffffff30)))
                .when(!on, |tab| tab.hover(|tab| tab.bg(rgba(0xffffff1c))))
        };
        let on_pulls = self.shows_pulls();
        let pulls = self.pulls.as_ref().map(|pulls| pulls.read(cx));
        let count = pulls.and_then(|pulls| pulls.open_count);
        let count = count.filter(|count| *count > 0);
        div()
            .w_full()
            .p(px(3.0))
            .flex()
            .flex_none()
            .rounded(px(20.0))
            .bg(rgba(0x00000040))
            .child(
                tab("tree tab", !on_pulls)
                    .flex_none()
                    .w(px(56.0))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.show_tree();
                        cx.notify();
                    }))
                    .child("Tree"),
            )
            .child(
                tab("pull requests tab", on_pulls)
                    .flex_1()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_pulls(cx)))
                    .child("Pull requests")
                    .children(count.map(|count| {
                        div()
                            .text_size(px(13.0))
                            .text_color(soft())
                            .child(count.to_string())
                    })),
            )
    }

    fn sidebar_top(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let name = |text: SharedString| {
            div()
                .text_size(px(23.0))
                .line_height(px(27.0))
                .font_weight(FontWeight::BOLD)
                .truncate()
                .child(text)
        };
        let line = |text: SharedString| {
            div()
                .mt(px(2.0))
                .text_size(px(14.0))
                .text_color(soft())
                .truncate()
                .child(text)
        };
        let Some(open) = &self.open else {
            let count = self.motion.tree.branches.len();
            return div()
                .mx(px(10.0))
                .mb(px(14.0))
                .child(name("gitnewton".into()))
                .child(line(if count == 7 {
                    "7 branches, 1 not pushed".into()
                } else {
                    format!("{count} branches").into()
                }));
        };
        let status = &open.snapshot.status;
        let state = match (&status.branch, self.current()) {
            _ if status.rebasing => "In the middle of a rebase".to_owned(),
            (None, _) => "No branch, on one commit".to_owned(),
            (Some(branch), None) => format!("{branch}, no commits yet"),
            (Some(_), Some(branch)) => match &branch.upstream {
                Some(upstream) => track(upstream),
                None => "Not on a remote yet".into(),
            },
        };
        let count = status.changes.len();
        let picked = self.panel_open && self.panel == Some(Panel::Changes);
        div()
            .child(
                div()
                    .id("repo")
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(14.0))
                    .cursor_pointer()
                    .hover(|row| row.bg(rgba(0xffffff21)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.show_dialog(Some(Dialog::Repos));
                        cx.notify();
                    }))
                    .child(name(open.repo.name().into()))
                    .child(line(state.into())),
            )
            .child(
                div()
                    .id("changes")
                    .mt(px(8.0))
                    .h(px(44.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .rounded(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .when(picked, |row| row.bg(rgba(0xffffff21)))
                    .hover(|row| row.bg(rgba(0xffffff21)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if this.panel_open && this.panel == Some(Panel::Changes) {
                            this.close_panel();
                            cx.notify();
                        } else {
                            this.open_changes(cx);
                        }
                    }))
                    .child("Changes")
                    .child(if count > 0 {
                        div()
                            .px(px(9.0))
                            .rounded(px(11.0))
                            .bg(rgb(0xf3f4f1))
                            .text_color(rgb(0x191b1f))
                            .text_size(px(14.0))
                            .child(count.to_string())
                    } else {
                        div().text_size(px(14.0)).text_color(soft()).child("none")
                    }),
            )
            .child(
                div()
                    .mt(px(12.0))
                    .mb(px(4.0))
                    .pl(px(10.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(14.0))
                    .text_color(soft())
                    .child("Branches")
                    .child(quiet_button(
                        "new branch",
                        "New",
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.ask_name(None, window, cx);
                        }),
                    )),
            )
    }

    fn branch_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let branches = match &self.open {
            Some(open) => open.branches.clone(),
            None => Arc::default(),
        };
        let tree = self.motion.tree.clone();
        let picked = match self.motion.target() {
            Some(Target::Branch(branch)) => Some(tree.branches[branch].name.clone()),
            _ => None,
        };
        let view = cx.entity();
        uniform_list("branches", branches.len(), move |range, _, _| {
            range
                .map(|index| {
                    let branch = branches[index].clone();
                    let (go, menu) = (view.clone(), view.clone());
                    let (going, asked) = (branch.clone(), branch.clone());
                    let away = branch.upstream.as_ref().map(|up| (up.ahead, up.behind));
                    let away = match away {
                        Some((ahead, behind)) if ahead > 0 && behind > 0 => {
                            Some(format!("↑{ahead} ↓{behind}"))
                        }
                        Some((ahead, _)) if ahead > 0 => Some(format!("↑{ahead}")),
                        Some((_, behind)) if behind > 0 => Some(format!("↓{behind}")),
                        _ => None,
                    };
                    div().id(index).h(px(42.0)).child(
                        div()
                            .id("branch")
                            .h(px(40.0))
                            .pl(px(10.0))
                            .pr(px(4.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .rounded(px(14.0))
                            .cursor_pointer()
                            .when(picked.as_ref() == Some(&branch.name), |row| {
                                row.bg(rgba(0xffffff21))
                            })
                            .hover(|row| row.bg(rgba(0xffffff21)))
                            .on_click(move |_: &ClickEvent, _, cx| {
                                go.update(cx, |this, cx| this.go_to_listed(&going, cx));
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(13.0))
                                    .rounded_full()
                                    .bg(rgb(branch.color)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(15.0))
                                    .when(branch.current, |name| name.font_weight(FontWeight::BOLD))
                                    .when(branch.remote, |name| name.text_color(soft()))
                                    .child(SharedString::from(branch.name.clone())),
                            )
                            .children(away.map(|away| {
                                div()
                                    .flex_none()
                                    .text_size(px(13.0))
                                    .text_color(soft())
                                    .child(away)
                            }))
                            .child(quiet_button("menu", "•••", move |_, _, cx| {
                                cx.stop_propagation();
                                menu.update(cx, |this, cx| {
                                    this.show_dialog(Some(Dialog::Branch(asked.clone())));
                                    cx.notify();
                                });
                            })),
                    )
                })
                .collect()
        })
        .flex_1()
        .min_h_0()
    }

    /// The glass test's list, without a repo.
    fn sample_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tree = self.motion.tree.clone();
        let picked = match self.motion.target() {
            Some(Target::Branch(branch)) => Some(branch),
            _ => None,
        };
        let view = cx.entity();
        uniform_list("branches", tree.branches.len(), move |range, _, _| {
            range
                .map(|index| {
                    let branch = &tree.branches[index];
                    let view = view.clone();
                    div().id(index).h(px(46.0)).child(
                        div()
                            .id("branch")
                            .h(px(44.0))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .rounded(px(14.0))
                            .cursor_pointer()
                            .when(picked == Some(index), |row| row.bg(rgba(0xffffff21)))
                            .hover(|row| row.bg(rgba(0xffffff21)))
                            .on_click(move |_: &ClickEvent, _, cx| {
                                view.update(cx, |this, cx| {
                                    this.show_tree();
                                    this.motion.go_to(index);
                                    cx.notify();
                                });
                            })
                            .child(
                                div()
                                    .flex_none()
                                    .size(px(15.0))
                                    .rounded_full()
                                    .bg(rgb(branch.color)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(SharedString::from(branch.name.clone())),
                            ),
                    )
                })
                .collect()
        })
        .flex_1()
        .min_h_0()
    }

    // ---- toolbar

    /// Also tells the motion how wide it is, so the hover box can stay clear of it.
    fn toolbar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        type Action = Box<dyn Fn(&mut Workspace, &mut Context<Workspace>)>;
        let zoom = |step: fn(&mut Motion)| -> Option<Action> {
            Some(Box::new(move |this, cx| {
                step(&mut this.motion);
                cx.notify();
            }))
        };
        let mut buttons: Vec<(SharedString, f32, Option<Action>)> = Vec::new();
        if let Some(open) = &self.open {
            let current = self.current().cloned();
            let has_remote = !open.snapshot.remotes.is_empty();
            let upstream = current.as_ref().and_then(|branch| branch.upstream.clone());
            let counted = |name: &str, count: u32| match count {
                0 => name.to_owned().into(),
                count => format!("{name} {count}").into(),
            };
            let behind = upstream.as_ref().map_or(0, |up| up.behind);
            let ahead = upstream.as_ref().map_or(0, |up| up.ahead);
            let can_pull = upstream.as_ref().is_some_and(|up| !up.gone);
            buttons.push((
                "Fetch".into(),
                72.0,
                has_remote.then(|| -> Action { Box::new(|this, cx| this.fetch(cx)) }),
            ));
            buttons.push((
                counted("Pull", behind),
                80.0,
                can_pull.then(|| -> Action { Box::new(|this, cx| this.pull(cx)) }),
            ));
            buttons.push((
                counted("Push", ahead),
                84.0,
                current.filter(|_| has_remote).map(|branch| -> Action {
                    Box::new(move |this, cx| this.push(branch.clone(), cx))
                }),
            ));
        } else {
            buttons.push(("Push 2".into(), 84.0, Some(Box::new(|_, _| {}))));
        }
        buttons.push(("−".into(), 44.0, zoom(|motion| motion.zoom_step(1.0 / 1.3))));
        buttons.push(("+".into(), 44.0, zoom(|motion| motion.zoom_step(1.3))));
        buttons.push(("Fit".into(), 56.0, zoom(Motion::fit)));

        let gaps = 2.0 * (buttons.len() - 1) as f32;
        let mut width = buttons.iter().map(|(_, width, _)| width).sum::<f32>() + gaps + 16.0;
        let speaker = self.has_sound().then(|| {
            width += 46.0;
            let on = self.sound_on;
            div()
                .id("sound")
                .size(px(44.0))
                .rounded(px(22.0))
                .cursor_pointer()
                .hover(|button| button.bg(rgba(0xffffff26)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_sound(cx)))
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| paint_speaker(bounds, on, window),
                    )
                    .size_full(),
                )
        });
        self.motion.bar_width = width as f64;
        div()
            .absolute()
            .right(px(14.0))
            .top(px(14.0))
            .w(px(width))
            .h(px(BAR_HEIGHT as f32))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(2.0))
            .occlude()
            .child(glass(PanelStyle::new(28.0, 3.0)))
            .children(buttons.into_iter().map(|(name, width, action)| {
                div()
                    .id(name.clone())
                    .w(px(width))
                    .h(px(44.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(22.0))
                    .when(action.is_none(), |button| button.opacity(0.4))
                    .when_some(action, |button, action| {
                        button
                            .cursor_pointer()
                            .hover(|button| button.bg(rgba(0xffffff26)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                action(this, cx);
                            }))
                    })
                    .child(name)
            }))
            .children(speaker)
            .into_any_element()
    }

    // ---- hover box

    fn tip(&self, tip: Tip, cx: &App) -> impl IntoElement + use<> {
        let wrapped = || {
            div()
                .mt(px(4.0))
                .text_size(px(15.0))
                .text_color(rgb(0xdfe2e6))
        };
        let line = || wrapped().truncate();
        let last = || line().text_color(ink()).font_weight(FontWeight::MEDIUM);
        let title = |text: &str, color| {
            div()
                .text_size(px(18.0))
                .line_height(px(22.5))
                .font_weight(FontWeight::BOLD)
                .text_color(color)
                .line_clamp(2)
                .child(SharedString::from(text.to_owned()))
        };
        let tree = &self.motion.tree;
        let text: Vec<AnyElement> = match tip.target {
            Target::Commit(index) => {
                let commit = &tree.commits[index];
                let branch = &tree.branches[commit.branch].name;
                let by = if branch.is_empty() {
                    commit.author.clone()
                } else {
                    format!("{} on {branch}", commit.author)
                };
                let files = match self.files_of(index) {
                    Some(files) => last()
                        .flex()
                        .gap(px(6.0))
                        .child(format!("{} changed", some(files.len(), "file")))
                        .child(counts(
                            files.iter().map(|file| file.added).sum(),
                            files.iter().map(|file| file.removed).sum(),
                        )),
                    None => last().text_color(soft()).child("Counting files…"),
                };
                vec![
                    title(&commit.message, ink()).into_any_element(),
                    line().child(by).into_any_element(),
                    line().child(commit.date.clone()).into_any_element(),
                    div().flex_1().into_any_element(),
                    files.into_any_element(),
                ]
            }
            Target::Branch(index) => {
                let branch = &tree.branches[index];
                let newest = tree.commits_of(index).next_back();
                let newest = newest.map_or("", |commit| tree.commits[commit].message.as_str());
                let name = if branch.name.is_empty() {
                    "Branch without a name"
                } else {
                    &branch.name
                };
                let mut lines = vec![
                    title(name, lighter(branch.color)).into_any_element(),
                    wrapped()
                        .line_height(px(20.0))
                        .line_clamp(2)
                        .child(format!("Last: {newest}"))
                        .into_any_element(),
                    div().flex_1().into_any_element(),
                ];
                let pull_request = match &self.pulls {
                    Some(pulls) => pulls.read(cx).of_branch(&branch.name),
                    None => Some(branch.pull_request.clone()).filter(|text| !text.is_empty()),
                };
                if let Some(pull_request) = pull_request {
                    lines.insert(2, line().child(branch.status.clone()).into_any_element());
                    lines.push(last().child(pull_request).into_any_element());
                } else {
                    lines.push(last().child(branch.status.clone()).into_any_element());
                }
                lines
            }
        };
        let opacity = (tip.scale as f32 * 1.8).min(1.0);
        let card = div()
            .absolute()
            .left(px(tip.x as f32))
            .top(px(tip.y as f32))
            .w(px(TIP_WIDTH as f32))
            .h(px(TIP_HEIGHT as f32))
            .px(px(20.0))
            .py(px(17.0))
            .flex()
            .flex_col()
            .opacity(opacity * tip.text)
            .children(text);
        let style = PanelStyle {
            opacity,
            ..PanelStyle::new(26.0, 3.0)
        };
        let from = point(px(tip.from[0] as f32), px(tip.from[1] as f32));
        grow(card, style, from, tip.scale as f32)
    }

    // ---- when there is no tree

    fn no_commits_yet(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has_files = self
            .changes()
            .iter()
            .any(|change| change.unstaged == Some(Kind::Untracked) || change.staged.is_some());
        div()
            .absolute()
            .left(px(254.0))
            .right_0()
            .top_0()
            .bottom_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .child(title("No commits yet"))
            .child(div().text_color(soft()).child(if has_files {
                "Stage your files and write a message to make the first one."
            } else {
                "Add some files to this folder, and they show up under Changes."
            }))
            .child(div().mt(px(8.0)).child(button(
                "see changes",
                "Open changes",
                Tone::Main,
                Some(Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.open_changes(cx);
                }))),
            )))
    }

    fn welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let center = div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(
                div()
                    .absolute()
                    .top(px(20.0))
                    .w(px(226.0))
                    .child(self.tabs(cx)),
            );
        if self.loading {
            let folder = self.recent.first().map(|f| f.display().to_string());
            return center
                .gap(px(6.0))
                .child(title("Reading the repo…"))
                .child(div().text_color(soft()).child(folder.unwrap_or_default()));
        }
        center.child(
            div()
                .w(px(520.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    div()
                        .text_size(px(34.0))
                        .line_height(px(40.0))
                        .font_weight(FontWeight::BOLD)
                        .child(if self.shows_pulls() {
                            "Pull requests"
                        } else {
                            "gitnewton"
                        }),
                )
                .when(self.shows_pulls(), |list| {
                    list.child(
                        div()
                            .text_color(soft())
                            .child("Open a repo that is on GitHub to see its pull requests."),
                    )
                })
                .children(self.failed.clone().map(|text| {
                    div()
                        .p(px(14.0))
                        .rounded(px(14.0))
                        .bg(rgb(0x3a1e1c))
                        .child(text)
                }))
                .child(self.repo_list(cx)),
        )
    }

    /// The recent repos and a way to open another one.
    pub(crate) fn repo_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.open.as_ref().map(|open| open.repo.folder().to_owned());
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .children(
                self.recent
                    .iter()
                    .take(8)
                    .enumerate()
                    .map(|(index, folder)| {
                        let name = folder.file_name().map_or_else(
                            || folder.display().to_string(),
                            |name| name.to_string_lossy().into_owned(),
                        );
                        let path = folder.clone();
                        div()
                            .id(index)
                            .px(px(14.0))
                            .py(px(8.0))
                            .rounded(px(14.0))
                            .cursor_pointer()
                            .when(current.as_ref() == Some(folder), |row| {
                                row.bg(rgba(0xffffff14))
                            })
                            .hover(|row| row.bg(rgba(0xffffff21)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.open_folder(path.clone(), cx);
                            }))
                            .child(div().font_weight(FontWeight::MEDIUM).truncate().child(name))
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .text_color(soft())
                                    .truncate()
                                    .child(folder.display().to_string()),
                            )
                    }),
            )
            .child(div().mt(px(8.0)).flex().child(button(
                "open folder",
                "Open a folder…",
                Tone::Main,
                Some(Box::new(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.pick_folder(window, cx);
                }))),
            )))
    }

    // ---- messages

    /// What is going on, or what Git said.
    fn message_box(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let row = div()
            .occlude()
            .max_w(px(680.0))
            .pl(px(20.0))
            .pr(px(10.0))
            .py(px(10.0))
            .flex()
            .items_center()
            .gap(px(14.0))
            .rounded(px(20.0))
            .shadow(shadow());
        let row = if let Some(notice) = &self.notice {
            row.bg(if notice.error { rgb(0x4a2421) } else { solid() })
                .child(
                    div()
                        .id("notice")
                        .flex_1()
                        .min_w_0()
                        .max_h(px(260.0))
                        .overflow_y_scroll()
                        .child(SharedString::from(notice.text.clone())),
                )
                .child(quiet_button(
                    "dismiss",
                    "OK",
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.notice = None;
                        cx.notify();
                    }),
                ))
        } else if let Some(busy) = &self.busy {
            row.bg(solid())
                .child(div().min_w_0().truncate().child(format!("{}…", busy.what)))
                .children(busy.cancel.clone().map(|cancel: Cancel| {
                    quiet_button("cancel", "Cancel", move |_, _, _| cancel.cancel())
                }))
        } else if self.loading && self.open.is_some() {
            row.bg(solid()).pr(px(20.0)).child("Reading the repo…")
        } else {
            return None;
        };
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(28.0))
                .flex()
                .justify_center()
                .child(row)
                .into_any_element(),
        )
    }
}
