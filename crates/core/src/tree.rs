//! The branch tree: branches in rows, commits in columns, and the lines between them.
//!
//! Positions are in tree units, the pixels of the mockup at zoom 1. Oldest is left.

/// Distance between two columns.
pub const COLUMN: f32 = 104.0;
/// Distance between two rows.
pub const ROW: f32 = 112.0;
/// Straight pieces a curve is split into.
const CURVE_STEPS: usize = 10;

pub type Point = [f32; 2];

#[derive(Clone, Debug)]
pub struct Branch {
    pub name: String,
    /// 0xRRGGBB
    pub color: u32,
    /// The middle row is 0, rows above it are negative.
    pub row: i32,
    /// Whether the name goes above the line instead of below it.
    pub name_above: bool,
    pub status: String,
    pub pull_request: String,
    /// The current commit is this branch's last one.
    pub here: bool,
}

#[derive(Clone, Debug)]
pub struct FileChange {
    pub path: String,
    pub added: u32,
    pub removed: u32,
}

#[derive(Clone, Debug)]
pub struct Commit {
    pub id: String,
    pub branch: usize,
    pub column: u32,
    /// Indexes of older commits. The first parent is the line this commit continues.
    pub parents: Vec<usize>,
    pub message: String,
    pub author: String,
    pub date: String,
    pub files: Vec<FileChange>,
}

/// A straight piece of a branch's line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub from: Point,
    pub to: Point,
    pub branch: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Tree {
    pub branches: Vec<Branch>,
    /// Oldest first; columns never decrease.
    pub commits: Vec<Commit>,
    pub pieces: Vec<Piece>,
    /// Per branch, one of three groups. Lines that touch are in different groups, so a
    /// renderer can round the corner between them.
    pub groups: Vec<u8>,
}

impl Tree {
    pub fn new(branches: Vec<Branch>, commits: Vec<Commit>) -> Self {
        let mut tree = Self {
            branches,
            commits,
            ..Self::default()
        };
        let mut touching = vec![Vec::new(); tree.branches.len()];
        for index in 0..tree.commits.len() {
            let commit = &tree.commits[index];
            let to = tree.position(index);
            for (nth, &parent) in commit.parents.iter().enumerate() {
                let from = tree.position(parent);
                let parent_branch = tree.commits[parent].branch;
                // A merge line belongs to the branch that was merged.
                let branch = if nth == 0 {
                    commit.branch
                } else {
                    parent_branch
                };
                if commit.branch != parent_branch {
                    touching[commit.branch].push(parent_branch);
                    touching[parent_branch].push(commit.branch);
                }
                push_line(&mut tree.pieces, from, to, nth > 0, branch as u32);
            }
        }
        tree.groups = group(&touching);
        tree
    }

    pub fn position(&self, commit: usize) -> Point {
        let commit = &self.commits[commit];
        [
            commit.column as f32 * COLUMN,
            self.branches[commit.branch].row as f32 * ROW,
        ]
    }

    /// The commits of a branch, oldest first.
    pub fn commits_of(&self, branch: usize) -> impl DoubleEndedIterator<Item = usize> + '_ {
        (0..self.commits.len()).filter(move |&index| self.commits[index].branch == branch)
    }

    pub fn last_column(&self) -> u32 {
        self.commits.last().map_or(0, |commit| commit.column)
    }

    pub fn rows(&self) -> (i32, i32) {
        self.branches
            .iter()
            .fold((0, 0), |(low, high), b| (low.min(b.row), high.max(b.row)))
    }

    /// The commits whose column is within the range.
    pub fn commits_between(&self, first: u32, last: u32) -> std::ops::Range<usize> {
        let start = self.commits.partition_point(|c| c.column < first);
        let end = self.commits.partition_point(|c| c.column <= last);
        start..end.max(start)
    }
}

