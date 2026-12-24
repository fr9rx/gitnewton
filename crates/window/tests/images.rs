//! Draws the glass test in a hidden window with the real renderer and looks at the pixels.
//!
//! Every picture is also saved to `target/images/`, to look at or compare with the mockup.
//! `cargo test --release --test images`

use std::{cell::RefCell, path::PathBuf, process::exit, rc::Rc, time::Duration};

use anyhow::{Result, ensure};
use gitnewton::{
    motion::Target,
    workspace::{Options, Source, Workspace},
};
use gitnewton_core::sample;
use gpui::{
    AnyWindowHandle, App, Bounds, Entity, QuitMode, WindowBounds, WindowOptions, point, prelude::*,
    px, size,
};
use image::{RgbaImage, imageops};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::{
    Foundation::{HWND, LPARAM, RECT, WPARAM},
    UI::WindowsAndMessaging::{
        SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE, SendMessageW, ShowWindow, WM_DPICHANGED,
    },
};

const WIDTH: f32 = 1400.0;
const HEIGHT: f32 = 860.0;
const FRAME: f32 = 1.0 / 60.0;

/// The commit the mockup opens with.
const START: usize = 14;

fn main() {
    // Starts at one for the run itself, so a run that ends early counts as failed.
    let failed = Rc::new(RefCell::new(1));
    let count = failed.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        // Between two tests no window is open.
        cx.set_quit_mode(QuitMode::Explicit);
        gitnewton::init(cx).unwrap();
        cx.spawn(async move |cx| {
            type Test = fn(&mut Stage, &mut App) -> Result<()>;
            let tests: [(&str, Test); 12] = [
                ("cradle", cradle),
                ("refused", refused),
                ("pulled", pulled),
                ("speaker", speaker),
                ("opening", opening),
                ("rest", rest),
                ("branch_light", branch_light),
                ("commit_light", commit_light),
                ("reduced_motion", reduced_motion),
                ("panel_blurs_and_bends", panel_blurs_and_bends),
                ("long_history", long_history),
                ("diff", diff),
            ];
            for (name, test) in tests {
                let commits = (name == "long_history").then_some(5_000);
                let sound = name == "speaker";
                let stage = Stage::open_with(commits, name == "opening", sound, cx).await;
                let result = match stage {
                    Ok(mut stage) => cx.update(|cx| {
                        let result = test(&mut stage, cx);
                        stage
                            .window
                            .update(cx, |_, window, _| window.remove_window())
                            .ok();
                        result
                    }),
                    Err(error) => Err(error),
                };
                match result {
                    Ok(()) => println!("test {name} ... ok"),
                    Err(error) => {
                        println!("test {name} ... FAILED: {error:#}");
                        *count.borrow_mut() += 1;
                    }
                }
            }
            match window_changes(cx).await {
                Ok(()) => println!("test window_changes ... ok"),
                Err(error) => {
                    println!("test window_changes ... FAILED: {error:#}");
                    *count.borrow_mut() += 1;
                }
            }
            *count.borrow_mut() -= 1;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    if *failed.borrow() > 0 {
        exit(1);
    }
}

/// Resizes the window, minimises and restores it, and moves it between display scales, the way
/// Windows tells it to. Not inside an update, because the messages reach the app at once.
async fn window_changes(cx: &mut gpui::AsyncApp) -> Result<()> {
    let mut stage = Stage::open(None, false, cx).await?;
    let window = cx.update(|cx| {
        stage.picture("before_changes", cx)?;
        stage.window.update(cx, |_, window, _| {
            match HasWindowHandle::window_handle(window).unwrap().as_raw() {
                RawWindowHandle::Win32(handle) => HWND(handle.hwnd.get() as *mut _),
                _ => unreachable!("this is Windows"),
            }
        })
    })?;
    for (width, height) in [(720.0, 480.0), (1200.0, 560.0), (900.0, 600.0)] {
        cx.update(|cx| {
            stage.window.update(cx, |_, window, _| {
                window.resize(size(px(width), px(height)));
            })
        })?;
        // Windows resizes the window a moment later.
        cx.background_executor()
            .timer(Duration::from_millis(200))
            .await;
        let name = format!("size_{width}x{height}");
        let picture = cx.update(|cx| stage.picture(&name, cx))?;
        let shown = picture.image.width() as f32 / picture.scale;
        ensure!(
            (shown - width).abs() < 24.0,
            "{shown} wide instead of {width}"
        );
    }
    for dpi in [144u32, 96, 192, 120] {
        let mut place = RECT {
            left: 0,
            top: 0,
            right: 1400,
            bottom: 780,
        };
        let packed = (dpi | dpi << 16) as usize;
        let place = LPARAM(&raw mut place as isize);
        unsafe {
            SendMessageW(window, WM_DPICHANGED, Some(WPARAM(packed)), Some(place));
            let _ = ShowWindow(window, SW_SHOWMINNOACTIVE);
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        }
        let picture = cx.update(|cx| stage.picture(&format!("scale_{dpi}"), cx))?;
        let expected = dpi as f32 / 96.0;
        ensure!(
            picture.scale == expected,
            "scale {} instead of {expected}",
            picture.scale
        );
        let color = cx.update(|cx| {
            let [x, y] = stage.place([10.0 * 104.0, 0.0], cx);
            picture.at(x, y)
        });
        ensure!(
            color[1] > 50.0,
            "the tree is drawn at scale {expected}: {color:?}"
        );
    }
    cx.update(|cx| {
        stage
            .window
            .update(cx, |_, window, _| window.remove_window())
    })
}

struct Stage {
    window: AnyWindowHandle,
    view: Entity<Workspace>,
}

impl Stage {
    async fn open(commits: Option<usize>, intro: bool, cx: &mut gpui::AsyncApp) -> Result<Self> {
        Self::open_with(commits, intro, false, cx).await
    }

    async fn open_with(
        commits: Option<usize>,
        intro: bool,
        sound: bool,
        cx: &mut gpui::AsyncApp,
    ) -> Result<Self> {
        let options = Options {
            source: Source::Sample {
                tree: commits.map_or_else(sample::mockup, sample::generated),
                diff_lines: 10_000,
            },
            bench: None,
            intro,
            recent_file: None,
            // Only its button is looked at. It is off, so tests make no noise.
            sound_file: sound.then(|| {
                let file = std::env::temp_dir().join("gitnewton-test-sound.txt");
                gitnewton::sound::remember(&file, false).expect("the file can be written");
                file
            }),
        };
        let window = cx
            .update(|cx| {
                let bounds = Bounds {
                    origin: point(px(0.0), px(0.0)),
                    size: size(px(WIDTH), px(HEIGHT)),
                };
                cx.open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        titlebar: None,
                        focus: false,
                        show: false,
                        ..Default::default()
                    },
                    |_, cx| cx.new(|_| Workspace::new(options, false)),
                )
            })
            .await?;
        let view = cx.update(|cx| window.entity(cx))?;
        Ok(Self {
            window: window.into(),
            view,
        })
    }

    /// Lets the given number of frames pass without waiting for them.
    fn pass(&mut self, frames: usize, cx: &mut App) -> Result<()> {
        let size = self.size(cx)?;
        self.view.update(cx, |view, _| {
            for _ in 0..frames {
                view.tick(FRAME, size);
            }
        });
        Ok(())
    }

    fn size(&self, cx: &mut App) -> Result<[f64; 2]> {
        self.window.update(cx, |_, window, _| {
            let size = window.viewport_size();
            [f32::from(size.width) as f64, f32::from(size.height) as f64]
        })
    }

    /// Draws the window as it is now and saves the picture.
    fn picture(&mut self, name: &str, cx: &mut App) -> Result<Picture> {
        // Drawing lets one more frame pass, which doesn't matter here.
        let (image, scale) = self.window.update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            anyhow::Ok((window.render_to_image()?, window.scale_factor()))
        })??;
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/images");
        std::fs::create_dir_all(&folder)?;
        image.save(folder.join(format!("{name}.png")))?;
        Ok(Picture { image, scale })
    }

    /// Points at a commit or a branch without a mouse.
    fn point(&mut self, target: Option<Target>, cx: &mut App) -> Result<()> {
        // Sets the size, which the motion needs to know first.
        self.window
            .update(cx, |_, window, cx| window.draw(cx).clear(cx))?;
        self.view.update(cx, |view, _| {
            let at = match target {
                Some(Target::Commit(commit)) => view.motion.tree.position(commit),
                Some(Target::Branch(branch)) => {
                    let commit = view.motion.tree.commits_of(branch).next_back().unwrap();
                    let [x, y] = view.motion.tree.position(commit);
                    [x - 45.0, y]
                }
                None => {
                    view.motion.pointer_left();
                    return;
                }
            };
            let to = view.motion.view();
            let at = [
                at[0] as f64 * to.zoom + to.x + 3.0,
                at[1] as f64 * to.zoom + to.y - 2.0,
            ];
            view.motion.pointer_moved(at);
        });
        Ok(())
    }

    /// The window position of a place in the tree.
    fn place(&self, at: [f32; 2], cx: &App) -> [f32; 2] {
        let to = self.view.read(cx).motion.view();
        [
            (at[0] as f64 * to.zoom + to.x) as f32,
            (at[1] as f64 * to.zoom + to.y) as f32,
        ]
    }
}

