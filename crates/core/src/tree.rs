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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    /// Where a renamed file came from.
    pub old_path: Option<String>,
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
    /// The first parent exists, but is not loaded, so it is missing in `parents`.
    pub goes_on: bool,
    pub message: String,
    pub author: String,
    pub date: String,
    /// None until somebody asks for them.
    pub files: Option<Vec<FileChange>>,
}

impl Commit {
    /// Enough of the id to recognise it.
    pub fn short_id(&self) -> &str {
        self.id.get(..8).unwrap_or(&self.id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkKind {
    Here,
    Local,
    Remote,
    Tag,
}

/// Something that points at a commit and is not already shown as a branch's name.
#[derive(Clone, Debug)]
pub struct Mark {
    pub commit: usize,
    pub text: String,
    pub kind: MarkKind,
}

/// A straight piece of a branch's line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub from: Point,
    pub to: Point,
    pub branch: u32,
}

/// The line between two commits: which pieces it is made of, from old to new.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    /// None for a stub towards commits that are not loaded.
    pub parent: Option<usize>,
    pub child: usize,
    pub first_piece: usize,
    /// One past the last piece.
    pub end_piece: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Tree {
    pub branches: Vec<Branch>,
    /// Oldest first; columns never decrease.
    pub commits: Vec<Commit>,
    pub pieces: Vec<Piece>,
    pub links: Vec<Link>,
    pub marks: Vec<Mark>,
}

impl Tree {
    pub fn new(branches: Vec<Branch>, commits: Vec<Commit>, marks: Vec<Mark>) -> Self {
        let mut tree = Self {
            branches,
            commits,
            pieces: Vec::new(),
            links: Vec::new(),
            marks,
        };
        for index in 0..tree.commits.len() {
            let commit = &tree.commits[index];
            let to = tree.position(index);
            if commit.goes_on {
                // A stub towards the commits that are not loaded.
                tree.pieces.push(Piece {
                    from: [to[0] - COLUMN, to[1]],
                    to,
                    branch: commit.branch as u32,
                });
                tree.links.push(Link {
                    parent: None,
                    child: index,
                    first_piece: tree.pieces.len() - 1,
                    end_piece: tree.pieces.len(),
                });
            }
            for (nth, &parent) in commit.parents.iter().enumerate() {
                let nth = nth + commit.goes_on as usize;
                let from = tree.position(parent);
                // A merge line belongs to the branch that was merged.
                let branch = if nth == 0 {
                    commit.branch
                } else {
                    tree.commits[parent].branch
                };
                let first_piece = tree.pieces.len();
                push_line(&mut tree.pieces, from, to, nth > 0, branch as u32);
                tree.links.push(Link {
                    parent: Some(parent),
                    child: index,
                    first_piece,
                    end_piece: tree.pieces.len(),
                });
            }
        }
        tree
    }

    pub fn position(&self, commit: usize) -> Point {
        let commit = &self.commits[commit];
        [
            commit.column as f32 * COLUMN,
            self.branches[commit.branch].row as f32 * ROW,
        ]
    }

    /// The current commit.
    pub fn here(&self) -> Option<usize> {
        let branch = self.branches.iter().position(|branch| branch.here);
        branch
            .and_then(|branch| self.commits_of(branch).next_back())
            .or_else(|| {
                let mark = self.marks.iter().find(|mark| mark.kind == MarkKind::Here);
                mark.map(|mark| mark.commit)
            })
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
    fn lines_are_unbroken() {
        for tree in [sample::mockup(), sample::generated(500)] {
            for pair in tree.pieces.windows(2) {
                let continues = pair[0].to == pair[1].from;
                let at_commit =
                    (0..tree.commits.len()).any(|commit| tree.position(commit) == pair[1].from);
                assert!(continues || at_commit);
            }
        }
    }

    #[test]
    fn links_cover_every_piece_from_commit_to_commit() {
        for tree in [sample::mockup(), sample::generated(500)] {
            let mut next = 0;
            for link in &tree.links {
                assert_eq!(link.first_piece, next);
                let pieces = &tree.pieces[link.first_piece..link.end_piece];
                if let Some(parent) = link.parent {
                    assert_eq!(pieces[0].from, tree.position(parent));
                }
                assert_eq!(pieces[pieces.len() - 1].to, tree.position(link.child));
                next = link.end_piece;
            }
            assert_eq!(next, tree.pieces.len());
        }
    }

    #[test]
    fn an_empty_tree_is_fine() {
        let tree = Tree::default();
        assert_eq!(tree.last_column(), 0);
        assert!(tree.commits_between(0, 10).is_empty());
    }
}
