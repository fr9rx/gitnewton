//! How the branch tree moves: gliding, dragging, zooming, the hover box and the light.
//!
//! No GPUI here. The view passes in the pointer and the time, and reads back where
//! everything is. The numbers come from `mockups/index.html`.

use std::sync::Arc;

use gitnewton_core::tree::{COLUMN, ROW, Tree};
use gitnewton_glass::{BranchLight, DiscLight, TreeLight, TreeView};

pub const TIP_WIDTH: f64 = 324.0;
pub const TIP_HEIGHT: f64 = 158.0;
/// The sidebar and the gaps around it.
pub const LEFT: f64 = 254.0;
/// The toolbar's size; it sits 14 from the top right corner.
pub const BAR_WIDTH: f64 = 250.0;
pub const BAR_HEIGHT: f64 = 56.0;

const MIN_ZOOM: f64 = 0.35;
const MAX_ZOOM: f64 = 2.0;
const DISC_HIT: f64 = 27.5;
const LINE_HIT: f64 = 15.0;
/// How long the box waits before it closes, so crossing a gap doesn't make it flicker.
const HIDE_DELAY: f32 = 0.13;
const LIGHT_SPREADS: f32 = 0.4;
const LIGHT_FADES: f32 = 0.25;
/// Light that has run its course reaches everywhere.
const EVERYWHERE: f32 = 1e9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Commit(usize),
    Branch(usize),
}

/// What the hover box points at, in tree units.
#[derive(Clone, Copy, Debug)]
struct Anchor {
    x: f64,
    y: f64,
    radius: f64,
}

#[derive(Clone, Copy, Debug, Default)]
struct Spring {
    at: f64,
    speed: f64,
}

impl Spring {
    fn step(&mut self, goal: f64, dt: f64, pull: f64, drag: f64) {
        self.speed += ((goal - self.at) * pull - self.speed * drag) * dt;
        self.at += self.speed * dt;
    }

    fn rest(&mut self, at: f64) {
        *self = Self { at, speed: 0.0 };
    }
}

/// The hover box as it is right now, in window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tip {
    pub target: Target,
    pub x: f64,
    pub y: f64,
    pub scale: f64,
    /// The point it grows out of.
    pub from: [f64; 2],
    /// 0 to 1, for the text after a change of target.
    pub text: f32,
}

/// The place a branch's name takes up, in tree units.
#[derive(Clone, Copy, Debug)]
pub struct NameBox {
    pub branch: usize,
    pub low: [f64; 2],
    pub high: [f64; 2],
}

#[derive(Clone, Copy, Debug)]
struct Press {
    pointer: [f64; 2],
    view: TreeView,
    on: Option<Target>,
    dragging: bool,
}

/// What a click on the tree asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    Open(usize),
    Close,
    Nothing,
}

#[derive(Clone, Copy, Debug, Default)]
struct BranchGlow {
    light: BranchLight,
    /// 0 to 1: how far the light is through its run.
    run: f32,
}

#[derive(Clone, Copy, Debug)]
struct DiscGlow {
    light: DiscLight,
    run: f32,
}

pub struct Motion {
    pub tree: Arc<Tree>,
    /// Windows' reduced-motion setting.
    pub calm: bool,
    /// Width covered by the open details on the right.
    pub covered: f64,
    /// Where the branch names are, once the view has measured them.
    pub names: Vec<NameBox>,
    view: TreeView,
    goal: TreeView,
    size: Option<[f64; 2]>,
    pointer: Option<[f64; 2]>,
    /// The pointer is on a commit, whether or not its box is open.
    on_commit: bool,
    glide: f64,
    press: Option<Press>,

    target: Option<Target>,
    /// Stays set while the box closes.
    shown: Option<Target>,
    anchor: Option<Anchor>,
    hide_in: Option<f32>,
    tip: [Spring; 3],
    text: f32,

    dim: f32,
    branches: [BranchGlow; 2],
    discs: Vec<DiscGlow>,
}

