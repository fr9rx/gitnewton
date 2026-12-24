//! Turns a repo's history into the tree.
//!
//! Git doesn't store which branch a commit was made on, so this works it out. Commits are
//! handled from new to old, which keeps everything in place when older ones are added.

use std::collections::HashMap;

use crate::{
    read::{Snapshot, Upstream, short},
    tree::{Branch, Commit, Mark, MarkKind, Tree},
};

/// The first colour is for the main branch only.
const COLORS: [u32; 7] = [
    0x25b83a, 0x2489ff, 0xff9114, 0xae7bff, 0x19bfc4, 0xff5f73, 0xe5c321,
];

/// A branch as the sidebar lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// The local name, or the remote one such as `origin/topic`.
    pub name: String,
    pub remote: bool,
    pub current: bool,
    pub upstream: Option<Upstream>,
    /// Index of its newest commit, if that is loaded.
    pub commit: Option<usize>,
    pub color: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub tree: Tree,
    /// The current branch first, then the most recently used ones.
    pub branches: Vec<Listed>,
}

/// Commits in one row that follow each other through first parents.
struct Lane {
    name: Option<String>,
    /// Newest first, as indexes into the log.
    commits: Vec<usize>,
    /// The columns between which its row is taken.
    from: i32,
    to: i32,
    row: i32,
    color: usize,
}

struct Builder<'a> {
    snapshot: &'a Snapshot,
    index: HashMap<&'a str, usize>,
    /// The lane of each commit, once it has one.
    lane_of: Vec<Option<usize>>,
    lanes: Vec<Lane>,
}

impl Builder<'_> {
    fn find(&self, id: &str) -> Option<usize> {
        self.index.get(id).copied()
    }

    fn first_parent(&self, commit: usize) -> Option<usize> {
        self.find(self.snapshot.log[commit].parents.first()?)
    }

    /// Gives a lane to a commit and its first parents, until one already has a lane.
    fn claim(&mut self, start: usize, name: Option<String>) {
        let mut commits = Vec::new();
        let mut next = Some(start);
        while let Some(commit) = next
            && self.lane_of[commit].is_none()
        {
            self.lane_of[commit] = Some(self.lanes.len());
            commits.push(commit);
            next = self.first_parent(commit);
        }
        if !commits.is_empty() {
            self.lanes.push(Lane {
                name,
                commits,
                from: 0,
                to: 0,
                row: 0,
                color: 0,
            });
        }
    }

    /// Whether a commit's first parents lead to another commit, over free commits only.
    fn leads_to(&self, from: usize, to: usize) -> bool {
        let mut next = Some(from);
        while let Some(commit) = next {
            if commit == to {
                return true;
            }
            if self.lane_of[commit].is_some() {
                return false;
            }
            next = self.first_parent(commit);
        }
        false
    }

    /// A local branch and its remote copy share a row, unless each has its own commits.
    fn claim_pair(&mut self, name: &str, local: Option<usize>, remote: Option<(usize, &str)>) {
        match (local, remote) {
            (Some(local), Some((remote, _))) if self.leads_to(remote, local) => {
                self.claim(remote, Some(name.to_owned()));
            }
            (local, remote) => {
                if let Some(local) = local {
                    self.claim(local, Some(name.to_owned()));
                }
                if let Some((remote, remote_name)) = remote {
                    self.claim(remote, Some(remote_name.to_owned()));
                }
            }
        }
    }
}

