//! Newton's mechanics on the branches: a cradle of commits, and lines that stretch.
//!
//! No GPUI here, and the tree itself never changes. This only says how far each commit is
//! from its place right now, and that is nothing at all once everything is still.

use std::f64::consts::PI;

use gitnewton_core::tree::{COLUMN, Tree};

/// Commits the hit runs along at most.
const CHAIN: usize = 5;
/// How far a commit moves while the hit runs through it.
const NUDGE: f64 = 6.0;
/// How high a full swing ends, as a part of its width.
const RISE: f64 = 0.4;
/// From the middle of the ball to the middle of the commit it touches.
const TOUCH: f64 = 36.0;

/// Neighbours on each side that follow a pulled commit. The next one hardly would.
const FOLLOWERS: usize = 8;
/// A commit can't be pulled further than this.
const REACH: f64 = 150.0;
/// The springs: towards the commit's own place, towards its neighbours, and the drag.
const HOME: f64 = 500.0;
const LINK: f64 = 1000.0;
const DRAG: f64 = 10.0;
/// The springs are worked out in steps this short, so they stay stable.
const STEP: f64 = 1.0 / 240.0;

/// The ball that hits a branch, in tree units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ball {
    pub center: [f32; 2],
    pub opacity: f32,
}

/// What is out of its place right now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Moves {
    /// How far commits are from their places, sorted by commit.
    pub commits: Vec<(usize, [f32; 2])>,
    pub ball: Option<Ball>,
}

impl Moves {
    pub fn of(&self, commit: usize) -> [f32; 2] {
        let found = self
            .commits
            .binary_search_by_key(&commit, |(index, _)| *index);
        found.map_or([0.0; 2], |at| self.commits[at].1)
    }
}

#[derive(Clone, Copy, Debug)]
enum Phase {
    /// The ball swings in.
    Fall,
    /// The hit runs along the commits.
    Run { back: bool },
    /// The last commit swings out and back, this far.
    Tip(f64),
    /// The ball does.
    Ball(f64),
}

/// A phase, how long it takes, and how loud the hit at its end is.
type Beat = (Phase, f64, f32);

const WENT_THROUGH: &[Beat] = &[
    (Phase::Fall, 0.14, 1.0),
    (Phase::Run { back: false }, 0.06, 0.0),
    (Phase::Tip(1.0), 0.26, 0.5),
    (Phase::Run { back: true }, 0.05, 0.0),
    (Phase::Ball(0.4), 0.18, 0.25),
    (Phase::Run { back: false }, 0.05, 0.0),
    (Phase::Tip(0.18), 0.13, 0.12),
];

const BOUNCED: &[Beat] = &[
    (Phase::Fall, 0.14, 1.0),
    (Phase::Ball(0.7), 0.26, 0.5),
    (Phase::Ball(0.2), 0.16, 0.0),
];

struct Cradle {
    beats: &'static [Beat],
    beat: usize,
    /// Time since the beat started.
    time: f64,
    /// The commits the hit runs along, oldest first.
    chain: Vec<usize>,
    /// Where the ball touches the first of them.
    touch: [f64; 2],
}

#[derive(Clone, Copy, Debug, Default)]
struct Knot {
    at: [f64; 2],
    speed: [f64; 2],
}

/// A stretch of a branch around a commit that is, or was, pulled.
struct Band {
    commits: Vec<usize>,
    knots: Vec<Knot>,
    /// Which one is held.
    held: usize,
    /// Where it is held, or none after letting go.
    goal: Option<[f64; 2]>,
}

#[derive(Default)]
pub struct Newton {
    cradle: Option<Cradle>,
    band: Option<Band>,
    hits: Vec<f32>,
}

impl Newton {
    /// Plays the cradle on a commit: it swings out, or the ball bounces off.
    pub fn hit(&mut self, tree: &Tree, commit: usize, goes_through: bool) {
        let branch = tree.commits[commit].branch;
        let mut chain: Vec<usize> = tree
            .commits_of(branch)
            .rev()
            .skip_while(|&index| index > commit)
            .take(CHAIN)
            .collect();
        chain.reverse();
        let [x, y] = tree.position(chain[0]).map(f64::from);
        self.cradle = Some(Cradle {
            beats: if goes_through { WENT_THROUGH } else { BOUNCED },
            beat: 0,
            time: 0.0,
            chain,
            touch: [x - TOUCH, y],
        });
    }