impl Motion {
    pub fn new(tree: Arc<Tree>) -> Self {
        let start = TreeView {
            x: 0.0,
            y: 0.0,
            zoom: 1.0,
        };
        Self {
            tree,
            calm: false,
            covered: 0.0,
            names: Vec::new(),
            view: start,
            goal: start,
            size: None,
            pointer: None,
            on_commit: false,
            glide: 0.0,
            press: None,
            target: None,
            shown: None,
            anchor: None,
            hide_in: None,
            tip: Default::default(),
            text: 1.0,
            dim: 0.0,
            branches: Default::default(),
            discs: Vec::new(),
        }
    }

    pub fn view(&self) -> TreeView {
        self.view
    }

    /// The zoom the view is heading for.
    pub fn goal_zoom(&self) -> f64 {
        self.goal.zoom
    }

    pub fn target(&self) -> Option<Target> {
        self.target
    }

    pub fn dragging(&self) -> bool {
        self.press.is_some_and(|press| press.dragging)
    }

    pub fn resize(&mut self, width: f64, height: f64) {
        let old_middle = self.size.map(|_| self.middle());
        self.size = Some([width, height]);
        if let Some(old) = old_middle {
            let new = self.middle();
            for view in [&mut self.view, &mut self.goal] {
                view.x += new[0] - old[0];
                view.y += new[1] - old[1];
            }
        } else {
            // Open on the newest commits.
            let (low, high) = self.tree.rows();
            let rows = (high - low).max(4) as f64;
            let zoom = ((height - 150.0) / (rows * ROW as f64 + 140.0)).clamp(0.8, 1.1);
            self.goal = TreeView {
                x: width - 170.0 - self.end() * zoom,
                y: height / 2.0 + 10.0,
                zoom,
            };
            self.view = self.goal;
        }
    }

    fn size(&self) -> [f64; 2] {
        self.size.unwrap_or([1.0, 1.0])
    }

    fn middle(&self) -> [f64; 2] {
        let [width, height] = self.size();
        [(LEFT + width) / 2.0, height / 2.0]
    }

    /// The tree position of the last commit.
    fn end(&self) -> f64 {
        self.tree.last_column() as f64 * COLUMN as f64
    }

    fn position(&self, commit: usize) -> [f64; 2] {
        self.tree.position(commit).map(f64::from)
    }

    fn to_tree(&self, at: [f64; 2]) -> [f64; 2] {
        [
            (at[0] - self.view.x) / self.view.zoom,
            (at[1] - self.view.y) / self.view.zoom,
        ]
    }

    // ---- input

    pub fn pointer_moved(&mut self, at: [f64; 2]) {
        if let Some(press) = &mut self.press {
            let moved = [at[0] - press.pointer[0], at[1] - press.pointer[1]];
            if !press.dragging && moved[0].hypot(moved[1]) > 5.0 {
                press.dragging = true;
                self.hide_in = Some(0.0);
            }
            let press = *press;
            if press.dragging {
                self.goal.x = press.view.x + moved[0];
                self.goal.y = press.view.y + moved[1];
            }
            return;
        }
        self.pointer = Some(at);
        self.point_at(at);
    }

    pub fn pointer_left(&mut self) {
        self.pointer = None;
        self.on_commit = false;
        if !self.dragging() {
            self.hide_soon();
        }
    }

    pub fn pressed(&mut self, at: [f64; 2]) {
        self.goal = self.view;
        self.glide = 0.0;
        self.press = Some(Press {
            pointer: at,
            view: self.view,
            on: self.hit(self.to_tree(at)),
            dragging: false,
        });
    }

    pub fn released(&mut self) -> Click {
        match self.press.take() {
            Some(press) if !press.dragging => match press.on {
                Some(Target::Commit(commit)) => {
                    self.hide_in = Some(0.0);
                    Click::Open(commit)
                }
                Some(Target::Branch(_)) => Click::Nothing,
                None => Click::Close,
            },
            _ => Click::Nothing,
        }
    }

    pub fn wheel(&mut self, at: [f64; 2], pixels_down: f64) {
        self.zoom_by((-pixels_down * 0.0014).exp(), at);
    }

    pub fn zoom_step(&mut self, factor: f64) {
        self.zoom_by(factor, self.middle());
    }