pub fn layout(snapshot: &Snapshot) -> Layout {
    let log = &snapshot.log;
    let refs = &snapshot.refs;
    let mut builder = Builder {
        snapshot,
        index: log
            .iter()
            .enumerate()
            .map(|(i, c)| (c.id.as_str(), i))
            .collect(),
        lane_of: vec![None; log.len()],
        lanes: Vec::new(),
    };

    // Pair every local branch with its remote copy.
    let remote_of = |name: &str, upstream: Option<&Upstream>| {
        let wanted = match upstream {
            Some(upstream) => upstream.full.strip_prefix("refs/remotes/")?.to_owned(),
            None => format!("origin/{name}"),
        };
        refs.remotes.iter().find(|remote| remote.name == wanted)
    };
    let mut names: Vec<&str> = Vec::new();
    names.extend(snapshot.main.as_deref());
    names.extend(snapshot.status.branch.as_deref());
    names.extend(refs.locals.iter().map(|branch| branch.name.as_str()));
    let mut paired = Vec::new();
    for name in names {
        let local = refs.locals.iter().find(|branch| branch.name == name);
        let remote = match local {
            Some(local) => remote_of(name, local.upstream.as_ref()),
            None => refs
                .remotes
                .iter()
                .find(|remote| short(&remote.name) == name),
        };
        if let Some(remote) = remote {
            paired.push(remote.name.as_str());
        }
        let local = local.and_then(|branch| builder.find(&branch.commit));
        let remote = remote.and_then(|r| Some((builder.find(&r.commit)?, r.name.as_str())));
        builder.claim_pair(name, local, remote);
    }
    for remote in &refs.remotes {
        if let Some(commit) = builder.find(&remote.commit) {
            builder.claim(commit, Some(remote.name.clone()));
        }
    }

    // What is left was merged and deleted, or has no branch at all.
    let mut merged_as: HashMap<usize, String> = HashMap::new();
    for commit in 0..log.len() {
        let entry = &log[commit];
        if entry.parents.len() > 1
            && let Some(name) = merged_name(&entry.message)
            && let Some(parent) = builder.find(&entry.parents[1])
        {
            merged_as.entry(parent).or_insert(name);
        }
        if builder.lane_of[commit].is_none() {
            builder.claim(commit, merged_as.remove(&commit));
        }
    }

    let columns = columns(&builder);
    place(&mut builder, &columns);
    finish(&builder, &columns)
}

/// The branch name in a merge commit's message, as Git and GitHub write it.
fn merged_name(message: &str) -> Option<String> {
    let quoted = |text: &str| {
        let name = text.strip_prefix('\'')?.split('\'').next()?;
        (!name.is_empty()).then(|| name.to_owned())
    };
    if let Some(rest) = message.strip_prefix("Merge branch ") {
        quoted(rest)
    } else if let Some(rest) = message.strip_prefix("Merge remote-tracking branch ") {
        quoted(rest).map(|name| short(&name).to_owned())
    } else if let Some(rest) = message.strip_prefix("Merge pull request #") {
        let (_, from) = rest.split_once(" from ")?;
        let name = short(from.split_whitespace().next()?);
        (!name.is_empty()).then(|| name.to_owned())
    } else {
        None
    }
}

/// The column of each commit, 0 for the newest and lower for older ones. A commit is
/// always left of its children, and never right of a newer commit.
fn columns(builder: &Builder<'_>) -> Vec<i32> {
    let log = &builder.snapshot.log;
    let mut limits = vec![0i32; log.len()];
    let mut columns = vec![0i32; log.len()];
    let mut current = 0;
    for commit in 0..log.len() {
        current = current.min(limits[commit]);
        columns[commit] = current;
        for parent in &log[commit].parents {
            if let Some(parent) = builder.find(parent) {
                limits[parent] = limits[parent].min(current - 1);
            }
        }
    }
    columns
}