    /// Takes hold of a commit.
    pub fn grab(&mut self, tree: &Tree, commit: usize) {
        let line: Vec<usize> = tree.commits_of(tree.commits[commit].branch).collect();
        let at = line.partition_point(|&index| index < commit);
        let first = at.saturating_sub(FOLLOWERS);
        let last = (at + FOLLOWERS + 1).min(line.len());
        let commits = line[first..last].to_vec();
        // What still wobbles goes on from where it is.
        let old = self.band.take();
        let knot = |commit: &usize| {
            let old = old.as_ref()?;
            let at = old.commits.iter().position(|other| other == commit)?;
            Some(old.knots[at])
        };
        let knots = commits.iter().map(|c| knot(c).unwrap_or_default());
        self.band = Some(Band {
            knots: knots.collect(),
            commits,
            held: at - first,
            goal: Some([0.0; 2]),
        });
    }

    /// Pulls the commit that is held. `by` is the way the pointer went, in tree units.
    pub fn pull(&mut self, by: [f64; 2]) {
        if let Some(band) = &mut self.band {
            // The further it goes, the harder it gets.
            let share = REACH / (REACH + by[0].hypot(by[1]));
            band.goal = Some(by.map(|way| way * share));
        }
    }

    pub fn let_go(&mut self) {
        if let Some(band) = &mut self.band {
            band.goal = None;
        }
    }

    /// Puts everything back at once.
    pub fn stop(&mut self) {
        *self = Self::default();
    }

    /// Whether everything is in its place.
    pub fn rests(&self) -> bool {
        self.cradle.is_none() && self.band.is_none()
    }

    /// How loud the hits since the last call were.
    pub fn take_hits(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.hits)
    }

    /// Moves everything on by `dt` seconds. Returns whether another frame is needed.
    pub fn tick(&mut self, dt: f64) -> bool {
        let mut busy = false;
        if let Some(cradle) = &mut self.cradle {
            busy = true;
            cradle.time += dt;
            while let Some(&(_, length, loud)) = cradle.beats.get(cradle.beat)
                && cradle.time >= length
            {
                cradle.time -= length;
                cradle.beat += 1;
                if loud > 0.0 {
                    self.hits.push(loud);
                }
            }
            if cradle.beat == cradle.beats.len() {
                self.cradle = None;
            }
        }
        if let Some(band) = &mut self.band {
            busy |= band.tick(dt);
            if band.goal.is_none() && band.is_still() {
                self.band = None;
            }
        }
        busy
    }

    pub fn moves(&self) -> Moves {
        let mut moves = Moves::default();
        if let Some(cradle) = &self.cradle {
            cradle.add_to(&mut moves);
        }
        if let Some(band) = &self.band {
            for (&commit, knot) in band.commits.iter().zip(&band.knots) {
                moves.commits.push((commit, knot.at.map(|way| way as f32)));
            }
        }
        // A commit can be in both.
        moves.commits.sort_by_key(|(commit, _)| *commit);
        moves.commits.dedup_by(|next, kept| {
            let same = next.0 == kept.0;
            if same {
                kept.1 = [kept.1[0] + next.1[0], kept.1[1] + next.1[1]];
            }
            same
        });
        moves
    }
}

/// How far out a swing is after a share of its time: 0, up to 1, and back.
fn swing(share: f64) -> f64 {
    (share * PI).sin()
}