struct Picture {
    image: RgbaImage,
    scale: f32,
}

impl Picture {
    fn at(&self, x: f32, y: f32) -> [f32; 3] {
        let x = (x * self.scale) as u32;
        let y = (y * self.scale) as u32;
        let pixel = self.image.get_pixel(
            x.min(self.image.width() - 1),
            y.min(self.image.height() - 1),
        );
        [0, 1, 2].map(|part| pixel[part] as f32)
    }

    /// The colours along a line, one per window pixel.
    fn line(&self, from: [f32; 2], to: [f32; 2]) -> Vec<[f32; 3]> {
        let length = (to[0] - from[0]).hypot(to[1] - from[1]) * self.scale;
        (0..length as usize)
            .map(|step| {
                let t = step as f32 / length;
                self.at(
                    from[0] + (to[0] - from[0]) * t,
                    from[1] + (to[1] - from[1]) * t,
                )
            })
            .collect()
    }

    /// Saves a part of the picture, enlarged without smoothing.
    fn closeup(&self, name: &str, center: [f32; 2]) -> Result<()> {
        let (width, height) = (160, 90);
        let corner = |at: f32, length: u32, limit: u32| {
            ((at * self.scale) as u32)
                .saturating_sub(length / 2)
                .min(limit - length)
        };
        let x = corner(center[0], width, self.image.width());
        let y = corner(center[1], height, self.image.height());
        let part = imageops::crop_imm(&self.image, x, y, width, height).to_image();
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/images");
        imageops::resize(&part, width * 6, height * 6, imageops::FilterType::Nearest)
            .save(folder.join(format!("{name}.png")))?;
        Ok(())
    }

