//! Pull requests on GitHub: what they look like, and everything that can be done with them.
//!
//! The installed `gh` does the talking. This file is what the rest of the app sees; how `gh`
//! is asked and its answers are read is in `pulls/ask.rs`.

mod ask;

use crate::{
    diff::{Line, LineKind},
    gh::Gh,
    git::{Cancel, Result},
};

/// The repo on GitHub, and what the user may do in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Home {
    /// `owner/name`
    pub name: String,
    /// The signed-in user.
    pub me: String,
    /// May merge, close, label and so on.
    pub can_write: bool,
    pub default_branch: String,
    /// The ways to merge that the repo allows, the usual one first.
    pub ways: Vec<Way>,
    /// GitHub deletes a branch by itself once it is merged.
    pub deletes_merged: bool,
    pub auto_merge: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Way {
    Merge,
    Squash,
    Rebase,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Open,
    Closed,
    Merged,
}

/// Which pull requests to list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    Open,
    Merged,
    /// Closed without merging.
    Closed,
    All,
}

/// The state of all checks together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Checks {
    #[default]
    None,
    Running,
    Passed,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Decision {
    /// No review is needed, and nobody has given one that counts.
    #[default]
    None,
    Needed,
    Approved,
    ChangesWanted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    pub name: String,
    /// 0xRRGGBB
    pub color: u32,
}

/// A pull request in the list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub number: u64,
    pub title: String,
    pub state: State,
    pub draft: bool,
    pub author: String,
    /// Times are as GitHub gives them: `2026-12-24T10:00:00Z`. See `ago`.
    pub created: String,
    pub updated: String,
    /// The branch with the changes, and the one they go to.
    pub head: String,
    pub base: String,
    pub labels: Vec<Label>,
    pub comments: u32,
    pub checks: Checks,
    pub decision: Decision,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub pulls: Vec<Summary>,
    /// Give this to `list` for the next page. None when this was the last one.
    pub next: Option<String>,
    /// How many match in all.
    pub total: u32,
}

/// Whether GitHub would merge it now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Merging {
    /// GitHub is still working it out. Ask again in a moment.
    #[default]
    Unknown,
    /// `CLEAN`, `HAS_HOOKS`
    Ready,
    /// `UNSTABLE`: it can be merged, but a check that is not required failed or runs.
    ReadyChecksFail,
    Conflicts,
    /// The base branch has moved on, and the repo wants it up to date first.
    Behind,
    /// A required review or check is missing.
    Blocked,
    Draft,
}

/// Everything about one pull request but its changed files.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pull {
    /// GitHub's own id, for the actions that want one.
    pub id: String,
    pub summary: Summary,
    pub url: String,
    pub body: String,
    /// The newest commit. Merging and reviewing name it, so nothing newer slips in.
    pub head_commit: String,
    /// The repo of the head branch, as `owner/name`. Empty when it was deleted.
    pub head_repo: String,
    /// The head branch still exists.
    pub head_exists: bool,
    pub added: u32,
    pub removed: u32,
    pub changed_files: u32,
    pub merging: Merging,
    /// The way that is set to merge it by itself once it is ready.
    pub auto_merge: Option<Way>,
    pub merged_by: String,
    /// The user may change the title and the text.
    pub can_edit: bool,
    pub assignees: Vec<String>,
    /// People and teams that were asked for a review and have not given it. A team is
    /// `owner/team`.
    pub asked: Vec<String>,
    /// Everything that happened, oldest first. Without the body.
    pub events: Vec<Event>,
    pub threads: Vec<Thread>,
    pub commits: Vec<Commit>,
    pub checks: Vec<Check>,
    /// Why GitHub left something out, or empty when all of it is here.
    pub missing: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub id: String,
    pub message: String,
    pub author: String,
    pub time: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    /// With the workflow in front when there is one: `CI / test`
    pub name: String,
    pub state: CheckState,
    /// Short words from the service, may be empty.
    pub about: String,
    pub url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckState {
    Running,
    Passed,
    Failed,
    /// Skipped, neutral or cancelled.
    Skipped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Comment,
    Approve,
    ChangesWanted,
    /// It was an approval or a request for changes, and was dismissed.
    Dismissed,
}