impl Cradle {
    fn add_to(&self, moves: &mut Moves) {
        let Some(&(phase, length, _)) = self.beats.get(self.beat) else {
            return;
        };
        let share = self.time / length;
        // How far the ball is from touching the branch.
        let mut away = 0.0;
        match phase {
            Phase::Fall => away = (share * PI / 2.0).cos(),
            Phase::Ball(far) => away = far * swing(share),
            Phase::Tip(far) => {
                let out = far * swing(share);
                let by = [out, -out * out * RISE].map(|way| (way * COLUMN as f64) as f32);
                moves.commits.push((self.chain[self.chain.len() - 1], by));
            }
            Phase::Run { back } => {
                let count = self.chain.len();
                for (index, &commit) in self.chain.iter().enumerate() {
                    let turn = if back { count - 1 - index } else { index };
                    let own = (share * count as f64 - turn as f64).clamp(0.0, 1.0);
                    let way = if back { -NUDGE } else { NUDGE };
                    moves
                        .commits
                        .push((commit, [(way * swing(own)) as f32, 0.0]));
                }
            }
        }
        let column = COLUMN as f64;
        let opacity = if self.beat == 0 {
            (self.time / 0.05).min(1.0)
        } else if self.beat + 1 == self.beats.len() {
            1.0 - share
        } else {
            1.0
        };
        moves.ball = Some(Ball {
            center: [
                (self.touch[0] - away * column) as f32,
                (self.touch[1] - away * away * RISE * column) as f32,
            ],
            opacity: opacity as f32,
        });
    }
}

impl Band {
    fn tick(&mut self, dt: f64) -> bool {
        let before: Vec<[f64; 2]> = self.knots.iter().map(|knot| knot.at).collect();
        let steps = (dt / STEP).ceil().max(1.0);
        let step = dt / steps;
        for _ in 0..steps as usize {
            if let Some(goal) = self.goal {
                self.knots[self.held] = Knot {
                    at: goal,
                    speed: [0.0; 2],
                };
            }
            let old: Vec<[f64; 2]> = self.knots.iter().map(|knot| knot.at).collect();
            for (index, knot) in self.knots.iter_mut().enumerate() {
                if self.goal.is_some() && index == self.held {
                    continue;
                }
                for axis in 0..2 {
                    let own = old[index][axis];
                    let mut pull = -HOME * own - DRAG * knot.speed[axis];
                    // The ends of a branch are free on one side.
                    for other in [index.checked_sub(1), Some(index + 1)] {
                        if let Some(other) = other.and_then(|other| old.get(other)) {
                            pull += LINK * (other[axis] - own);
                        }
                    }
                    knot.speed[axis] += pull * step;
                    knot.at[axis] += knot.speed[axis] * step;
                }
            }
        }
        // While a commit is held in place, its neighbours come to rest around it.
        self.goal.is_none()
            || self.knots.iter().zip(before).any(|(knot, before)| {
                (0..2).any(|axis| {
                    (knot.at[axis] - before[axis]).abs() > 0.005 || knot.speed[axis].abs() > 0.5
                })
            })
    }