/// Gives every lane a row and a colour. The first lane is the middle one.
fn place(builder: &mut Builder<'_>, columns: &[i32]) {
    let log = &builder.snapshot.log;
    for lane in 0..builder.lanes.len() {
        let commits = &builder.lanes[lane].commits;
        let (newest, oldest) = (commits[0], commits[commits.len() - 1]);
        let to = columns[newest] + 1;
        let from = match log[oldest].parents.first().map(|id| builder.find(id)) {
            Some(Some(parent)) => columns[parent],
            // It goes on in commits that are not loaded.
            Some(None) => i32::MIN,
            None => columns[oldest] - 1,
        };
        let lane = &mut builder.lanes[lane];
        (lane.from, lane.to) = (from, to);
    }
    // A merge line runs along the merged lane's row until just before the merge.
    for commit in 0..log.len() {
        for parent in log[commit].parents.iter().skip(1) {
            if let Some(lane) = builder.find(parent).and_then(|p| builder.lane_of[p]) {
                let lane = &mut builder.lanes[lane];
                lane.to = lane.to.max(columns[commit]);
            }
        }
    }

    let mut order: Vec<usize> = (1..builder.lanes.len()).collect();
    order.sort_by_key(|&lane| std::cmp::Reverse(builder.lanes[lane].to));
    // Per row, the lanes in it: first the rows below the middle, then the ones above.
    let mut rows: HashMap<i32, Vec<usize>> = HashMap::from([(0, vec![0])]);
    for lane in order {
        // The colour comes from the name, so a branch keeps it while others come and go.
        let turn = {
            let lane = &builder.lanes[lane];
            let oldest = lane.commits.last().map(|&commit| log[commit].id.as_str());
            number_of(lane.name.as_deref().or(oldest).unwrap_or(""))
        };
        let (from, to) = (builder.lanes[lane].from, builder.lanes[lane].to);
        let oldest = builder.lanes[lane].commits.last().copied();
        let parent = oldest
            .and_then(|commit| builder.first_parent(commit))
            .and_then(|parent| builder.lane_of[parent])
            .map_or(0, |parent| builder.lanes[parent].row);
        let overlapping = |row: i32| {
            let lanes = rows.get(&row).into_iter().flatten();
            lanes.filter(|&&other| builder.lanes[other].from < to && from < builder.lanes[other].to)
        };
        let row = (1..)
            .flat_map(|distance| {
                // A branch of a branch stays on the same side of the middle.
                let first = if parent > 0 { distance } else { -distance };
                let step = if parent == 0 { 0 } else { 2 };
                [(distance * 2, first), (distance * 2 + step + 1, -first)]
            })
            .take(rows.len() * 2 + 4)
            .filter(|&(_, row)| overlapping(row).next().is_none())
            .min()
            .map_or(1, |(_, row)| row);

        let mut taken = [false; COLORS.len()];
        for near in [row - 1, row, row + 1] {
            for &other in overlapping(near) {
                taken[builder.lanes[other].color] = true;
            }
        }
        // The one before it in the same row, too.
        if let Some(&before) = rows.get(&row).and_then(|lanes| lanes.last()) {
            taken[builder.lanes[before].color] = true;
        }
        let choices = COLORS.len() - 1;
        let color = (0..choices)
            .map(|step| 1 + (turn + step) % choices)
            .find(|&color| !taken[color])
            .unwrap_or(1 + turn % choices);
        let lane_mut = &mut builder.lanes[lane];
        (lane_mut.row, lane_mut.color) = (row, color);
        rows.entry(row).or_default().push(lane);
    }
}

/// A number that is always the same for the same text (FNV-1a).
fn number_of(text: &str) -> usize {
    let mix = |hash: u32, byte: u8| (hash ^ byte as u32).wrapping_mul(0x0100_0193);
    let hash = text.bytes().fold(0x811c_9dc5, mix);
    (hash ^ (hash >> 15)) as usize
}