/// Something in the conversation.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Comment(Comment),
    /// A review. Its comments on lines are the threads whose `review` is this id.
    Review {
        id: String,
        author: String,
        time: String,
        verdict: Verdict,
        body: String,
    },
    /// Anything else, in words that follow the name: `closed this`, `added the label bug`.
    Other {
        author: String,
        time: String,
        what: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommentKind {
    /// In the conversation.
    Plain,
    /// On a line.
    Review,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Comment {
    pub id: String,
    pub kind: CommentKind,
    pub author: String,
    pub time: String,
    pub body: String,
    pub edited: bool,
    /// The user may change it, and delete it.
    pub can_edit: bool,
    pub can_delete: bool,
}

/// Which side of the diff a line is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    /// Removed lines, by their number in the old file.
    Old,
    /// Every other line, by its number in the new file.
    New,
}

/// A place that can be commented on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Spot {
    pub path: String,
    pub side: Side,
    pub line: u32,
}

impl Spot {
    /// None for notes, which are not lines of the file.
    pub fn of(path: &str, line: &Line) -> Option<Self> {
        let side = match line.kind {
            LineKind::Note => return None,
            LineKind::Removed => Side::Old,
            LineKind::Same | LineKind::Added => Side::New,
        };
        Some(Self {
            path: path.to_owned(),
            side,
            line: line.number,
        })
    }
}

/// Comments on one line, with their answers.
#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    pub id: String,
    /// The review it came with.
    pub review: String,
    pub path: String,
    /// None when the line is gone from the newest version, or it is about the whole file.
    pub spot: Option<Spot>,
    pub resolved: bool,
    pub outdated: bool,
    pub can_resolve: bool,
    pub can_reply: bool,
    /// The last lines of the diff it was written on.
    pub lines: Vec<Line>,
    pub comments: Vec<Comment>,
}

/// A changed file.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub path: String,
    pub old_path: Option<String>,
    pub added: u32,
    pub removed: u32,
    /// Never empty: a note says why when there are no lines.
    pub lines: Vec<Line>,
}

/// A comment that waits to be sent with a review.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub spot: Spot,
    pub body: String,
}

/// A new pull request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct New {
    pub base: String,
    /// A branch that is on GitHub.
    pub head: String,
    pub title: String,
    pub body: String,
    pub draft: bool,
}

/// What people and labels there are to pick from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choices {
    pub labels: Vec<Label>,
    pub people: Vec<String>,
}

/// Each of these blocks while GitHub answers.
impl Gh {
    pub fn home(&self, cancel: &Cancel) -> Result<Home> {
        ask::home(self, cancel)
    }

    /// Newest first. `search` is words, or GitHub's own search terms such as `author:me`.
    pub fn list(
        &self,
        home: &Home,
        filter: Filter,
        search: &str,
        after: Option<&str>,
        cancel: &Cancel,
    ) -> Result<Page> {
        ask::list(self, home, filter, search, after, cancel)
    }

    pub fn pull(&self, home: &Home, number: u64, cancel: &Cancel) -> Result<Pull> {
        ask::pull(self, home, number, cancel)
    }

    /// The changed files, and the newest commit they belong to: it may be newer than the one
    /// `pull` told. Empty when there are no files.
    pub fn pull_files(
        &self,
        home: &Home,
        number: u64,
        cancel: &Cancel,
    ) -> Result<(String, Vec<File>)> {
        ask::files(self, home, number, cancel)
    }

    /// The files one commit changed.
    pub fn commit_files(&self, home: &Home, commit: &str, cancel: &Cancel) -> Result<Vec<File>> {
        ask::commit_files(self, home, commit, cancel)
    }

    pub fn choices(&self, home: &Home, cancel: &Cancel) -> Result<Choices> {
        ask::choices(self, home, cancel)
    }

    /// The names of all branches on GitHub, for a new pull request.
    pub fn branches(&self, home: &Home, cancel: &Cancel) -> Result<Vec<String>> {
        ask::branches(self, home, cancel)
    }

    // ---- What changes something. These can't be cancelled: nobody could tell whether
    // GitHub had done it already.

