//! Made-up data for the glass test: the mockup's project, a long history and a long diff.

use crate::diff::{Line, LineKind};
use crate::tree::{Branch, Commit, FileChange, Tree};

const COLORS: [u32; 7] = [
    0x25b83a, 0x2489ff, 0xff9114, 0xae7bff, 0x19bfc4, 0xff5f73, 0xe5c321,
];

type BranchRow = (&'static str, i32, bool, &'static str, &'static str);

const BRANCHES: [BranchRow; 7] = [
    (
        "main",
        0,
        false,
        "Up to date with GitHub",
        "Protected branch",
    ),
    (
        "hover-boxes",
        -1,
        true,
        "Merged into main",
        "Pull request #4 merged",
    ),
    (
        "diff-view",
        1,
        false,
        "Merged into main",
        "Pull request #6 merged",
    ),
    (
        "tree-zoom",
        -1,
        true,
        "Merged into main",
        "Pull request #9 merged",
    ),
    (
        "zoom-to-pointer",
        -2,
        true,
        "2 ahead, 0 behind GitHub",
        "No pull request yet",
    ),
    (
        "safe-push",
        1,
        false,
        "3 ahead, 2 behind main",
        "Pull request #12 open, checks passed",
    ),
    (
        "ci-logs",
        2,
        false,
        "2 ahead, 3 behind main",
        "Pull request #11 open, 1 check failed",
    ),
];

type CommitRow = (
    &'static str,
    usize,
    u32,
    &'static [usize],
    &'static str,
    &'static str,
    &'static str,
    &'static [(&'static str, u32, u32)],
);