fn finish(builder: &Builder<'_>, columns: &[i32]) -> Layout {
    let snapshot = builder.snapshot;
    let (log, refs) = (&snapshot.log, &snapshot.refs);
    let count = log.len();
    // The tree wants the oldest first.
    let position = |commit: usize| count - 1 - commit;
    let first_column = columns.last().copied().unwrap_or(0);

    let commits: Vec<Commit> = (0..count)
        .rev()
        .map(|commit| {
            let entry = &log[commit];
            let first_is_missing =
                !entry.parents.is_empty() && builder.first_parent(commit).is_none();
            Commit {
                id: entry.id.clone(),
                branch: builder.lane_of[commit].unwrap_or(0),
                column: (columns[commit] - first_column) as u32,
                parents: entry
                    .parents
                    .iter()
                    .filter_map(|id| builder.find(id))
                    .map(position)
                    .collect(),
                goes_on: first_is_missing,
                message: entry.message.clone(),
                author: entry.author.clone(),
                date: entry.date.clone(),
                files: None,
            }
        })
        .collect();

    let status = &snapshot.status;
    let head = status.commit.as_deref().and_then(|id| builder.find(id));
    let branches = (0..builder.lanes.len())
        .map(|index| {
            let lane = &builder.lanes[index];
            Branch {
                name: lane.name.clone().unwrap_or_default(),
                color: COLORS[lane.color],
                row: lane.row,
                name_above: lane.row < 0,
                status: describe(builder, index),
                pull_request: String::new(),
                here: head.is_some() && head == lane.commits.first().copied(),
            }
        })
        .collect();

    let mut marks = Vec::new();
    let mut mark = |commit: &str, text: &str, kind| {
        if let Some(commit) = builder.find(commit) {
            marks.push(Mark {
                commit: position(commit),
                text: text.to_owned(),
                kind,
            });
        }
    };
    let is_lane_end = |commit: &str, name: &str| {
        let commit = builder.find(commit);
        commit
            .and_then(|commit| builder.lane_of[commit])
            .is_some_and(|lane| {
                let lane = &builder.lanes[lane];
                lane.name.as_deref() == Some(name) && lane.commits.first().copied() == commit
            })
    };
    if let Some(id) = &status.commit
        && let Some(commit) = head
        && builder.lane_of[commit].is_none_or(|lane| builder.lanes[lane].commits[0] != commit)
    {
        mark(id, "You are here", MarkKind::Here);
    }
    for branch in &refs.locals {
        if !is_lane_end(&branch.commit, &branch.name) {
            mark(&branch.commit, &branch.name, MarkKind::Local);
        }
    }
    for remote in &refs.remotes {
        // A copy at the same commit as the local branch would only repeat its name.
        let same = refs.locals.iter().any(|local| {
            local.commit == remote.commit
                && match &local.upstream {
                    Some(up) => up.full.strip_prefix("refs/remotes/") == Some(remote.name.as_str()),
                    None => local.name == short(&remote.name),
                }
        });
        if !same && !is_lane_end(&remote.commit, &remote.name) {
            mark(&remote.commit, &remote.name, MarkKind::Remote);
        }
    }
    for tag in &refs.tags {
        mark(&tag.commit, &tag.name, MarkKind::Tag);
    }

    let color_at = |commit: Option<usize>| {
        let lane = commit.and_then(|commit| builder.lane_of[commit]);
        lane.map_or(0x8a919c, |lane| COLORS[builder.lanes[lane].color])
    };
    let mut listed: Vec<Listed> = refs
        .locals
        .iter()
        .map(|branch| {
            let commit = builder.find(&branch.commit);
            Listed {
                name: branch.name.clone(),
                remote: false,
                current: status.branch.as_deref() == Some(branch.name.as_str()),
                upstream: branch.upstream.clone(),
                commit: commit.map(position),
                color: color_at(commit),
            }
        })
        .collect();
    listed.sort_by_key(|branch| !branch.current);
    let has_local = |remote: &str| {
        refs.locals.iter().any(|local| match &local.upstream {
            Some(up) => up.full.strip_prefix("refs/remotes/") == Some(remote),
            None => local.name == short(remote),
        })
    };
    listed.extend(
        refs.remotes
            .iter()
            .filter(|r| !has_local(&r.name))
            .map(|remote| {
                let commit = builder.find(&remote.commit);
                Listed {
                    name: remote.name.clone(),
                    remote: true,
                    current: false,
                    upstream: None,
                    commit: commit.map(position),
                    color: color_at(commit),
                }
            }),
    );

    Layout {
        tree: Tree::new(branches, commits, marks),
        branches: listed,
    }
}

/// One line about a lane for its hover box.
fn describe(builder: &Builder<'_>, lane: usize) -> String {
    let refs = &builder.snapshot.refs;
    let lane = &builder.lanes[lane];
    let name = lane.name.as_deref();
    if let Some(local) = refs.locals.iter().find(|b| Some(b.name.as_str()) == name) {
        return match &local.upstream {
            None => "Only on this PC".into(),
            Some(up) => track(up),
        };
    }
    if let Some(remote) = refs.remotes.iter().find(|r| Some(r.name.as_str()) == name) {
        return format!(
            "Only on {}",
            remote.name.split('/').next().unwrap_or("the remote")
        );
    }
    let newest = &builder.snapshot.log[lane.commits[0]].id;
    let merge = builder
        .snapshot
        .log
        .iter()
        .position(|c| c.parents.iter().skip(1).any(|p| p == newest));
    let into = merge
        .and_then(|merge| builder.lane_of[merge])
        .and_then(|lane| builder.lanes[lane].name.as_deref());
    match into {
        Some(into) => format!("Merged into {into}"),
        None if merge.is_some() => "Merged".into(),
        None => "No branch points here".into(),
    }
}