    fn difference(&self, other: &Self) -> f32 {
        let pairs = self.image.as_raw().iter().zip(other.image.as_raw());
        let total: u64 = pairs.map(|(a, b)| a.abs_diff(*b) as u64).sum();
        total as f32 / self.image.as_raw().len() as f32
    }
}

/// How far a colour is from grey.
fn colorfulness(color: [f32; 3]) -> f32 {
    let highest = color.into_iter().fold(0.0, f32::max);
    let lowest = color.into_iter().fold(255.0, f32::min);
    highest - lowest
}

/// Whether it is close to the colour of the main branch.
fn is_green(color: [f32; 3]) -> bool {
    color[1] > color[0] + 25.0 && color[1] > color[2] + 15.0
}

/// The colour in the middle of the main branch.
fn on_main(stage: &Stage, picture: &Picture, column: f32, cx: &App) -> [f32; 3] {
    let [x, y] = stage.place([column * 104.0, 0.0], cx);
    picture.at(x, y)
}

/// The opening screen at some moments, and that the app is there when it is over.
fn opening(stage: &mut Stage, cx: &mut App) -> Result<()> {
    let mut passed = 0;
    for frame in [6, 20, 34, 39, 44, 52, 62, 70, 100, 114, 122] {
        stage.pass(frame - passed, cx)?;
        let picture = stage.picture(&format!("opening_{frame:03}"), cx)?;
        // Drawing it was a frame, too.
        passed = frame + 1;
        let [width, height] = stage.size(cx)?.map(|length| length as f32);
        let row = picture.line([0.0, height * 0.47], [width, height * 0.47]);
        let is_blue = |c: &[f32; 3]| c[2] > 200.0 && c[0] < 100.0;
        let is_red = |c: &[f32; 3]| c[0] > 200.0 && c[2] < 120.0;
        if frame == 6 {
            let bright = row.iter().filter(|c| c[1] > 120.0).count();
            ensure!(bright < 20, "it starts as a dark sky: {bright}");
        }
        if frame == 100 {
            // The logo is smaller in a low window, so these rows are near the points' middles.
            let low = height * 0.47 + 32.0;
            let row = picture.line([0.0, low], [width, low]);
            let high = height * 0.47 - 34.0;
            let top = picture.line([0.0, high], [width, high]);
            ensure!(row.iter().any(is_blue), "the logo's blue point is there");
            ensure!(top.iter().any(is_red), "and its red one");
            let letters = row.iter().filter(|c| c[0] > 200.0 && c[2] > 200.0).count();
            ensure!(letters > 40, "so is the name: {letters}");
        }
    }
    stage.pass(60, cx)?;
    ensure!(!stage.view.read(cx).shows_intro(), "it is over");
    rest(stage, cx)
}