#[rustfmt::skip]
const COMMITS: [CommitRow; 26] = [
    ("a1f0c22", 0, 0, &[], "Create the project", "You", "1 Dec 2026, 09:12", &[("Cargo.toml", 14, 0), ("src/main.rs", 6, 0)]),
    ("b83d19e", 0, 1, &[0], "Run git and read its output", "You", "2 Dec 2026, 16:40", &[("core/src/git.rs", 118, 0), ("core/src/lib.rs", 9, 1)]),
    ("c40a7b1", 1, 2, &[1], "Draw the first glass box", "You", "3 Dec 2026, 11:05", &[("window/src/glass.rs", 86, 0)]),
    ("d92e5f0", 0, 3, &[1], "Read branch names and commit times", "Mina", "4 Dec 2026, 10:21", &[("core/src/branch.rs", 74, 3)]),
    ("e17bb34", 1, 3, &[2], "Grow the box out of the commit", "You", "4 Dec 2026, 18:33", &[("window/src/glass.rs", 41, 12), ("window/src/spring.rs", 52, 0)]),
    ("f6620ad", 0, 4, &[3], "Show changed files in the sidebar", "Theo", "5 Dec 2026, 13:48", &[("window/src/sidebar.rs", 97, 8)]),
    ("07cd8e9", 1, 5, &[4], "Stop the box flickering between points", "You", "6 Dec 2026, 20:14", &[("window/src/glass.rs", 19, 27)]),
    ("18b4f7c", 2, 5, &[5], "Read diffs line by line", "Mina", "6 Dec 2026, 21:02", &[("core/src/diff.rs", 133, 0)]),
    ("29ae601", 0, 6, &[5, 6], "Merge hover-boxes", "You", "7 Dec 2026, 09:30", &[("window/src/glass.rs", 146, 0), ("window/src/spring.rs", 52, 0)]),
    ("3ad97b5", 2, 6, &[7], "Only draw the lines on screen", "Mina", "7 Dec 2026, 15:17", &[("window/src/diff.rs", 88, 31)]),
    ("4bf2c08", 2, 7, &[9], "Colour added and removed lines", "Mina", "8 Dec 2026, 12:09", &[("window/src/diff.rs", 24, 6), ("window/src/theme.rs", 11, 2)]),
    ("5c0e9d3", 0, 8, &[8, 10], "Merge diff-view", "Mina", "9 Dec 2026, 10:44", &[("core/src/diff.rs", 133, 0), ("window/src/diff.rs", 112, 0)]),
    ("6d71ba4", 3, 9, &[11], "Drag the tree to move around", "You", "10 Dec 2026, 17:26", &[("window/src/tree.rs", 63, 4)]),
    ("7e85c1f", 6, 9, &[11], "List GitHub Actions runs", "Mina", "10 Dec 2026, 18:50", &[("core/src/ci.rs", 91, 0)]),
    ("8f19d62", 0, 10, &[11], "Open the window in under a second", "Theo", "11 Dec 2026, 11:37", &[("window/src/main.rs", 22, 48)]),
    ("90a3ec7", 3, 10, &[12], "Zoom with the scroll wheel", "You", "11 Dec 2026, 19:03", &[("window/src/tree.rs", 37, 9)]),
    ("a2b6f18", 3, 11, &[15], "Load older commits while moving", "You", "12 Dec 2026, 14:55", &[("core/src/log.rs", 58, 16), ("window/src/tree.rs", 20, 3)]),
    ("b4c801d", 5, 11, &[14], "Show what a force push would replace", "Theo", "12 Dec 2026, 16:12", &[("core/src/push.rs", 72, 5)]),
    ("c5d92fa", 4, 11, &[15], "Keep the point under the mouse still", "You", "12 Dec 2026, 21:40", &[("window/src/tree.rs", 29, 14)]),
    ("d7ea34b", 0, 12, &[14, 16], "Merge tree-zoom", "You", "14 Dec 2026, 09:58", &[("window/src/tree.rs", 120, 0), ("core/src/log.rs", 58, 16)]),
    ("e8fb456", 6, 12, &[13], "Fold long logs around the failure", "Mina", "14 Dec 2026, 13:20", &[("core/src/ci.rs", 45, 12), ("window/src/logs.rs", 79, 0)]),
    ("f90c567", 4, 13, &[18], "Ease the zoom to a stop", "You", "15 Dec 2026, 20:31", &[("window/src/spring.rs", 18, 7)]),
    ("0a1d678", 5, 13, &[17], "Refuse if someone else has pushed", "Theo", "15 Dec 2026, 22:05", &[("core/src/push.rs", 34, 11), ("core/tests/push.rs", 66, 0)]),
    ("1b2e789", 0, 14, &[19], "Prepare version 0.1", "You", "16 Dec 2026, 10:15", &[("Cargo.toml", 2, 2), ("README.md", 38, 5)]),
    ("2c3f89a", 4, 15, &[21], "Limit how far the tree can zoom", "You", "17 Dec 2026, 18:47", &[("window/src/tree.rs", 12, 4)]),
    ("3d409ab", 5, 15, &[22], "Explain a refused push in plain words", "Theo", "17 Dec 2026, 19:26", &[("window/src/push.rs", 47, 9)]),
];

/// The project shown in `mockups/index.html`.
pub fn mockup() -> Tree {
    let branches = BRANCHES
        .iter()
        .zip(COLORS)
        .map(
            |(&(name, row, name_above, status, pull_request), color)| Branch {
                name: name.into(),
                color,
                row,
                name_above,
                status: status.into(),
                pull_request: pull_request.into(),
                here: name == "zoom-to-pointer",
            },
        )
        .collect();
    let commits = COMMITS
        .iter()
        .map(
            |&(id, branch, column, parents, message, author, date, files)| Commit {
                id: id.into(),
                branch,
                column,
                parents: parents.to_vec(),
                goes_on: false,
                message: message.into(),
                author: author.into(),
                date: date.into(),
                files: Some(
                    files
                        .iter()
                        .map(|&(path, added, removed)| FileChange {
                            path: path.into(),
                            old_path: None,
                            added,
                            removed,
                        })
                        .collect(),
                ),
            },
        )
        .collect();
    Tree::new(branches, commits, Vec::new())
}

