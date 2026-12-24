//! The glass test: the mockup's window, drawn by the real renderer.

use std::{sync::Arc, time::Instant};

use gitnewton_core::{
    diff::{Line, LineKind},
    sample,
    tree::Tree,
};
use gitnewton_glass::{PanelStyle, paint_panel};
use gpui::{
    AnyElement, Bounds, BoxShadow, ClickEvent, Context, FocusHandle, FontWeight, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render,
    ScrollEvent, SharedString, UniformListScrollHandle, Window, canvas, div, point, prelude::*, px,
    rgb, rgba, uniform_list,
};

use crate::{
    MONO, SANS, added, background,
    bench::{Bench, Scene},
    grow::grow,
    ink,
    motion::{BAR_HEIGHT, BAR_WIDTH, Click, Motion, TIP_HEIGHT, TIP_WIDTH, Target, Tip},
    removed, soft, solid,
    tree_view::{TreeFrame, TreePicture},
};

const DIFF_LINE: f32 = 22.4;
const DETAILS_WIDTH: f64 = 430.0;

pub struct Options {
    pub tree: Tree,
    pub diff_lines: usize,
    /// Give the open diff most of the window instead of the mockup's narrow panel.
    pub wide_diff: bool,
    pub bench: Option<Bench>,
}

pub struct GlassTest {
    pub motion: Motion,
    picture: Arc<TreePicture>,
    text_zoom: f64,
    last_frame: Option<Instant>,
    /// Set while a next frame is on its way.
    animating: bool,

    /// The commit whose changes are open. Stays set while the panel slides out.
    details: Option<usize>,
    details_open: bool,
    /// 0 to 1: how far the panel has slid in.
    slid: f32,
    wide_diff: bool,
    diff: Arc<Vec<Line>>,
    diff_scroll: UniformListScrollHandle,

    bench: Option<Bench>,
    /// Receives keys. Set when the window is first drawn.
    focus: Option<FocusHandle>,
}

impl GlassTest {
    pub fn new(options: Options, calm: bool) -> Self {
        let tree = Arc::new(options.tree);
        let mut motion = Motion::new(tree.clone());
        motion.calm = calm;
        let shows_diff = options
            .bench
            .as_ref()
            .is_some_and(|bench| bench.scene == Scene::Diff);
        let mut this = Self {
            motion,
            picture: Arc::new(TreePicture::new(&tree)),
            text_zoom: 1.0,
            last_frame: None,
            animating: false,
            details: None,
            details_open: false,
            slid: 0.0,
            wide_diff: options.wide_diff,
            diff: Arc::new(sample::diff(options.diff_lines)),
            diff_scroll: UniformListScrollHandle::new(),
            bench: options.bench,
            focus: None,
        };
        if shows_diff {
            this.open(tree.commits.len() - 1);
        }
        this
    }

    pub fn open(&mut self, commit: usize) {
        self.details = Some(commit);
        self.details_open = true;
    }

    pub fn close(&mut self) {
        self.details_open = false;
    }

    fn details_width(&self, window_width: f64) -> f64 {
        if self.wide_diff {
            window_width - crate::motion::LEFT - 28.0
        } else {
            DETAILS_WIDTH.min(window_width - 28.0)
        }
    }

    /// Moves everything on by `dt` seconds. Returns whether another frame is needed.
    pub fn tick(&mut self, dt: f32, size: [f64; 2]) -> bool {
        let goal = if self.details_open { 1.0 } else { 0.0 };
        let mut busy = self.slid != goal;
        if busy {
            let step = if self.motion.calm { 1.0 } else { dt / 0.34 };
            self.slid = if goal > self.slid {
                (self.slid + step).min(1.0)
            } else {
                (self.slid - step).max(0.0)
            };
        }
        self.motion.covered = if self.details_open {
            self.details_width(size[0]) + 14.0
        } else {
            0.0
        };
        busy |= self.motion.tick(dt);
        if self.motion.view().zoom == self.motion.goal_zoom() {
            self.text_zoom = self.motion.goal_zoom();
        }
        busy
    }

    fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let size = window.viewport_size();
        let size = [f32::from(size.width) as f64, f32::from(size.height) as f64];
        let now = Instant::now();
        // After a rest, the first frame counts as one ordinary frame.
        let dt = match self.last_frame.replace(now) {
            Some(last) if self.animating => (now - last).as_secs_f32(),
            _ => 1.0 / 60.0,
        };
        self.animating = false;

        let mut busy = false;
        if let Some(mut bench) = self.bench.take() {
            if let Some(time) = bench.frame() {
                bench.play(time, &mut self.motion, size);
                if bench.scene == Scene::Diff {
                    let height = self.diff.len() as f32 * DIFF_LINE - 600.0;
                    let offset = bench.diff_offset(time, height);
                    let scroll = self.diff_scroll.0.borrow().base_handle.clone();
                    scroll.set_offset(point(px(0.0), px(-offset)));
                }
                self.bench = Some(bench);
                busy = true;
            } else {
                cx.quit();
            }
        }
        busy |= self.tick(dt, size);
        if busy {
            self.animating = true;
            window.request_animation_frame();
        }
    }

    // ---- input

    fn benching(&self) -> bool {
        self.bench.is_some()
    }

    fn on_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.benching() {
            self.motion.pointer_moved(window_point(event.position));
            cx.notify();
        }
    }

    fn on_hover(&mut self, hovered: &bool, _: &mut Window, cx: &mut Context<Self>) {
        if !hovered && !self.benching() {
            self.motion.pointer_left();
            cx.notify();
        }
    }

    fn on_press(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.benching() {
            self.motion.pressed(window_point(event.position));
            cx.notify();
        }
    }

    fn on_release(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        match self.motion.released() {
            Click::Open(commit) => self.open(commit),
            Click::Close => self.close(),
            Click::Nothing => {}
        }
        cx.notify();
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.benching() {
            // Browsers scroll 100 pixels for a wheel step of 3 lines.
            let delta = event.delta.pixel_delta(px(100.0 / 3.0));
            self.motion
                .wheel(window_point(event.position), -f32::from(delta.y) as f64);
            cx.notify();
        }
    }

    // ---- parts of the window

    fn tree(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let opacities: Vec<f32> = (0..self.motion.tree.branches.len())
            .map(|branch| self.motion.name_opacity(branch))
            .collect();
        let frame = TreeFrame {
            picture: self.picture.clone(),
            view: self.motion.view(),
            text_zoom: self.text_zoom,
            light: self.motion.light(),
            name_opacity: Box::new(move |branch| opacities[branch]),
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

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tree = self.motion.tree.clone();
        let picked = match self.motion.target() {
            Some(Target::Branch(branch)) => Some(branch),
            _ => None,
        };
        let view = cx.entity();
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
            .child(
                div()
                    .mx(px(10.0))
                    .mb(px(4.0))
                    .text_size(px(23.0))
                    .line_height(px(25.3))
                    .font_weight(FontWeight::BOLD)
                    .child("gitnewton"),
            )
            .child(
                div()
                    .mx(px(10.0))
                    .mb(px(16.0))
                    .text_size(px(14.0))
                    .text_color(soft())
                    .child(if tree.branches.len() == 7 {
                        SharedString::from("7 branches, 1 not pushed")
                    } else {
                        format!("{} branches", tree.branches.len()).into()
                    }),
            )
            .child(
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
                                    )
                                    .when(branch.here, |row| {
                                        row.child(
                                            div()
                                                .flex_none()
                                                .text_size(px(13.0))
                                                .text_color(soft())
                                                .child("here"),
                                        )
                                    }),
                            )
                        })
                        .collect()
                })
                .flex_1()
                .min_h_0(),
            )
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        type Action = fn(&mut Motion);
        let buttons: [(&'static str, f32, Action); 4] = [
            ("Push 2", 84.0, |_| {}),
            ("−", 44.0, |motion| motion.zoom_step(1.0 / 1.3)),
            ("+", 44.0, |motion| motion.zoom_step(1.3)),
            ("Fit", 56.0, Motion::fit),
        ];
        div()
            .absolute()
            .right(px(14.0))
            .top(px(14.0))
            .w(px(BAR_WIDTH as f32))
            .h(px(BAR_HEIGHT as f32))
            .px(px(8.0))
            .flex()
            .items_center()
            .gap(px(2.0))
            .occlude()
            .child(glass(PanelStyle::new(28.0, 3.0)))
            .children(buttons.map(|(name, width, action)| {
                div()
                    .id(name)
                    .w(px(width))
                    .h(px(44.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(22.0))
                    .cursor_pointer()
                    .hover(|button| button.bg(rgba(0xffffff26)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        action(&mut this.motion);
                        cx.notify();
                    }))
                    .child(name)
            }))
    }

    fn tip(&self, tip: Tip) -> impl IntoElement {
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
                let files = commit.files.len();
                let added_lines: u32 = commit.files.iter().map(|file| file.added).sum();
                let removed_lines: u32 = commit.files.iter().map(|file| file.removed).sum();
                let branch = &tree.branches[commit.branch].name;
                vec![
                    title(&commit.message, ink()).into_any_element(),
                    line()
                        .child(format!("{} on {branch}", commit.author))
                        .into_any_element(),
                    line().child(commit.date.clone()).into_any_element(),
                    div().flex_1().into_any_element(),
                    last()
                        .flex()
                        .gap(px(4.0))
                        .child(format!(
                            "{files} file{} changed",
                            if files == 1 { "" } else { "s" }
                        ))
                        .child(div().text_color(added()).child(format!("+{added_lines}")))
                        .child(
                            div()
                                .text_color(removed())
                                .child(format!("−{removed_lines}")),
                        )
                        .into_any_element(),
                ]
            }
            Target::Branch(index) => {
                let branch = &tree.branches[index];
                let newest = tree.commits_of(index).next_back();
                let newest = newest.map_or("", |commit| tree.commits[commit].message.as_str());
                vec![
                    title(&branch.name, lighter(branch.color)).into_any_element(),
                    wrapped()
                        .line_height(px(20.0))
                        .line_clamp(2)
                        .child(format!("Last: {newest}"))
                        .into_any_element(),
                    line().child(branch.status.clone()).into_any_element(),
                    div().flex_1().into_any_element(),
                    last().child(branch.pull_request.clone()).into_any_element(),
                ]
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

    fn details(
        &self,
        commit: usize,
        window_width: f64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tree = &self.motion.tree;
        let commit = &tree.commits[commit];
        let width = self.details_width(window_width) as f32;
        let hidden = (1.0 - self.slid).powi(3);
        let diff = self.diff.clone();
        div()
            .absolute()
            .right(px(14.0 - hidden * (width + 30.0)))
            .top(px(84.0))
            .bottom(px(14.0))
            .w(px(width))
            .p(px(20.0))
            .flex()
            .flex_col()
            .rounded(px(22.0))
            .bg(solid())
            .shadow(vec![BoxShadow {
                color: gpui::black().opacity(0.45),
                offset: point(px(0.0), px(14.0)),
                blur_radius: px(20.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .occlude()
            .child(
                div()
                    .mr(px(48.0))
                    .text_size(px(22.0))
                    .line_height(px(26.4))
                    .font_weight(FontWeight::BOLD)
                    .child(commit.message.clone()),
            )
            .child(
                div()
                    .mt(px(6.0))
                    .mb(px(16.0))
                    .text_size(px(15.0))
                    .text_color(soft())
                    .child(format!(
                        "{} on {}",
                        commit.author, tree.branches[commit.branch].name
                    ))
                    .child(format!("{}, {}", commit.date, commit.id)),
            )
            .children(commit.files.iter().map(|file| {
                div()
                    .flex()
                    .gap(px(12.0))
                    .py(px(9.0))
                    .border_t_1()
                    .border_color(rgb(0x3a3e46))
                    .text_size(px(15.0))
                    .child(div().flex_1().min_w_0().child(file.path.clone()))
                    .child(div().text_color(added()).child(format!("+{}", file.added)))
                    .child(
                        div()
                            .text_color(removed())
                            .child(format!("−{}", file.removed)),
                    )
            }))
            .child(
                div()
                    .mt(px(12.0))
                    .mb(px(12.0))
                    .text_size(px(15.0))
                    .text_color(soft())
                    .child(format!("{} lines of sample code", diff.len())),
            )
            .child(
                uniform_list("diff", diff.len(), move |range, _, _| {
                    range.map(|index| diff_line(&diff[index])).collect()
                })
                .track_scroll(&self.diff_scroll)
                .flex_1()
                .min_h_0()
                .py(px(12.0))
                .bg(rgb(0x15171a))
                .rounded(px(12.0))
                .font_family(MONO)
                .text_size(px(14.0))
                .line_height(px(DIFF_LINE)),
            )
            .child(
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
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close();
                        cx.notify();
                    }))
                    .child("×"),
            )
    }
}

impl Render for GlassTest {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        let (width, height) = (f32::from(size.width) as f64, f32::from(size.height) as f64);
        self.motion.resize(width, height);
        if self.focus.is_none() {
            self.motion.names = self.picture.names(window);
            let focus = cx.focus_handle();
            focus.focus(window, cx);
            self.focus = Some(focus);
        }
        self.advance(window, cx);
        self.show(width, cx)
    }
}