fn rest(stage: &mut Stage, cx: &mut App) -> Result<()> {
    let picture = stage.picture("rest", cx)?;
    let [x, y] = stage.place([11.5 * 104.0, 40.0], cx);
    let ground = picture.at(x, y);
    ensure!(
        ground.iter().all(|part| *part < 110.0),
        "the ground is dark: {ground:?}"
    );
    let line = on_main(stage, &picture, 11.5, cx);
    ensure!(
        line[1] > 200.0 && colorfulness(line) < 20.0,
        "a line is light grey at rest: {line:?}"
    );
    let point = on_main(stage, &picture, 10.0, cx);
    ensure!(
        is_green(point),
        "a point has its branch's colour: {point:?}"
    );
    picture.closeup("closeup_rest", stage.place([10.6 * 104.0, 20.0], cx))?;

    let again = stage.picture("rest", cx)?;
    ensure!(
        picture.difference(&again) == 0.0,
        "the same frame looks the same twice"
    );
    // The start of the history, with short and long names.
    stage.view.update(cx, |view, _| view.motion.go_to(1));
    stage.pass(120, cx)?;
    stage.view.update(cx, |view, _| view.motion.pointer_left());
    stage.pass(120, cx)?;
    stage.picture("names", cx)?;
    // Where the mockup goes when this branch is clicked in its sidebar, for comparing.
    stage.view.update(cx, |view, _| view.motion.go_to(5));
    stage.pass(120, cx)?;
    stage.picture("picked_safe_push", cx)?;
    Ok(())
}