/// `2 ahead, 1 behind origin/main`
pub fn track(upstream: &Upstream) -> String {
    let name = upstream.full.trim_start_matches("refs/remotes/");
    let name = name.trim_start_matches("refs/heads/");
    match (upstream.gone, upstream.ahead, upstream.behind) {
        (true, ..) => format!("{name} is gone"),
        (_, 0, 0) => format!("Up to date with {name}"),
        (_, ahead, behind) => format!("{ahead} ahead, {behind} behind {name}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read::{Local, LogEntry, Named, Refs, Status};

    /// Commits as `id: parent parent message`, newest first.
    fn snapshot(commits: &[(&str, &str, &str)], locals: &[(&str, &str)]) -> Snapshot {
        Snapshot {
            log: commits
                .iter()
                .map(|(id, parents, message)| LogEntry {
                    id: id.to_string(),
                    parents: parents.split_whitespace().map(str::to_owned).collect(),
                    author: "A".into(),
                    date: "1 Jan 2026, 10:00".into(),
                    message: message.to_string(),
                })
                .collect(),
            refs: Refs {
                locals: locals
                    .iter()
                    .map(|(name, commit)| Local {
                        name: name.to_string(),
                        commit: commit.to_string(),
                        upstream: None,
                    })
                    .collect(),
                ..Refs::default()
            },
            status: Status {
                branch: locals.first().map(|(name, _)| name.to_string()),
                commit: locals.first().map(|(_, commit)| commit.to_string()),
                ..Status::default()
            },
            main: Some("main".into()),
            ..Snapshot::default()
        }
    }

    /// What must be true of every tree.
    fn check(tree: &Tree) {
        assert!(tree.commits.is_sorted_by_key(|c| c.column));
        for (index, commit) in tree.commits.iter().enumerate() {
            for &parent in &commit.parents {
                assert!(
                    tree.commits[parent].column < commit.column,
                    "left of its child"
                );
            }
            for other in tree.commits_between(commit.column, commit.column) {
                assert!(other == index || tree.position(other) != tree.position(index));
            }
        }
    }

    fn row(tree: &Tree, id: &str) -> i32 {
        let commit = tree.commits.iter().find(|c| c.id == id).unwrap();
        tree.branches[commit.branch].row
    }

    #[test]
    fn main_is_in_the_middle_and_branches_are_beside_it() {
        let snapshot = snapshot(
            &[
                ("e", "c", "topic 2"),
                ("d", "b", "main 3"),
                ("c", "b", "topic 1"),
                ("b", "a", "main 2"),
                ("a", "", "main 1"),
            ],
            &[("topic", "e"), ("main", "d")],
        );
        let layout = layout(&snapshot);
        check(&layout.tree);
        for id in ["a", "b", "d"] {
            assert_eq!(row(&layout.tree, id), 0);
        }
        assert_eq!(row(&layout.tree, "c"), row(&layout.tree, "e"));
        assert_ne!(row(&layout.tree, "c"), 0);
        assert!(layout.branches[0].current && layout.branches[0].name == "topic");
        assert!(
            layout
                .tree
                .branches
                .iter()
                .any(|b| b.name == "topic" && b.here)
        );
    }

    #[test]
    fn a_deleted_merged_branch_keeps_its_row_and_name() {
        for (message, name) in [
            ("Merge branch 'old'", "old"),
            (
                "Merge branch 'old' of https://example.com/x into main",
                "old",
            ),
            ("Merge pull request #12 from someone/fix/it", "fix/it"),
            ("Merge remote-tracking branch 'origin/old'", "old"),
            ("Bring it together", ""),
        ] {
            let snapshot = snapshot(
                &[
                    ("d", "b c", message),
                    ("c", "a", "work"),
                    ("b", "a", "main 2"),
                    ("a", "", "main 1"),
                ],
                &[("main", "d")],
            );
            let tree = layout(&snapshot).tree;
            check(&tree);
            assert_eq!(tree.branches.len(), 2);
            assert_eq!(tree.branches[1].name, name);
            assert_eq!(tree.branches[1].status, "Merged into main");
        }
    }

    #[test]
    fn a_row_is_used_again_once_it_is_free() {
        let mut commits = vec![];
        let ids: Vec<String> = (0..60).map(|i| format!("m{i}")).collect();
        let topics: Vec<String> = (0..60).map(|i| format!("t{i}")).collect();
        let parents: Vec<String> = (0..60)
            .map(|i| {
                if i == 0 {
                    String::new()
                } else {
                    format!("m{} t{i}", i - 1)
                }
            })
            .collect();
        for i in (0..60).rev() {
            commits.push((ids[i].as_str(), parents[i].as_str(), "Merge"));
            if i > 0 {
                commits.push((topics[i].as_str(), ids[i - 1].as_str(), "work"));
            }
        }
        let tree = layout(&snapshot(&commits, &[("main", "m59")])).tree;
        check(&tree);
        let (low, high) = tree.rows();
        assert!(high - low <= 2, "60 short branches fit in {low}..{high}");
    }

    #[test]
    fn neighbours_never_share_a_colour() {
        let topics: Vec<String> = (0..6).map(|i| format!("t{i}")).collect();
        let mut commits: Vec<(&str, &str, &str)> =
            topics.iter().map(|id| (id.as_str(), "a", "work")).collect();
        commits.extend([("b", "a", "main 2"), ("a", "", "main 1")]);
        let mut locals = vec![("main", "b")];
        locals.extend(topics.iter().map(|id| (id.as_str(), id.as_str())));
        let tree = layout(&snapshot(&commits, &locals)).tree;
        check(&tree);
        for a in &tree.branches {
            for b in &tree.branches {
                assert!((a.row - b.row).abs() != 1 || a.color != b.color);
            }
        }
    }

    #[test]
    fn a_branch_keeps_its_colour_when_another_one_goes() {
        let commits = [
            ("d", "b", "two"),
            ("c", "a", "one"),
            ("b", "a", "main 2"),
            ("a", "", "main 1"),
        ];
        let color = |locals: &[(&str, &str)], commits: &[(&str, &str, &str)]| {
            let tree = layout(&snapshot(commits, locals)).tree;
            tree.branches
                .iter()
                .find(|b| b.name == "one")
                .unwrap()
                .color
        };
        let both = color(&[("main", "b"), ("one", "c"), ("two", "d")], &commits);
        let alone = color(&[("main", "b"), ("one", "c")], &commits[1..]);
        assert_eq!(both, alone);
    }

    #[test]
    fn a_remote_copy_shares_the_row_unless_both_have_commits() {
        let remote = |commit: &str| Named {
            name: "origin/main".into(),
            commit: commit.into(),
        };
        let mut ahead = snapshot(&[("b", "a", "2"), ("a", "", "1")], &[("main", "a")]);
        ahead.refs.remotes.push(remote("b"));
        let tree = layout(&ahead).tree;
        assert_eq!(
            (tree.branches.len(), tree.branches[0].name.as_str()),
            (1, "main")
        );
        let marks: Vec<_> = tree
            .marks
            .iter()
            .map(|m| (m.text.as_str(), m.kind))
            .collect();
        assert!(marks.contains(&("main", MarkKind::Local)));
        assert!(marks.contains(&("origin/main", MarkKind::Remote)));
        assert!(marks.contains(&("You are here", MarkKind::Here)));

        let mut apart = snapshot(
            &[("c", "a", "theirs"), ("b", "a", "ours"), ("a", "", "1")],
            &[("main", "b")],
        );
        apart.refs.remotes.push(remote("c"));
        let tree = layout(&apart).tree;
        check(&tree);
        assert_eq!(tree.branches[1].name, "origin/main");
        assert_ne!(tree.branches[1].row, 0);
    }

    #[test]
    fn odd_histories_are_fine() {
        // Nothing at all.
        let empty = layout(&Snapshot::default());
        assert!(empty.tree.commits.is_empty() && empty.branches.is_empty());
        // One commit.
        check(&layout(&snapshot(&[("a", "", "1")], &[("main", "a")])).tree);
        // Several roots, joined by a merge of four.
        let roots = snapshot(
            &[
                ("m", "a b c d", "Merge all"),
                ("d", "", "4"),
                ("c", "", "3"),
                ("b", "", "2"),
                ("a", "", "1"),
            ],
            &[("main", "m")],
        );
        let tree = layout(&roots).tree;
        check(&tree);
        assert_eq!(tree.branches.len(), 4);
        // The older part is not loaded, or was never cloned.
        let cut = snapshot(&[("b", "a x", "2")], &[("main", "b")]);
        let tree = layout(&cut).tree;
        check(&tree);
        assert!(tree.commits[0].goes_on && tree.commits[0].parents.is_empty());
    }

    #[test]
    fn older_commits_leave_the_newer_ones_in_place() {
        let mut commits = Vec::new();
        let ids: Vec<String> = (0..80).map(|i| format!("c{i}")).collect();
        let parents: Vec<String> = (0..80)
            .map(|i| match i {
                0 => String::new(),
                1 => "c0".into(),
                i if i % 5 == 0 => format!("c{} c{}", i - 1, i - 3),
                i if i % 5 == 3 => format!("c{}", i - 2),
                i => format!("c{}", i - 1),
            })
            .collect();
        for i in (0..80).rev() {
            commits.push((ids[i].as_str(), parents[i].as_str(), "work"));
        }
        let whole = layout(&snapshot(&commits, &[("main", "c79")])).tree;
        let part = layout(&snapshot(&commits[..40], &[("main", "c79")])).tree;
        check(&whole);
        check(&part);
        let last = |tree: &Tree| tree.last_column();
        for commit in &part.commits {
            let same = whole.commits.iter().find(|c| c.id == commit.id).unwrap();
            assert_eq!(last(&part) - commit.column, last(&whole) - same.column);
        }
    }
}
