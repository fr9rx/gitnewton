//! Plays a fixed sequence of pointer movements and writes down how long frames took.
//! The user's own mouse is ignored while it runs and is never moved.

use std::{fmt::Write as _, path::PathBuf, time::Instant};

use crate::motion::{LEFT, Motion};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    /// Travel along the history, back and forth.
    Glide,
    /// Move across commits and branches in the middle of the window.
    Hover,
    /// Zoom in and out.
    Zoom,
    /// Scroll the long diff.
    Diff,
    /// Play the cradle, then pull a commit and let go, over and over.
    Newton,
    /// The opening screen, from the first frame.
    Intro,
}

impl Scene {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "glide" => Self::Glide,
            "hover" => Self::Hover,
            "zoom" => Self::Zoom,
            "diff" => Self::Diff,
            "newton" => Self::Newton,
            "intro" => Self::Intro,
            _ => return None,
        })
    }
}

pub struct Bench {
    pub scene: Scene,
    seconds: f32,
    report: PathBuf,
    started: Option<Instant>,
    last: Option<Instant>,
    /// Milliseconds between frames.
    intervals: Vec<f32>,
    /// Milliseconds the graphics chip worked on a frame.
    gpu: Vec<f32>,
}

impl Bench {
    pub fn new(scene: Scene, seconds: f32, report: PathBuf) -> Self {
        Self {
            scene,
            seconds,
            report,
            started: None,
            last: None,
            intervals: Vec::new(),
            gpu: Vec::new(),
        }
    }

    /// Records a frame. Returns the time since the start, or nothing when it is over.
    pub fn frame(&mut self) -> Option<f32> {
        // Let the window settle first.
        let warm_up = if self.scene == Scene::Intro { 0.0 } else { 1.5 };
        let now = Instant::now();
        let started = *self.started.get_or_insert(now);
        let time = (now - started).as_secs_f32();
        if let Some(last) = self.last.replace(now)
            && time > warm_up
        {
            self.intervals.push((now - last).as_secs_f32() * 1000.0);
            self.gpu.push(gitnewton_glass::stats().gpu_ms);
        }
        if time < self.seconds + warm_up {
            return Some(time);
        }
        if let Err(error) = std::fs::write(&self.report, self.summary()) {
            eprintln!("could not write {}: {error}", self.report.display());
        }
        None
    }

    fn summary(&self) -> String {
        let stats = gitnewton_glass::stats();
        let total: f32 = self.intervals.iter().sum();
        let mut text = String::new();
        writeln!(text, "scene: {:?}", self.scene).unwrap();
        writeln!(text, "frames: {}", self.intervals.len()).unwrap();
        writeln!(
            text,
            "average fps: {:.1}",
            self.intervals.len() as f32 * 1000.0 / total
        )
        .unwrap();
        for (name, values) in [("interval", &self.intervals), ("gpu", &self.gpu)] {
            let mut sorted = values.clone();
            sorted.sort_by(f32::total_cmp);
            let at = |share: f32| sorted[((sorted.len() - 1) as f32 * share) as usize];
            writeln!(
                text,
                "{name} ms: median {:.2}, 95% {:.2}, 99% {:.2}, longest {:.2}",
                at(0.5),
                at(0.95),
                at(0.99),
                at(1.0)
            )
            .unwrap();
        }
        let missed = self.intervals.iter().filter(|&&ms| ms > 25.0).count();
        writeln!(text, "frames later than 25 ms: {missed}").unwrap();
        writeln!(text, "blur lowered: {}", stats.lowered_quality).unwrap();
        writeln!(
            text,
            "glass textures: {:.1} MB",
            stats.texture_bytes as f32 / 1048576.0
        )
        .unwrap();
        text
    }

    /// Moves the pointer for this moment.
    pub fn play(&self, time: f32, motion: &mut Motion, size: [f64; 2]) {
        let time = time as f64;
        match self.scene {
            Scene::Glide => {
                // Two seconds towards the older side, then two towards the newer one.
                let x = if ((time / 2.0) as u64).is_multiple_of(2) {
                    LEFT + 2.0
                } else {
                    size[0] - 2.0
                };
                let y = size[1] / 2.0 + (time * 3.0).sin() * size[1] * 0.4;
                motion.pointer_moved([x, y]);
            }
            Scene::Hover => {
                let middle = (LEFT + size[0]) / 2.0;
                let x = middle + (time * 1.7).sin() * (size[0] - LEFT) * 0.24;
                let y = size[1] / 2.0 + (time * 2.9).sin() * size[1] * 0.3;
                motion.pointer_moved([x, y]);
            }
            Scene::Zoom => {
                let at = [(LEFT + size[0]) / 2.0, size[1] / 2.0];
                let out = (time as u64).is_multiple_of(2);
                motion.wheel(at, if out { 14.0 } else { -14.0 });
            }
            Scene::Newton => {
                let Some(last) = motion.tree.commits.len().checked_sub(1) else {
                    return;
                };
                let part = time % 3.0;
                if part < 1.0 {
                    if motion.newton.rests() {
                        motion.hit(last, true);
                    }
                } else if part < 1.8 {
                    let [x, y] = motion.window_position(last);
                    if !motion.dragging() {
                        motion.pressed([x, y]);
                    }
                    let turn = part * 7.0;
                    motion.pointer_moved([x - 90.0 * turn.sin().abs(), y + 120.0 * turn.cos()]);
                } else if motion.dragging() {
                    motion.released();
                    motion.pointer_left();
                }
            }
            Scene::Diff | Scene::Intro => {}
        }
    }

    /// The first line to show for this moment, scrolling 60 lines a second and turning
    /// around at the ends.
    pub fn diff_offset(&self, time: f32, height: f32) -> f32 {
        let distance = time * 60.0 * 22.4;
        let lap = distance % (2.0 * height);
        if lap > height {
            2.0 * height - lap
        } else {
            lap
        }
    }
}