/// A line from an older commit to a newer one. Splits turn right after the parent,
/// merges right before the child.
fn push_line(pieces: &mut Vec<Piece>, from: Point, to: Point, merge: bool, branch: u32) {
    let mut last = from;
    let mut line_to = |next: Point| {
        if next != last {
            pieces.push(Piece {
                from: last,
                to: next,
                branch,
            });
            last = next;
        }
    };
    if from[1] == to[1] {
        line_to(to);
        return;
    }
    let radius = COLUMN / 2.0;
    let down = (to[1] - from[1]).signum() * radius;
    let x = if merge {
        to[0] - radius
    } else {
        from[0] + radius
    };
    line_to([x - radius, from[1]]);
    for t in curve_steps() {
        line_to(curve(
            [x - radius, from[1]],
            [x, from[1]],
            [x, from[1] + down],
            t,
        ));
    }
    line_to([x, to[1] - down]);
    for t in curve_steps() {
        line_to(curve([x, to[1] - down], [x, to[1]], [x + radius, to[1]], t));
    }
    line_to(to);
}

fn curve_steps() -> impl Iterator<Item = f32> {
    (1..=CURVE_STEPS).map(|step| step as f32 / CURVE_STEPS as f32)
}

fn curve(a: Point, control: Point, b: Point, t: f32) -> Point {
    let u = 1.0 - t;
    [0, 1].map(|axis| u * u * a[axis] + 2.0 * u * t * control[axis] + t * t * b[axis])
}

fn group(touching: &[Vec<usize>]) -> Vec<u8> {
    let mut groups: Vec<u8> = Vec::with_capacity(touching.len());
    for neighbours in touching {
        let mut used = [false; 3];
        for &neighbour in neighbours {
            if let Some(&group) = groups.get(neighbour) {
                used[group as usize] = true;
            }
        }
        // With all three taken, one corner stays unrounded.
        groups.push(used.iter().position(|used| !used).unwrap_or(2) as u8);
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample;

    fn check(tree: &Tree) {
        for (index, commit) in tree.commits.iter().enumerate() {
            for &parent in &commit.parents {
                assert!(parent < index);
                assert!(tree.commits[parent].column < commit.column);
            }
        }
        assert!(tree.commits.is_sorted_by_key(|c| c.column));
        for (index, commit) in tree.commits.iter().enumerate() {
            let position = tree.position(index);
            for other in tree.commits_between(commit.column, commit.column) {
                assert!(other == index || tree.position(other) != position);
            }
        }
    }

    #[test]
    fn the_sample_matches_the_mockup() {
        let tree = sample::mockup();
        check(&tree);
        assert_eq!((tree.branches.len(), tree.commits.len()), (7, 26));
        assert_eq!(tree.rows(), (-2, 2));
        assert_eq!(tree.last_column(), 15);
    }

    #[test]
    fn a_generated_history_has_the_requested_size() {
        let tree = sample::generated(5_000);
        check(&tree);
        assert_eq!(tree.commits.len(), 5_000);
        assert!(tree.branches.len() > 100);
    }

    #[test]
    fn lines_are_unbroken_and_touching_lines_are_grouped_apart() {
        for tree in [sample::mockup(), sample::generated(500)] {
            for pair in tree.pieces.windows(2) {
                let continues = pair[0].to == pair[1].from;
                let at_commit =
                    (0..tree.commits.len()).any(|commit| tree.position(commit) == pair[1].from);
                assert!(continues || at_commit);
            }
        }
        let tree = sample::mockup();
        for commit in &tree.commits {
            for &parent in &commit.parents {
                let parent = tree.commits[parent].branch;
                assert!(
                    parent == commit.branch || tree.groups[parent] != tree.groups[commit.branch]
                );
            }
        }
    }

    #[test]
    fn an_empty_tree_is_fine() {
        let tree = Tree::new(Vec::new(), Vec::new());
        assert_eq!(tree.last_column(), 0);
        assert!(tree.commits_between(0, 10).is_empty());
    }
}