/// A long history: a main line with short branches above and below it, four rows deep.
pub fn generated(count: usize) -> Tree {
    const ROWS: [i32; 8] = [-1, 1, -2, 2, -3, 3, -4, 4];
    struct Open {
        branch: usize,
        last: usize,
        left: u32,
    }
    let mut random = Random(0x2545_f491_4f6c_dd1d);
    let mut branches = vec![branch("main".into(), 0, 0)];
    let mut commits: Vec<Commit> = vec![commit(0, 0, 0, Vec::new())];
    let mut open: [Option<Open>; ROWS.len()] = Default::default();
    let mut free_from = [0u32; ROWS.len()];
    let mut main = 0;
    let mut column = 1;
    while commits.len() < count {
        let mut parents = vec![main];
        // A finished branch merges into main; its row is free again after that.
        if let Some(slot) = open.iter().position(|o| {
            o.as_ref()
                .is_some_and(|o| o.left == 0 && commits[o.last].column < column)
        }) {
            let merged = open[slot].take().expect("just found");
            parents.push(merged.last);
            free_from[slot] = column + 1;
        }
        let main_parent = main;
        main = commits.len();
        commits.push(commit(main, 0, column, parents));

        for slot in 0..ROWS.len() {
            if commits.len() >= count {
                break;
            }
            if let Some(o) = &mut open[slot] {
                if o.left > 0 && random.below(4) > 0 {
                    let index = commits.len();
                    commits.push(commit(index, o.branch, column, vec![o.last]));
                    o.last = index;
                    o.left -= 1;
                }
            } else if free_from[slot] < column && random.below(5) == 0 {
                let id = branches.len();
                branches.push(branch(format!("topic-{id}"), id, ROWS[slot]));
                let index = commits.len();
                commits.push(commit(index, id, column, vec![main_parent]));
                open[slot] = Some(Open {
                    branch: id,
                    last: index,
                    left: 1 + random.below(6),
                });
            }
        }
        column += 1;
    }
    branches[0].here = true;
    Tree::new(branches, commits, Vec::new())
}

fn branch(name: String, index: usize, row: i32) -> Branch {
    Branch {
        name,
        color: COLORS[index % COLORS.len()],
        row,
        name_above: row < 0,
        status: "Generated branch".into(),
        pull_request: "No pull request yet".into(),
        here: false,
    }
}

fn commit(index: usize, branch: usize, column: u32, parents: Vec<usize>) -> Commit {
    Commit {
        id: format!("{:07x}", index * 7919 + 0x100_0000),
        branch,
        column,
        parents,
        goes_on: false,
        message: format!("Generated commit {index}"),
        author: "Nobody".into(),
        date: "24 Dec 2026, 12:00".into(),
        files: Some(vec![FileChange {
            path: format!("src/file_{index}.rs"),
            old_path: None,
            added: (index % 90) as u32 + 1,
            removed: (index % 13) as u32,
        }]),
    }
}

/// A diff with the given number of lines.
pub fn diff(lines: usize) -> Vec<Line> {
    const CODE: [(LineKind, &str); 12] = [
        (LineKind::Same, "fn step(&mut self, dt: f32) {"),
        (LineKind::Removed, "    self.size = 1.0;"),
        (LineKind::Added, "    let pull = self.goal - self.size;"),
        (LineKind::Added, "    self.speed += pull * 330.0 * dt;"),
        (LineKind::Added, "    self.size += self.speed * dt;"),
        (LineKind::Same, "}"),
        (LineKind::Same, ""),
        (
            LineKind::Same,
            "/// Works out where the box goes, so it never covers its point.",
        ),
        (
            LineKind::Same,
            "fn place(&self, window: Size, point: Point) -> Point {",
        ),
        (LineKind::Removed, "    point"),
        (
            LineKind::Added,
            "    let x = (point.x - self.width / 2.0).clamp(8.0, window.width - self.width - 12.0);",
        ),
        (
            LineKind::Same,
            "    Point { x, y: point.y - self.height - 12.0 }",
        ),
    ];
    (0..lines)
        .map(|index| {
            let (kind, text) = CODE[index % CODE.len()];
            Line {
                number: index as u32 + 1,
                kind,
                text: text.into(),
            }
        })
        .collect()
}

/// xorshift64: the same history on every run.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 33) % limit as u64) as u32
    }
}