impl GlassTest {
    /// The window's contents at this moment.
    fn show(&mut self, width: f64, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let details = self.details.filter(|_| self.slid > 0.0);
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .when_some(self.focus.as_ref(), |window, focus| {
                window.track_focus(focus)
            })
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close();
                    cx.notify();
                }
            }))
            .bg(background())
            .font_family(SANS)
            .text_size(px(16.0))
            .line_height(px(22.4))
            .text_color(ink())
            .child(self.tree(cx))
            .child(self.sidebar(cx))
            .child(self.toolbar(cx))
            .children(self.motion.tip().map(|tip| self.tip(tip)))
            .children(details.map(|commit| self.details(commit, width, cx)))
    }
}

/// Fills its parent with a glass panel.
fn glass(style: PanelStyle) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| paint_panel(window, bounds, style),
    )
    .absolute()
    .inset_0()
}

fn diff_line(line: &Line) -> AnyElement {
    let (mark, text, fill) = match line.kind {
        LineKind::Same => (" ", ink(), None),
        LineKind::Added => ("+", added(), Some(rgb(0x17301d))),
        LineKind::Removed => ("-", removed(), Some(rgb(0x3a1e1c))),
    };
    div()
        .h(px(DIFF_LINE))
        .w_full()
        .px(px(14.0))
        .flex()
        .whitespace_nowrap()
        .text_color(text)
        .when_some(fill, |row, fill| row.bg(fill))
        .child(
            div()
                .flex_none()
                .w(px(54.0))
                .text_color(rgb(0x7d838d))
                .child(line.number.to_string()),
        )
        .child(SharedString::from(format!("{mark} {}", line.text)))
        .into_any_element()
}

/// The branch colour with a third of white, for text on glass.
fn lighter(color: u32) -> gpui::Rgba {
    let mut color = rgb(color);
    for part in [&mut color.r, &mut color.g, &mut color.b] {
        *part = *part * 0.65 + 0.35;
    }
    color
}

fn window_point(at: gpui::Point<Pixels>) -> [f64; 2] {
    [f32::from(at.x) as f64, f32::from(at.y) as f64]
}