    fn is_still(&self) -> bool {
        self.knots.iter().all(|knot| {
            (0..2).all(|axis| knot.at[axis].abs() < 0.25 && knot.speed[axis].abs() < 5.0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gitnewton_core::sample;

    const FRAME: f64 = 1.0 / 60.0;
    /// On the main branch, with neighbours on both sides.
    const COMMIT: usize = 14;

    /// Plays until everything rests. Returns the frames and all the moves on the way.
    fn play(newton: &mut Newton) -> Vec<Moves> {
        let mut seen = Vec::new();
        while newton.tick(FRAME) {
            seen.push(newton.moves());
            assert!(seen.len() < 1_000, "it never rests");
        }
        assert!(newton.rests());
        assert_eq!(newton.moves(), Moves::default(), "all is exactly in place");
        seen
    }

    fn furthest(seen: &[Moves], commit: usize) -> f32 {
        let ways = seen.iter().map(|moves| moves.of(commit)[0]);
        ways.fold(0.0, f32::max)
    }

    #[test]
    fn a_hit_goes_through_and_swings_the_last_commit_out() {
        let tree = sample::mockup();
        let mut newton = Newton::default();
        newton.hit(&tree, COMMIT, true);
        let seen = play(&mut newton);
        assert!(seen.len() < 60, "under a second: {} frames", seen.len());
        let out = furthest(&seen, COMMIT);
        assert!((90.0..=COLUMN).contains(&out), "about one column: {out}");
        let parent = tree.commits_of(tree.commits[COMMIT].branch);
        let parent = parent.take_while(|&index| index < COMMIT).last().unwrap();
        assert!(furthest(&seen, parent) <= NUDGE as f32);
        let hits = newton.take_hits();
        assert_eq!(hits.len(), 4);
        assert!(hits.is_sorted_by(|a, b| a > b), "each one softer: {hits:?}");
        assert!(newton.take_hits().is_empty());
    }

    /// The commit the ball touches when `COMMIT` is hit.
    fn x_start(tree: &Tree) -> usize {
        let line = tree.commits_of(tree.commits[COMMIT].branch).rev();
        let line = line.skip_while(|&index| index > COMMIT);
        line.take(CHAIN).last().unwrap()
    }

    #[test]
    fn a_refused_hit_moves_only_the_ball() {
        let tree = sample::mockup();
        let mut newton = Newton::default();
        newton.hit(&tree, COMMIT, false);
        let seen = play(&mut newton);
        assert!(seen.iter().all(|moves| moves.commits.is_empty()));
        // It comes in, touches, and is further away again later.
        let x: Vec<f32> = seen
            .iter()
            .filter_map(|moves| moves.ball)
            .map(|ball| ball.center[0])
            .collect();
        let touch = (tree.position(x_start(&tree))[0] as f64 - TOUCH) as f32;
        let when = x.iter().position(|&at| at > touch - 15.0).unwrap();
        assert!(x[0] < touch - 50.0);
        assert!(x.iter().all(|&at| at <= touch), "never into the branch");
        assert!(x[when..].iter().any(|&at| at < touch - 50.0));
    }

    #[test]
    fn every_commit_can_be_hit_and_pulled() {
        let tree = sample::mockup();
        for commit in 0..tree.commits.len() {
            let mut newton = Newton::default();
            newton.hit(&tree, commit, true);
            newton.grab(&tree, commit);
            newton.pull([40.0, -60.0]);
            newton.tick(FRAME);
            newton.let_go();
            play(&mut newton);
        }
    }

    #[test]
    fn a_pull_gets_harder_and_neighbours_follow_less_with_distance() {
        let tree = sample::mockup();
        let line: Vec<usize> = tree.commits_of(tree.commits[COMMIT].branch).collect();
        let at = line.iter().position(|&index| index == COMMIT).unwrap();
        let mut newton = Newton::default();
        newton.grab(&tree, COMMIT);
        newton.pull([0.0, 100.0]);
        let mut frames = 0;
        while newton.tick(FRAME) {
            frames += 1;
            assert!(frames < 300, "it rests while it is held still");
        }
        let moves = newton.moves();
        let own = moves.of(COMMIT)[1];
        let (next, second) = (moves.of(line[at - 1])[1], moves.of(line[at - 2])[1]);
        assert!(own > next && next > second && second > 0.0);
        newton.pull([0.0, 200.0]);
        newton.tick(FRAME);
        assert!(newton.moves().of(COMMIT)[1] < own * 2.0);
        newton.pull([0.0, 100_000.0]);
        newton.tick(FRAME);
        assert!(newton.moves().of(COMMIT)[1] <= REACH as f32);
        // Only its own branch moves.
        let branch = tree.commits[COMMIT].branch;
        let moved = &newton.moves().commits;
        assert!(moved.iter().all(|(c, _)| tree.commits[*c].branch == branch));
    }

    #[test]
    fn a_commit_that_is_let_go_wobbles_back() {
        let tree = sample::mockup();
        let mut newton = Newton::default();
        newton.grab(&tree, COMMIT);
        newton.pull([0.0, 200.0]);
        (0..30).for_each(|_| {
            newton.tick(FRAME);
        });
        newton.let_go();
        let seen = play(&mut newton);
        let ways: Vec<f32> = seen.iter().map(|moves| moves.of(COMMIT)[1]).collect();
        assert!(ways.iter().any(|&way| way < -5.0), "past its place");
        assert!(ways[60..].iter().all(|way| way.abs() < 3.0), "calm by then");
        assert!(seen.len() < 110, "{} frames", seen.len());
    }

    #[test]
    fn a_long_frame_changes_nothing() {
        let tree = sample::mockup();
        let mut newton = Newton::default();
        newton.hit(&tree, COMMIT, true);
        newton.grab(&tree, COMMIT);
        newton.pull([90.0, 90.0]);
        newton.let_go();
        assert!(newton.tick(3.0));
        assert_eq!(newton.take_hits().len(), 4);
        play(&mut newton);
    }
}