    fn zoom_by(&mut self, factor: f64, at: [f64; 2]) {
        let zoom = (self.goal.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        let ratio = zoom / self.goal.zoom;
        self.goal.x = at[0] - (at[0] - self.goal.x) * ratio;
        self.goal.y = at[1] - (at[1] - self.goal.y) * ratio;
        self.goal.zoom = zoom;
    }

    pub fn fit(&mut self) {
        let [width, height] = self.size();
        let (low, high) = self.tree.rows();
        let rows = (high - low) as f64 * ROW as f64;
        self.goal.zoom = ((width - LEFT - 90.0) / (self.end() + 150.0))
            .min((height - 190.0) / (rows + 110.0))
            .clamp(MIN_ZOOM, MAX_ZOOM);
        self.center([
            self.end() / 2.0 + 40.0,
            (low + high) as f64 / 2.0 * ROW as f64,
        ]);
    }

    fn center(&mut self, at: [f64; 2]) {
        let middle = self.middle();
        self.goal.x = middle[0] - at[0] * self.goal.zoom;
        self.goal.y = middle[1] - at[1] * self.goal.zoom;
    }

    /// Moves to a branch that was picked in the sidebar and shows its box.
    pub fn go_to(&mut self, branch: usize) {
        let tree = self.tree.clone();
        let mut commits = tree.commits_of(branch);
        let Some(first) = commits.next() else { return };
        let last = commits.next_back().unwrap_or(first);
        let (first, last) = (self.position(first), self.position(last));
        let x = (first[0] + last[0]) / 2.0;
        self.goal.zoom = self.goal.zoom.max(0.9);
        self.center([x, first[1]]);
        self.show(Target::Branch(branch), [x + COLUMN as f64 / 4.0, first[1]]);
    }

    /// Shows a commit's box without a pointer.
    pub fn show_commit(&mut self, commit: usize) {
        self.show(Target::Commit(commit), self.position(commit));
    }

    // ---- pointing

    /// The commit or branch at a position in the tree.
    fn hit(&self, at: [f64; 2]) -> Option<Target> {
        let column = |x: f64| (x / COLUMN as f64).clamp(0.0, u32::MAX as f64) as u32;
        let near = self
            .tree
            .commits_between(column(at[0] - DISC_HIT), column(at[0] + DISC_HIT) + 1);
        for commit in near {
            let center = self.position(commit);
            if (at[0] - center[0]).hypot(at[1] - center[1]) <= DISC_HIT {
                return Some(Target::Commit(commit));
            }
        }
        let within = |name: &&NameBox| {
            (0..2).all(|axis| (name.low[axis]..=name.high[axis]).contains(&at[axis]))
        };
        if let Some(name) = self.names.iter().find(within) {
            return Some(Target::Branch(name.branch));
        }
        let (branch, _, away) = self.nearest_piece(at, None)?;
        (away <= LINE_HIT).then_some(Target::Branch(branch))
    }

    /// The branch line nearest to a position, the nearest point on it and the distance.
    fn nearest_piece(&self, at: [f64; 2], only: Option<usize>) -> Option<(usize, [f64; 2], f64)> {
        let mut best: Option<(usize, [f64; 2], f64)> = None;
        for piece in &self.tree.pieces {
            if only.is_some_and(|branch| branch != piece.branch as usize) {
                continue;
            }
            let (a, b) = (piece.from.map(f64::from), piece.to.map(f64::from));
            // Lines run to the right, which rules most of them out at once.
            let limit = best.map_or(f64::MAX, |(_, _, away)| away);
            if a[0] - at[0] > limit || at[0] - b[0] > limit {
                continue;
            }
            let along = [b[0] - a[0], b[1] - a[1]];
            let length = along[0] * along[0] + along[1] * along[1];
            let t = ((at[0] - a[0]) * along[0] + (at[1] - a[1]) * along[1]) / length.max(1e-9);
            let t = t.clamp(0.0, 1.0);
            let point = [a[0] + along[0] * t, a[1] + along[1] * t];
            let away = (at[0] - point[0]).hypot(at[1] - point[1]);
            if away < limit {
                best = Some((piece.branch as usize, point, away));
            }
        }
        best
    }

    fn point_at(&mut self, at: [f64; 2]) {
        let at = self.to_tree(at);
        let hit = self.hit(at);
        self.on_commit = matches!(hit, Some(Target::Commit(_)));
        match hit {
            Some(target) => self.show(target, at),
            None => self.hide_soon(),
        }
    }

    fn show(&mut self, target: Target, at: [f64; 2]) {
        self.hide_in = None;
        self.anchor = Some(match target {
            Target::Commit(commit) => {
                let [x, y] = self.position(commit);
                Anchor { x, y, radius: 32.0 }
            }
            Target::Branch(_) => Anchor {
                x: at[0],
                y: at[1],
                radius: 16.0,
            },
        });
        if self.target == Some(target) {
            return;
        }
        self.target = Some(target);
        if self.shown != Some(target) {
            self.shown = Some(target);
            self.text = 0.0;
        }
        match target {
            Target::Branch(branch) => self.light_branch(branch, at),
            Target::Commit(commit) => self.light_disc(commit, at),
        }
    }

    fn hide_soon(&mut self) {
        if self.target.is_some() && self.hide_in.is_none() {
            self.hide_in = Some(HIDE_DELAY);
        }
    }

    fn light_branch(&mut self, branch: usize, at: [f64; 2]) {
        let id = Some(branch as u32);
        if self.branches[1].light.branch == id {
            self.branches.swap(0, 1);
        }
        if self.branches[0].light.branch == id {
            // Still fading: carry on from here.
            if self.branches[0].light.strength > 0.0 {
                return;
            }
        } else if self.branches[0].light.branch.is_some() {
            self.branches[1] = self.branches[0];
        }
        let entry = self
            .nearest_piece(at, Some(branch))
            .map_or(at, |(_, point, _)| point);
        let lit = if self.branches[0].light.branch == id {
            self.branches[0].light.lit
        } else {
            0.0
        };
        self.branches[0] = BranchGlow {
            light: BranchLight {
                branch: id,
                lit,
                entry: entry.map(|value| value as f32),
                ..Default::default()
            },
            run: 0.0,
        };
    }

    fn light_disc(&mut self, commit: usize, at: [f64; 2]) {
        if let Some(glow) = self.discs.iter_mut().find(|glow| glow.light.disc == commit) {
            if glow.light.strength <= 0.0 {
                glow.run = 0.0;
            }
            return;
        }
        let center = self.position(commit);
        let way = [at[0] - center[0], at[1] - center[1]];
        let length = way[0].hypot(way[1]);
        // From the upper left, like the lamp, when the pointer is on the center.
        let entry = if length > 1.0 {
            [(way[0] / length) as f32, (way[1] / length) as f32]
        } else {
            [-0.503, -0.864]
        };
        self.discs.push(DiscGlow {
            light: DiscLight {
                disc: commit,
                entry,
                ..Default::default()
            },
            run: 0.0,
        });
    }

    // ---- time

    /// Moves everything on by `dt` seconds. Returns whether another frame is needed.
    pub fn tick(&mut self, dt: f32) -> bool {
        let dt = dt.clamp(0.0, 0.032);
        let mut busy = self.travel(dt as f64);
        if let Some(left) = &mut self.hide_in {
            *left -= dt;
            busy = true;
            if *left <= 0.0 {
                self.hide_in = None;
                self.target = None;
            }
        }
        busy |= self.tick_lights(dt);
        busy |= self.tick_view(dt as f64);
        busy |= self.tick_tip(dt);
        busy
    }

    /// Near the left or right side the view glides, faster the closer the pointer is.
    fn travel(&mut self, dt: f64) -> bool {
        let right = self.size()[0] - self.covered;
        let zone = (right - LEFT) * 0.24;
        let mut push = 0.0;
        if let Some([x, _]) = self.pointer
            && self.press.is_none()
            && !self.calm
            && zone > 0.0
        {
            if x < LEFT + zone {
                push = (LEFT + zone - x) / zone;
            } else if x > right - zone {
                push = (right - zone - x) / zone;
            }
        }
        // Too gentle a push would move less than can be seen and redraw forever.
        let push = if push.abs() < 0.05 {
            0.0
        } else {
            push.clamp(-1.0, 1.0)
        };
        if self.on_commit {
            self.glide = 0.0;
            return false;
        }
        self.glide += (push * push.abs() * 1000.0 - self.glide) * (1.0 - (-dt * 7.0).exp());
        if self.glide.abs() < 1.0 && push == 0.0 {
            self.glide = 0.0;
            return false;
        }
        // Keep one end of the history from passing the middle.
        let middle = (LEFT + right) / 2.0;
        let lowest = (middle - self.end() * self.goal.zoom).min(self.goal.x);
        let highest = middle.max(self.goal.x);
        let x = (self.goal.x + self.glide * dt).clamp(lowest, highest);
        let moved = x - self.goal.x;
        if moved.abs() < 0.01 {
            // At an end there is nothing left to do; otherwise the glide is only starting.
            let at_end = x != self.goal.x + self.glide * dt;
            if at_end {
                self.glide = 0.0;
            }
            return push != 0.0 && !at_end;
        }
        self.goal.x += moved;
        self.view.x += moved;
        if let Some(pointer) = self.pointer {
            self.point_at(pointer);
        }
        true
    }

    fn tick_lights(&mut self, dt: f32) -> bool {
        let on_branch = match self.target {
            Some(Target::Branch(branch)) => Some(branch as u32),
            _ => None,
        };
        let on_commit = match self.target {
            Some(Target::Commit(commit)) => Some(commit),
            _ => None,
        };
        let calm = self.calm;
        let mut busy = ease(&mut self.dim, on_branch.is_some(), dt, calm);

        for glow in &mut self.branches {
            let on = glow.light.branch.is_some() && glow.light.branch == on_branch;
            busy |= ease(&mut glow.light.lit, on, dt, calm);
            busy |= run_light(&mut glow.run, &mut glow.light.strength, on, dt, calm);
            let eased = 1.0 - (1.0 - glow.run).powf(1.4);
            // To the further side of the window, with room for a branch's curves and the
            // soft front of the light.
            let [width, _] = self.size.unwrap_or([1.0, 1.0]);
            let entry = glow.light.entry[0] as f64 * self.view.zoom + self.view.x;
            let side = (entry - LEFT).max(width - entry).clamp(0.0, width);
            let reach = (side / self.view.zoom) as f32 + 2.0 * ROW + 70.0;
            glow.light.front = if glow.run >= 1.0 {
                EVERYWHERE
            } else {
                eased * reach
            };
            glow.light.pulse = (1.0 - glow.run) * glow.light.strength;
            if !on && glow.light.strength <= 0.0 && glow.light.lit <= 0.0 {
                glow.light.branch = None;
            }
        }
        for glow in &mut self.discs {
            let on = Some(glow.light.disc) == on_commit;
            busy |= ease(&mut glow.light.up, on, dt, calm);
            busy |= run_light(&mut glow.run, &mut glow.light.strength, on, dt, calm);
            glow.light.front = 1.0 - (1.0 - glow.run).powi(2);
        }
        self.discs.retain(|glow| {
            Some(glow.light.disc) == on_commit || glow.light.up > 0.0 || glow.light.strength > 0.0
        });
        busy
    }

    fn tick_view(&mut self, dt: f64) -> bool {
        let share = if self.calm || self.dragging() {
            1.0
        } else {
            1.0 - (-dt * 16.0).exp()
        };
        let mut busy = false;
        for (at, goal, close) in [
            (&mut self.view.x, self.goal.x, 0.05),
            (&mut self.view.y, self.goal.y, 0.05),
            (&mut self.view.zoom, self.goal.zoom, 0.0005),
        ] {
            *at += (goal - *at) * share;
            if (goal - *at).abs() > close {
                busy = true;
            } else {
                *at = goal;
            }
        }
        busy
    }

    fn tick_tip(&mut self, dt: f32) -> bool {
        let Some(anchor) = self.anchor else {
            return false;
        };
        let open = if self.target.is_some() { 1.0 } else { 0.0 };
        let place = self.place(anchor);
        let mut busy = false;
        if self.text < 1.0 {
            self.text = if self.calm {
                1.0
            } else {
                (self.text + dt / 0.16).min(1.0)
            };
            busy = true;
        }
        let [x, y, scale] = &mut self.tip;
        if self.calm {
            x.rest(place[0]);
            y.rest(place[1]);
            scale.rest(open);
        } else {
            if scale.at < 0.03 && open > 0.0 {
                x.rest(place[0]);
                y.rest(place[1]);
            }
            let step = dt as f64 / 4.0;
            let (pull, drag) = if open > 0.0 {
                (330.0, 25.0)
            } else {
                (480.0, 42.0)
            };
            for _ in 0..4 {
                x.step(place[0], step, 300.0, 30.0);
                y.step(place[1], step, 300.0, 30.0);
                scale.step(open, step, pull, drag);
            }
        }
        if (scale.at - open).abs() + scale.speed.abs() > 0.004
            || (x.at - place[0]).abs() + (y.at - place[1]).abs() > 0.2
        {
            busy = true;
        } else {
            x.rest(place[0]);
            y.rest(place[1]);
            scale.rest(open);
        }
        busy
    }

    /// Where the box belongs: above its point if there is room, never over the point or
    /// the toolbar, and inside the window.
    fn place(&self, anchor: Anchor) -> [f64; 2] {
        let [width, height] = self.size();
        let x = anchor.x * self.view.zoom + self.view.x;
        let y = anchor.y * self.view.zoom + self.view.y;
        let gap = anchor.radius * self.view.zoom + 12.0;
        let left = (x - TIP_WIDTH / 2.0)
            .min(width - TIP_WIDTH - 12.0)
            .max(LEFT + 8.0);
        let beside_bar = left + TIP_WIDTH <= width - 14.0 - BAR_WIDTH - 8.0;
        let highest = if beside_bar {
            12.0
        } else {
            14.0 + BAR_HEIGHT + 8.0
        };
        let lowest = height - TIP_HEIGHT - 12.0;
        let (above, below) = (y - gap - TIP_HEIGHT, y + gap);
        let top = if above >= highest {
            above
        } else if below <= lowest || y < height / 2.0 {
            below.min(lowest)
        } else {
            // In a low window with a large zoom, closer to the point than usual.
            highest
        };
        [left, top]
    }

    pub fn tip(&self) -> Option<Tip> {
        let (target, anchor) = (self.shown?, self.anchor?);
        let [x, y, scale] = self.tip;
        (scale.at > 0.01).then_some(Tip {
            target,
            x: x.at,
            y: y.at,
            scale: scale.at,
            from: [
                anchor.x * self.view.zoom + self.view.x,
                anchor.y * self.view.zoom + self.view.y,
            ],
            text: self.text,
        })
    }

    pub fn light(&self) -> TreeLight {
        TreeLight {
            dim: self.dim,
            branches: self.branches.map(|glow| glow.light),
            discs: self.discs.iter().map(|glow| glow.light).collect(),
        }
    }

    /// How visible a branch's name is while another one is pointed at.
    pub fn name_opacity(&self, branch: usize) -> f32 {
        let lit = self
            .branches
            .iter()
            .filter(|glow| glow.light.branch == Some(branch as u32))
            .map(|glow| glow.light.lit)
            .fold(0.0, f32::max);
        1.0 - 0.7 * self.dim * (1.0 - lit)
    }
}

fn ease(value: &mut f32, on: bool, dt: f32, calm: bool) -> bool {
    let goal = if on { 1.0 } else { 0.0 };
    if *value == goal {
        return false;
    }
    *value += (goal - *value) * if calm { 1.0 } else { 1.0 - (-dt * 13.0).exp() };
    if (*value - goal).abs() < 0.004 {
        *value = goal;
    }
    true
}

/// Lets light run while `on` and fade otherwise. With reduced motion it only fades.
fn run_light(run: &mut f32, strength: &mut f32, on: bool, dt: f32, calm: bool) -> bool {
    let before = (*run, *strength);
    if calm {
        *run = 1.0;
        let change = dt / LIGHT_FADES;
        *strength = (*strength + if on { change } else { -change }).clamp(0.0, 1.0);
    } else if on {
        *run = (*run + dt / LIGHT_SPREADS).min(1.0);
        *strength = (*strength + dt / 0.08).min(1.0);
    } else {
        *strength = (*strength - dt / LIGHT_FADES).max(0.0);
    }
    before != (*run, *strength)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitnewton_core::sample;

    const FRAME: f32 = 1.0 / 60.0;

    fn motion() -> Motion {
        let mut motion = Motion::new(Arc::new(sample::mockup()));
        motion.resize(1400.0, 860.0);
        motion
    }

    fn settle(motion: &mut Motion) -> usize {
        (1..2_000)
            .find(|_| !motion.tick(FRAME))
            .expect("still moving after 2,000 frames")
    }

    fn window_position(motion: &Motion, commit: usize) -> [f64; 2] {
        let [x, y] = motion.position(commit);
        [
            x * motion.view.zoom + motion.view.x,
            y * motion.view.zoom + motion.view.y,
        ]
    }

    /// Commit 14, "Open the window in under a second", is clear of the gliding zones.
    const COMMIT: usize = 14;

    #[test]
    fn everything_comes_to_rest() {
        let mut motion = motion();
        assert!(!motion.tick(FRAME));
        motion.pointer_moved(window_position(&motion, COMMIT));
        settle(&mut motion);
        motion.pointer_left();
        settle(&mut motion);
        assert!(motion.tip().is_none());
        assert!(motion.discs.is_empty());
    }

    #[test]
    fn the_box_starts_to_show_within_a_tenth_of_a_second() {
        let mut motion = motion();
        motion.pointer_moved(window_position(&motion, COMMIT));
        (0..3).for_each(|_| {
            motion.tick(FRAME);
        });
        assert!(motion.tip().unwrap().scale > 0.05);
    }

    #[test]
    fn the_box_never_closes_while_crossing_a_small_gap() {
        let mut motion = motion();
        motion.pointer_moved(window_position(&motion, COMMIT));
        settle(&mut motion);
        let [x, y] = window_position(&motion, COMMIT);
        motion.pointer_moved([x, y + 60.0]);
        (0..5).for_each(|_| {
            motion.tick(FRAME);
        });
        motion.pointer_moved([x, y]);
        for _ in 0..30 {
            motion.tick(FRAME);
            assert!(motion.tip().unwrap().scale > 0.98);
        }
    }

    #[test]
    fn the_box_stays_in_the_window_and_off_its_point() {
        let mut motion = motion();
        for zoom in [0.5, 1.0, 1.8] {
            motion.goal.zoom = zoom;
            motion.fit();
            settle(&mut motion);
            for commit in 0..motion.tree.commits.len() {
                motion.show_commit(commit);
                settle(&mut motion);
                let [x, y] = window_position(&motion, commit);
                let tip = motion.tip().unwrap();
                assert!(tip.x >= LEFT && tip.x + TIP_WIDTH <= 1400.0);
                assert!(tip.y > 0.0 && tip.y + TIP_HEIGHT <= 860.0);
                assert!(
                    y < tip.y || y > tip.y + TIP_HEIGHT,
                    "covers {commit} at {x}, {y}"
                );
            }
        }
    }

    #[test]
    fn gliding_stops_at_the_ends_on_commits_and_with_reduced_motion() {
        let mut motion = motion();
        motion.pointer_moved([LEFT + 5.0, 700.0]);
        settle(&mut motion);
        let middle = motion.middle()[0];
        assert!(
            (motion.view.x - middle).abs() < 1.0,
            "the oldest commit ends in the middle"
        );

        let mut calm = self::motion();
        calm.calm = true;
        let before = calm.view();
        calm.pointer_moved([LEFT + 5.0, 700.0]);
        settle(&mut calm);
        assert_eq!(calm.view(), before);

        let mut held = self::motion();
        // The last commit lies in the right-hand zone.
        held.view.x -= 40.0;
        held.goal = held.view;
        held.pointer_moved(window_position(&held, 25));
        assert_eq!(held.target(), Some(Target::Commit(25)));
        let before = held.view().x;
        settle(&mut held);
        assert_eq!(held.view().x, before);
    }

    #[test]
    fn a_low_window_still_holds_the_box() {
        for zoom in [0.8, 1.0, 2.0] {
            for y in (60..470).step_by(7) {
                for x in [300.0, 450.0, 690.0] {
                    let mut motion = Motion::new(Arc::new(sample::mockup()));
                    motion.resize(720.0, 480.0);
                    motion.view = TreeView {
                        x: 0.0,
                        y: 0.0,
                        zoom,
                    };
                    let anchor = Anchor {
                        x: x / zoom,
                        y: y as f64 / zoom,
                        radius: 32.0,
                    };
                    let [_, top] = motion.place(anchor);
                    assert!(
                        top >= 12.0 && top + TIP_HEIGHT <= 480.0,
                        "{zoom} {x} {y}: {top}"
                    );
                    let covers = (top..top + TIP_HEIGHT).contains(&(y as f64));
                    assert!(!covers, "covers its point at {zoom} {x} {y}: {top}");
                }
            }
        }
    }

    #[test]
    fn no_pointer_position_redraws_forever() {
        for x in (LEFT as i32..1400).step_by(1) {
            let mut motion = motion();
            // Empty ground, away from both ends of the history.
            motion.pointer_moved([x as f64, 845.0]);
            let before = motion.view().x;
            let mut last = before;
            let mut still = 0;
            for _ in 0..200 {
                let busy = motion.tick(FRAME);
                let now = motion.view().x;
                still = if busy && now == last { still + 1 } else { 0 };
                last = now;
            }
            assert!(still < 20, "frames without movement at {x}");
        }
    }

    #[test]
    fn a_clicked_commit_stays_closed_and_still() {
        let mut motion = motion();
        // The newest commit of main lies in the right-hand zone.
        let at = window_position(&motion, 23);
        motion.covered = 200.0;
        motion.pointer_moved(at);
        settle(&mut motion);
        let before = motion.view();
        motion.pressed(at);
        assert_eq!(motion.released(), Click::Open(23));
        settle(&mut motion);
        assert!(motion.tip().is_none());
        assert_eq!(motion.view(), before);
    }

    #[test]
    fn a_branch_name_works_like_its_line() {
        let mut motion = motion();
        motion.names = vec![NameBox {
            branch: 5,
            low: [1100.0, 150.0],
            high: [1200.0, 175.0],
        }];
        assert_eq!(motion.hit([1150.0, 160.0]), Some(Target::Branch(5)));
        assert_eq!(motion.hit([1150.0, 200.0]), None);
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let mut motion = motion();
        let at = [800.0, 300.0];
        let before = motion.to_tree(at);
        motion.wheel(at, -300.0);
        settle(&mut motion);
        let after = motion.to_tree(at);
        assert!(motion.view.zoom > 1.0);
        assert!((before[0] - after[0]).abs() < 0.01 && (before[1] - after[1]).abs() < 0.01);
    }

    #[test]
    fn dragging_moves_and_a_plain_click_opens() {
        let mut motion = motion();
        let [x, y] = window_position(&motion, COMMIT);
        motion.pressed([x, y]);
        assert_eq!(motion.released(), Click::Open(COMMIT));
        let before = motion.view();
        motion.pressed([x, y]);
        motion.pointer_moved([x + 50.0, y - 20.0]);
        motion.tick(FRAME);
        assert_eq!(motion.released(), Click::Nothing);
        assert_eq!(
            (motion.view().x, motion.view().y),
            (before.x + 50.0, before.y - 20.0)
        );
        motion.pressed([LEFT + 400.0, 840.0]);
        assert_eq!(motion.released(), Click::Close);
    }

    #[test]
    fn light_spreads_holds_still_and_fades() {
        let mut motion = motion();
        let main = [7.5 * COLUMN as f64, 0.0];
        assert_eq!(motion.hit(main), Some(Target::Branch(0)));
        motion.show(Target::Branch(0), main);
        (0..12).for_each(|_| {
            motion.tick(FRAME);
        });
        let half = motion.light().branches[0];
        assert!(half.front > 0.0 && half.front < EVERYWHERE && half.pulse > 0.0);
        (0..14).for_each(|_| {
            motion.tick(FRAME);
        });
        let full = motion.light().branches[0];
        assert_eq!(
            (full.front, full.strength, full.pulse),
            (EVERYWHERE, 1.0, 0.0)
        );
        settle(&mut motion);
        assert!(
            !motion.tick(FRAME),
            "nothing is redrawn once the light has settled"
        );

        motion.target = None;
        (0..16).for_each(|_| {
            motion.tick(FRAME);
        });
        assert_eq!(motion.light().branches[0].strength, 0.0);
    }

    #[test]
    fn with_reduced_motion_light_fades_in_place() {
        let mut motion = motion();
        motion.calm = true;
        motion.show(Target::Branch(0), [780.0, 0.0]);
        motion.tick(FRAME);
        let light = motion.light().branches[0];
        assert_eq!((light.front, light.pulse), (EVERYWHERE, 0.0));
        assert!(light.strength > 0.0 && light.strength < 1.0);
        assert_eq!(motion.tip().unwrap().scale, 1.0);
    }
}