fn branch_light(stage: &mut Stage, cx: &mut App) -> Result<()> {
    stage.point(Some(Target::Branch(0)), cx)?;
    stage.pass(60, cx)?;
    let settled = stage.picture("branch_settled", cx)?;
    settled.closeup("closeup_branch", stage.place([12.0 * 104.0, 0.0], cx))?;
    let line = on_main(stage, &settled, 12.5, cx);
    ensure!(
        is_green(line),
        "the line takes its branch's colour: {line:?}"
    );
    let [x, y] = stage.place([14.0 * 104.0, 112.0], cx);
    let other = settled.at(x, y);
    ensure!(other[1] < 140.0, "other branches step back: {other:?}");

    stage.point(None, cx)?;
    stage.pass(120, cx)?;
    let after = stage.picture("branch_after", cx)?;
    let line = on_main(stage, &after, 12.5, cx);
    ensure!(
        colorfulness(line) < 20.0,
        "the colour fades again: {line:?}"
    );
    Ok(())
}

fn commit_light(stage: &mut Stage, cx: &mut App) -> Result<()> {
    let center = [10.0 * 104.0, 0.0];
    // Just outside the point, between its lines.
    let beside = [center[0] - 15.0, center[1] + 15.0];
    let before = stage.picture("rest", cx)?;
    let [x, y] = stage.place(beside, cx);
    ensure!(!is_green(before.at(x, y)), "a point has no halo at rest");

    stage.point(Some(Target::Commit(START)), cx)?;
    stage.pass(8, cx)?;
    stage.picture("commit_half", cx)?;
    stage.pass(60, cx)?;
    let settled = stage.picture("commit_settled", cx)?;
    settled.closeup("closeup_commit", stage.place(center, cx))?;
    let halo = settled.at(x, y);
    ensure!(is_green(halo), "it gets one when pointed at: {halo:?}");
    Ok(())
}

/// The newest commit, at the end of the branch `safe-push`.
const TIP: usize = 25;

/// The new commit swings out and ends exactly where it was.
fn cradle(stage: &mut Stage, cx: &mut App) -> Result<()> {
    stage.picture("newton_warm_up", cx)?;
    stage.view.update(cx, |view, _| view.motion.hit(TIP, true));
    // Once around, so the view has moved and what follows starts and ends in one place.
    stage.pass(120, cx)?;
    let before = stage.picture("newton_rest", cx)?;
    stage.view.update(cx, |view, _| view.motion.hit(TIP, true));
    stage.pass(4, cx)?;
    stage.picture("newton_ball_comes", cx)?;
    stage.pass(14, cx)?;
    let place = stage.view.read(cx).motion.tree.position(TIP);
    let moves = stage.view.read(cx).motion.newton.moves();
    let by = moves.of(TIP);
    ensure!(by[0] > 60.0, "it swings out: {by:?}");
    let out = stage.picture("newton_swing", cx)?;
    ensure!(out.difference(&before) > 0.0, "and is drawn there");
    ensure!(moves.ball.is_some(), "the ball rests against the branch");
    stage.pass(120, cx)?;
    let after = stage.picture("newton_after", cx)?;
    ensure!(after.difference(&before) == 0.0, "all is back in place");
    ensure!(stage.view.read(cx).motion.tree.position(TIP) == place);
    Ok(())
}

fn refused(stage: &mut Stage, cx: &mut App) -> Result<()> {
    stage.picture("newton_warm_up", cx)?;
    stage.view.update(cx, |view, _| view.motion.hit(TIP, false));
    stage.pass(17, cx)?;
    stage.picture("newton_refused", cx)?;
    let moves = stage.view.read(cx).motion.newton.moves();
    ensure!(moves.commits.is_empty() && moves.ball.is_some());
    Ok(())
}

fn pulled(stage: &mut Stage, cx: &mut App) -> Result<()> {
    let before = stage.picture("newton_rest_2", cx)?;
    let [x, y] = stage.view.read(cx).motion.window_position(START);
    stage.view.update(cx, |view, _| {
        view.motion.pressed([x, y]);
        view.motion.pointer_moved([x - 30.0, y + 170.0]);
    });
    stage.pass(60, cx)?;
    let held = stage.picture("newton_pulled", cx)?;
    ensure!(held.difference(&before) > 0.0, "the branch stretches");
    stage.view.update(cx, |view, _| {
        view.motion.released();
        view.motion.pointer_left();
    });
    stage.pass(8, cx)?;
    stage.picture("newton_let_go", cx)?;
    stage.pass(150, cx)?;
    let after = stage.picture("newton_back", cx)?;
    ensure!(after.difference(&before) == 0.0, "and goes back");
    Ok(())
}