    /// Returns its number.
    pub fn create(&self, home: &Home, new: &New) -> Result<u64> {
        ask::create(self, home, new)
    }

    pub fn comment(&self, home: &Home, number: u64, body: &str) -> Result<()> {
        ask::comment(self, home, number, body)
    }

    /// Refuses when somebody else has changed it since `comment` was read.
    pub fn edit_comment(&self, comment: &Comment, body: &str) -> Result<()> {
        ask::edit_comment(self, comment, body)
    }

    pub fn delete_comment(&self, comment: &Comment) -> Result<()> {
        ask::delete_comment(self, comment)
    }

    /// Comments on a line, at once.
    pub fn comment_line(&self, home: &Home, pull: &Pull, draft: &Draft) -> Result<()> {
        ask::comment_line(self, home, pull, draft)
    }

    /// Returns whether others can see it. They can't when the user has begun a review on the
    /// website and not sent it: GitHub then puts the answer into that.
    pub fn reply(&self, thread: &str, body: &str) -> Result<bool> {
        ask::reply(self, thread, body)
    }

    pub fn resolve(&self, thread: &str, resolved: bool) -> Result<()> {
        ask::resolve(self, thread, resolved)
    }

    /// `commit` is the one the user looked at.
    pub fn review(
        &self,
        home: &Home,
        number: u64,
        commit: &str,
        verdict: Verdict,
        body: &str,
        drafts: &[Draft],
    ) -> Result<()> {
        ask::review(self, home, number, commit, verdict, body, drafts)
    }

    /// Merges it, only if `pull.head_commit` is still the newest commit. For a rebase, the
    /// title and body are not used.
    pub fn merge(&self, home: &Home, pull: &Pull, way: Way, title: &str, body: &str) -> Result<()> {
        ask::merge(self, home, pull, way, title, body)
    }

    /// Lets GitHub merge it by itself once it is ready. Title and body are as for `merge`.
    pub fn merge_later(&self, pull: &Pull, way: Way, title: &str, body: &str) -> Result<()> {
        ask::merge_later(self, pull, way, title, body)
    }

    pub fn stop_merge_later(&self, pull: &Pull) -> Result<()> {
        ask::stop_merge_later(self, pull)
    }

    /// Deletes the head branch on GitHub, only if nothing was pushed to it since and no open
    /// pull request goes into it.
    pub fn delete_head(&self, pull: &Pull) -> Result<()> {
        ask::delete_head(self, pull)
    }

    /// Merges the base branch into the head branch, on GitHub.
    pub fn update_head(&self, home: &Home, pull: &Pull) -> Result<()> {
        ask::update_head(self, home, pull)
    }

    /// Closes it without merging, or opens it again.
    pub fn set_open(&self, home: &Home, number: u64, open: bool) -> Result<()> {
        ask::set_open(self, home, number, open)
    }

    pub fn set_draft(&self, pull: &Pull, draft: bool) -> Result<()> {
        ask::set_draft(self, pull, draft)
    }

    /// Changes the title and the body from what they were, and refuses when somebody else
    /// has changed them since.
    pub fn edit(&self, home: &Home, number: u64, was: [&str; 2], new: [&str; 2]) -> Result<()> {
        ask::edit(self, home, number, was, new)
    }

    /// Changes the base branch.
    pub fn set_base(&self, home: &Home, number: u64, base: &str) -> Result<()> {
        ask::set_base(self, home, number, base)
    }

    pub fn set_label(&self, home: &Home, number: u64, label: &str, on: bool) -> Result<()> {
        ask::set_label(self, home, number, label, on)
    }

    pub fn set_assignee(&self, home: &Home, number: u64, who: &str, on: bool) -> Result<()> {
        ask::set_assignee(self, home, number, who, on)
    }

    /// Asks somebody for a review, or takes that back.
    pub fn set_asked(&self, home: &Home, number: u64, who: &str, on: bool) -> Result<()> {
        ask::set_asked(self, home, number, who, on)
    }
}

/// `3 hours ago`, for a time as GitHub gives it.
pub fn ago(time: &str) -> String {
    ask::ago(time)
}