fn speaker(stage: &mut Stage, cx: &mut App) -> Result<()> {
    let off = stage.picture("sound_off", cx)?;
    let button = [WIDTH - 44.0, 42.0];
    off.closeup("closeup_sound_off", button)?;
    stage.view.update(cx, |view, cx| view.toggle_sound(cx));
    ensure!(stage.view.read(cx).sound_on);
    stage
        .picture("sound_on", cx)?
        .closeup("closeup_sound_on", button)?;
    Ok(())
}

fn reduced_motion(stage: &mut Stage, cx: &mut App) -> Result<()> {
    stage.view.update(cx, |view, _| view.motion.calm = true);
    stage.point(Some(Target::Branch(0)), cx)?;
    let picture = stage.picture("reduced_motion", cx)?;
    let line = on_main(stage, &picture, 12.5, cx);
    ensure!(is_green(line), "the colour shows at once: {line:?}");
    Ok(())
}

/// How much neighbouring pixels differ: high for sharp dots, low when blurred.
fn sharpness(line: &[[f32; 3]]) -> f32 {
    let steps = line.windows(2).map(|pair| (pair[0][1] - pair[1][1]).abs());
    steps.fold(0.0, f32::max)
}

fn panel_blurs_and_bends(stage: &mut Stage, cx: &mut App) -> Result<()> {
    let picture = stage.picture("panels", cx)?;
    // A stretch of ground low in the sidebar, and one beside it.
    let mut inside = 0.0f32;
    let mut outside = 0.0f32;
    for step in 0..30 {
        let y = 540.0 + step as f32;
        inside = inside.max(sharpness(&picture.line([60.0, y], [200.0, y])));
        outside = outside.max(sharpness(&picture.line([300.0, y], [440.0, y])));
    }
    ensure!(outside > 25.0, "the ground has sharp dots: {outside}");
    ensure!(
        inside < outside / 2.0,
        "the panel blurs them: {inside} against {outside}"
    );
    let rim = picture.at(120.0, 14.5)[1] - picture.at(120.0, 24.0)[1];
    ensure!(rim > 25.0, "the top edge catches light: {rim}");
    Ok(())
}

fn long_history(stage: &mut Stage, cx: &mut App) -> Result<()> {
    let end = stage.picture("long_history", cx)?;
    let [x, y] = stage.place(
        [
            stage.view.read(cx).motion.tree.last_column() as f32 * 104.0,
            0.0,
        ],
        cx,
    );
    ensure!(
        end.at(x, y)[1] > 50.0,
        "the newest commit is where it should be"
    );
    stage.view.update(cx, |view, _| {
        for _ in 0..10 {
            view.motion.zoom_step(1.0 / 1.3);
        }
    });
    stage.pass(120, cx)?;
    stage.picture("long_history_small", cx)?;
    Ok(())
}

fn diff(stage: &mut Stage, cx: &mut App) -> Result<()> {
    stage.view.update(cx, |view, _| view.open_commit_at(START));
    stage.pass(60, cx)?;
    let picture = stage.picture("diff", cx)?;
    // Just inside the right end of the lines, clear of their text.
    let [width, height] = stage.size(cx)?.map(|length| length as f32);
    picture.closeup("closeup_text", [width - 290.0, height * 0.66])?;
    let row = picture.line([width - 36.0, height * 0.5], [width - 36.0, height - 40.0]);
    let green = row.iter().any(|c| c[1] > c[0] + 15.0 && c[1] > c[2] + 10.0);
    ensure!(green, "added lines are green");
    Ok(())
}
