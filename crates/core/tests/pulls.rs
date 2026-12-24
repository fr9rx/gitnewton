//! Pull requests, against a made-up `gh`. See `fake_gh`.
//!
//! This program is its own `gh`, so it has its own `main`. Each test has its own folder
//! with its own state, so they run at the same time.

mod fake_gh;

use std::{
    fs,
    path::{Path, PathBuf},
    process::exit,
    thread,
    time::{Duration, Instant},
};

use gitnewton_core::{
    diff::{Line, LineKind},
    gh::Gh,
    git::{Cancel, Problem},
    pulls::{
        CheckState, Checks, CommentKind, Decision, Draft, Event, Filter, Home, Merging, New, Pull,
        Side, Spot, State, Verdict, Way, ago,
    },
};
use serde_json::{Value, json};

/// Text that would do harm on a command line.
const AWKWARD: &str = "He said \"no\" & left %PATH%\n@file -- $(x) | déjà vu";

struct Test {
    folder: PathBuf,
    gh: Gh,
    cancel: Cancel,
}

impl Test {
    fn new(folder: &Path) -> Self {
        fake_gh::write_state(folder);
        Self {
            folder: folder.to_owned(),
            gh: Gh::new(folder),
            cancel: Cancel::default(),
        }
    }

    fn set(&self, field: &str, value: Value) {
        fake_gh::set(&self.folder, field, value);
    }

    fn home(&self) -> Home {
        self.gh.home(&self.cancel).expect("home")
    }

    fn pull(&self, number: u64) -> Pull {
        let home = self.home();
        self.gh.pull(&home, number, &self.cancel).expect("pull")
    }

    fn numbers(&self, filter: Filter, search: &str) -> Vec<u64> {
        let home = self.home();
        let page = self.gh.list(&home, filter, search, None, &self.cancel);
        page.expect("list").pulls.iter().map(|p| p.number).collect()
    }

    fn called(&self, start: &str) -> Vec<String> {
        let mut calls = fake_gh::calls(&self.folder);
        calls.retain(|call| call.starts_with(start));
        calls
    }
}

/// What the events that are neither comments nor reviews say.
fn said(pull: &Pull) -> Vec<&str> {
    pull.events
        .iter()
        .filter_map(|event| match event {
            Event::Other { what, .. } => Some(what.as_str()),
            _ => None,
        })
        .collect()
}

fn draft(line: u32, body: &str) -> Draft {
    Draft {
        spot: Spot {
            path: "src/export.rs".into(),
            side: Side::New,
            line,
        },
        body: body.into(),
    }
}

fn home_says_what_may_be_done(t: Test) {
    let home = t.home();
    assert_eq!(home.name, "tester/notes-app");
    assert_eq!(home.me, "tester");
    assert!(home.can_write && home.auto_merge && !home.deletes_merged);
    assert_eq!(home.default_branch, "main");
    assert_eq!(home.ways, [Way::Squash, Way::Merge, Way::Rebase]);
}

fn list_filters_and_searches(t: Test) {
    assert_eq!(t.numbers(Filter::Open, ""), [5, 4, 3]);
    assert_eq!(t.numbers(Filter::Merged, ""), [2]);
    assert_eq!(t.numbers(Filter::Closed, ""), [1]);
    assert_eq!(t.numbers(Filter::All, " "), [5, 4, 3, 2, 1]);
    assert_eq!(t.numbers(Filter::Open, "dark"), [4]);
    assert_eq!(t.numbers(Filter::Closed, "database"), [1]);
    assert_eq!(t.numbers(Filter::All, "author:lee"), [4, 3]);
    assert_eq!(t.numbers(Filter::All, "author:me"), [0u64; 0]);

    let home = t.home();
    let page = t.gh.list(&home, Filter::Open, "", None, &t.cancel).unwrap();
    assert_eq!((page.total, page.next), (3, None));
    let [ready, unfinished, stuck] = &page.pulls[..] else {
        panic!("three are open");
    };
    assert_eq!(ready.title, "Export notes as PDF");
    assert_eq!(ready.author, "maria");
    assert_eq!(
        (ready.head.as_str(), ready.base.as_str()),
        ("export", "main")
    );
    assert_eq!(ready.labels[0].name, "feature");
    assert_eq!(ready.labels[0].color, 0x0e8a16);
    assert_eq!(ready.comments, 3);
    assert_eq!(ready.checks, Checks::Passed);
    assert!(unfinished.draft);
    assert_eq!(stuck.checks, Checks::Failed);
    assert_eq!(ready.state, State::Open);
}

fn list_comes_in_pages(t: Test) {
    t.set("page", json!(2));
    let home = t.home();
    for search in ["", "sort:created-desc"] {
        let mut after = None;
        let mut seen = Vec::new();
        loop {
            let page =
                t.gh.list(&home, Filter::All, search, after.as_deref(), &t.cancel)
                    .unwrap();
            assert_eq!(page.total, 5);
            seen.extend(page.pulls.iter().map(|p| p.number));
            after = page.next;
            if after.is_none() {
                break;
            }
        }
        assert_eq!(seen, [5, 4, 3, 2, 1]);
    }
}

fn pull_has_everything(t: Test) {
    let pull = t.pull(5);
    assert_eq!(pull.id, "PR_5");
    assert!(pull.url.ends_with("/pull/5"));
    assert!(pull.body.starts_with("## Export notes as PDF"));
    assert_eq!(pull.head_repo, "tester/notes-app");
    assert!(pull.head_exists && pull.can_edit);
    assert_eq!(pull.changed_files, 3);
    assert!(pull.added > 60);
    assert_eq!(pull.removed, 1);
    assert_eq!(pull.merging, Merging::Ready);
    assert_eq!(pull.merged_by, "");
    assert_eq!(pull.auto_merge, None);

    // The empty review around maria's answer is not shown.
    let [
        Event::Comment(plain),
        Event::Review {
            id,
            author,
            verdict,
            ..
        },
    ] = &pull.events[..]
    else {
        panic!("a comment and a review, not {:?}", pull.events);
    };
    assert_eq!(plain.kind, CommentKind::Plain);
    assert!(plain.can_edit && plain.can_delete && !plain.edited);
    assert_eq!((author.as_str(), *verdict), ("sam", Verdict::Comment));

    let [thread] = &pull.threads[..] else {
        panic!("one thread");
    };
    assert_eq!(&thread.review, id);
    assert_eq!(thread.spot, Some(draft(14, "").spot));
    assert!(thread.can_reply && thread.can_resolve && !thread.resolved);
    assert_eq!(thread.lines.len(), 4);
    assert_eq!(thread.lines[3].number, 14);
    assert_eq!(thread.lines[3].kind, LineKind::Added);
    assert_eq!(thread.comments.len(), 2);
    assert_eq!(thread.comments[1].kind, CommentKind::Review);
    assert!(!thread.comments[1].can_edit);

    assert_eq!(pull.commits.len(), 2);
    assert_eq!(pull.commits[1].id, pull.head_commit);
    assert_eq!(pull.commits[1].author, "maria");
    let checks: Vec<_> = pull.checks.iter().map(|c| (&*c.name, c.state)).collect();
    assert_eq!(
        checks,
        [
            ("CI / test", CheckState::Passed),
            ("CI / lint", CheckState::Passed),
            ("build/windows", CheckState::Passed),
        ]
    );
    assert_ne!(ago(&pull.summary.created), "");

    let stuck = t.pull(3);
    assert_eq!(stuck.merging, Merging::Conflicts);
    assert_eq!(stuck.checks[0].state, CheckState::Failed);
    assert_eq!(t.pull(4).merging, Merging::Draft);
    let merged = t.pull(2);
    assert_eq!(merged.summary.state, State::Merged);
    assert_eq!(merged.merged_by, "tester");
    assert!(!merged.head_exists);

    let error = t.gh.pull(&t.home(), 99, &t.cancel).unwrap_err();
    assert!(error.message.contains("no pull request #99"), "{error}");
}

fn pull_follows_every_page(t: Test) {
    let whole = t.pull(5);
    t.set("page", json!(1));
    assert_eq!(t.pull(5), whole);
}

fn files_of_a_pull_and_a_commit(t: Test) {
    let home = t.home();
    let (version, files) = t.gh.pull_files(&home, 5, &t.cancel).unwrap();
    assert_eq!(version, t.pull(5).head_commit);
    let names: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(names, ["src/export.rs", "src/main.rs", "README.md"]);
    assert!(files[0].lines.len() > 55);
    assert_eq!(files[0].lines[0].kind, LineKind::Note);
    assert_eq!(files[0].added as usize, files[0].lines.len() - 1);
    assert!(files[1].lines.iter().any(|l| l.kind == LineKind::Removed));

    let commit = t.pull(5).head_commit;
    assert_eq!(t.gh.commit_files(&home, &commit, &t.cancel).unwrap(), files);
    assert!(t.gh.commit_files(&home, "beef", &t.cancel).is_err());

    let note = |number| {
        let (_, files) = t.gh.pull_files(&home, number, &t.cancel).unwrap();
        let [Line { kind, text, .. }] = &files[0].lines[..] else {
            panic!("one note");
        };
        assert_eq!(*kind, LineKind::Note);
        (text.to_string(), files[0].old_path.clone())
    };
    assert!(note(2).0.contains("not a text file"));
    let (renamed, old) = note(1);
    assert!(renamed.contains("renamed"));
    assert_eq!(old.as_deref(), Some("src/files.rs"));
}

fn choices_and_branches(t: Test) {
    let home = t.home();
    let choices = t.gh.choices(&home, &t.cancel).unwrap();
    assert_eq!(choices.labels.len(), 4);
    assert_eq!(choices.people, ["tester", "maria", "sam", "lee"]);
    let branches = t.gh.branches(&home, &t.cancel).unwrap();
    assert!(branches.contains(&"feature/tags".to_owned()));

    // More than one page of them.
    let many: Vec<Value> = (0..150)
        .map(|n| json!({ "name": format!("l{n}"), "color": "000000" }))
        .collect();
    t.set("labels", json!(many));
    let choices = t.gh.choices(&home, &t.cancel).unwrap();
    assert_eq!(choices.labels.len(), 150);
}

fn comments_are_made_changed_and_deleted(t: Test) {
    let home = t.home();
    t.gh.comment(&home, 5, AWKWARD).unwrap();
    let mine = |pull: &Pull| match pull.events.last() {
        Some(Event::Comment(comment)) => comment.clone(),
        other => panic!("a comment, not {other:?}"),
    };
    let comment = mine(&t.pull(5));
    assert_eq!(comment.body, AWKWARD);
    assert_eq!(comment.author, "tester");

    t.gh.edit_comment(&comment, "Better").unwrap();
    let edited = mine(&t.pull(5));
    assert_eq!((edited.body.as_str(), edited.edited), ("Better", true));
    // What somebody else wrote in the meantime is not undone.
    let error = t.gh.edit_comment(&comment, "Best").unwrap_err();
    assert_eq!(error.problem, Problem::Refused, "{error}");
    assert_eq!(mine(&t.pull(5)).body, "Better");

    let before = t.pull(5).events.len();
    t.gh.delete_comment(&edited).unwrap();
    assert_eq!(t.pull(5).events.len(), before - 1);
    assert!(t.gh.delete_comment(&edited).is_err());
}

fn lines_are_commented_on(t: Test) {
    let home = t.home();
    let pull = t.pull(5);
    t.gh.comment_line(&home, &pull, &draft(20, AWKWARD))
        .unwrap();
    let pull_now = t.pull(5);
    let thread = &pull_now.threads[1];
    assert_eq!(thread.spot, Some(draft(20, "").spot));
    assert_eq!(thread.comments[0].body, AWKWARD);

    assert!(t.gh.reply(&thread.id, "And another thing").unwrap());
    t.gh.resolve(&thread.id, true).unwrap();
    let thread = t.pull(5).threads[1].clone();
    assert_eq!(thread.comments.len(), 2);
    assert!(thread.resolved && thread.can_resolve);

    t.gh.resolve(&thread.id, false).unwrap();
    t.gh.edit_comment(&thread.comments[1], "Never mind")
        .unwrap();
    let thread = t.pull(5).threads[1].clone();
    assert!(!thread.resolved);
    assert_eq!(thread.comments[1].body, "Never mind");
    for comment in &thread.comments {
        t.gh.delete_comment(comment).unwrap();
    }
    assert_eq!(t.pull(5).threads.len(), 1);

    let error =
        t.gh.comment_line(&home, &pull, &draft(999, "?"))
            .unwrap_err();
    assert!(
        error.message.contains("Line could not be resolved"),
        "{error}"
    );
}

fn reviews_are_sent(t: Test) {
    let home = t.home();
    let commit = t.pull(5).head_commit;
    let send = |verdict, body: &str, drafts: &[Draft]| {
        t.gh.review(&home, 5, &commit, verdict, body, drafts)
    };
    send(Verdict::Comment, "", &[draft(30, "Why?")]).unwrap();
    send(Verdict::ChangesWanted, AWKWARD, &[]).unwrap();
    let pull = t.pull(5);
    assert_eq!(pull.summary.decision, Decision::ChangesWanted);
    assert_eq!(pull.threads.len(), 2);
    // A review with nothing but a comment on a line is shown, with its thread.
    let reviews = pull.events.iter().filter_map(|event| match event {
        Event::Review { id, verdict, .. } => Some((id, *verdict)),
        _ => None,
    });
    let reviews: Vec<_> = reviews.collect();
    assert_eq!(reviews.len(), 3);
    assert_eq!(reviews[1].0, &pull.threads[1].review);
    assert_eq!(reviews[2].1, Verdict::ChangesWanted);

    send(Verdict::Approve, "", &[]).unwrap();
    assert_eq!(t.pull(5).summary.decision, Decision::Approved);
    let error = send(Verdict::Dismissed, "", &[]).unwrap_err();
    assert_eq!(error.problem, Problem::Refused);
}

fn a_new_pull_and_no_approving_of_ones_own(t: Test) {
    let home = t.home();
    let new = New {
        base: "main".into(),
        head: "feature/tags".into(),
        title: "Tags".into(),
        body: AWKWARD.into(),
        draft: true,
    };
    let number = t.gh.create(&home, &new).unwrap();
    assert_eq!(number, 6);
    assert_eq!(t.numbers(Filter::Open, "author:me"), [6]);
    let pull = t.pull(6);
    assert_eq!(pull.body, AWKWARD);
    assert!(pull.summary.draft);

    let error = t.gh.create(&home, &new).unwrap_err();
    assert!(error.message.contains("already exists"), "{error}");
    let error =
        t.gh.review(&home, 6, &pull.head_commit, Verdict::Approve, "", &[])
            .unwrap_err();
    assert_eq!(error.problem, Problem::Failed);
    assert!(
        error
            .message
            .contains("Can not approve your own pull request"),
        "{error}"
    );
}

fn merging_names_the_commit_that_was_seen(t: Test) {
    let home = t.home();
    let pull = t.pull(5);
    let mut old = pull.clone();
    old.head_commit = pull.commits[0].id.clone();
    let error = t.gh.merge(&home, &old, Way::Squash, "T", "B").unwrap_err();
    assert!(
        error.message.contains("Head branch was modified"),
        "{error}"
    );
    assert_eq!(t.pull(5).summary.state, State::Open);
    let error =
        t.gh.merge(&home, &t.pull(3), Way::Merge, "T", "")
            .unwrap_err();
    assert!(error.message.contains("not mergeable"), "{error}");

    t.gh.merge(&home, &pull, Way::Squash, "Export as PDF", AWKWARD)
        .unwrap();
    let merged = t.pull(5);
    assert_eq!(merged.summary.state, State::Merged);
    assert_eq!(merged.merged_by, "tester");
    assert_eq!(said(&merged), ["merged this into main"]);
    let call = t.called("PUT").pop().unwrap();
    assert!(call.contains(r#""merge_method":"squash""#), "{call}");
    assert!(call.contains("commit_title") && call.contains(&pull.head_commit));
}

fn a_rebase_has_no_message(t: Test) {
    let home = t.home();
    let pull = t.pull(5);
    t.gh.merge(&home, &pull, Way::Rebase, "T", "B").unwrap();
    let call = t.called("PUT").pop().unwrap();
    assert!(
        call.contains("rebase") && !call.contains("commit_"),
        "{call}"
    );
}

fn the_branch_is_deleted_only_as_seen(t: Test) {
    let pull = t.pull(5);
    let refused = |pull: &Pull| {
        let error = t.gh.delete_head(pull).unwrap_err();
        assert_eq!(error.problem, Problem::Refused, "{error}");
        error.message
    };

    t.set(
        "branches",
        json!({ "main": "1", "export": "somebody pushed" }),
    );
    assert!(refused(&pull).contains("has changed"));

    let mut default = pull.clone();
    default.summary.head = "main".into();
    assert!(refused(&default).contains("default branch"));
    let mut gone = pull.clone();
    gone.head_repo.clear();
    refused(&gone);
    assert_eq!(t.called("DELETE"), [""; 0]);

    t.set(
        "branches",
        json!({ "main": "1", "export": pull.head_commit }),
    );
    // GitHub would close the ones that go into it.
    t.gh.set_base(&t.home(), 3, "export").unwrap();
    assert!(refused(&pull).contains("#3"));
    t.gh.set_base(&t.home(), 3, "main").unwrap();
    t.gh.delete_head(&pull).unwrap();
    assert_eq!(
        t.called("DELETE"),
        ["DELETE repos/tester/notes-app/git/refs/heads/export null"]
    );
    let now = t.pull(5);
    assert!(!now.head_exists);
    assert_eq!(said(&now), ["deleted the branch export"]);
}

fn the_head_is_brought_up_to_date(t: Test) {
    let home = t.home();
    let pull = t.pull(5);
    t.gh.update_head(&home, &pull).unwrap();
    let now = t.pull(5);
    assert_ne!(now.head_commit, pull.head_commit);
    assert_eq!(now.commits.len(), 3);
    assert!(t.gh.update_head(&home, &pull).is_err());
}

fn closing_drafts_titles_and_bases(t: Test) {
    let home = t.home();
    t.gh.set_open(&home, 5, false).unwrap();
    assert_eq!(t.pull(5).summary.state, State::Closed);
    // The list shows it at once.
    assert_eq!(t.numbers(Filter::Closed, ""), [5, 1]);
    t.gh.set_open(&home, 5, true).unwrap();
    assert!(t.gh.set_open(&home, 2, true).is_err());

    let pull = t.pull(5);
    t.gh.set_draft(&pull, true).unwrap();
    assert!(t.pull(5).summary.draft);
    t.gh.set_draft(&pull, false).unwrap();
    let was = [pull.summary.title.as_str(), pull.body.as_str()];
    t.gh.edit(&home, 5, was, ["PDF export", was[1]]).unwrap();
    assert!(!t.called("PATCH").last().unwrap().contains("\"body\""));
    // The title is another one by now.
    let error = t.gh.edit(&home, 5, was, ["Mine", AWKWARD]).unwrap_err();
    assert_eq!(error.problem, Problem::Refused, "{error}");
    t.gh.edit(&home, 5, ["PDF export", was[1]], ["PDF export", AWKWARD])
        .unwrap();
    t.gh.set_base(&home, 5, "sync").unwrap();
    assert!(t.gh.set_base(&home, 5, "nowhere").is_err());

    let now = t.pull(5);
    assert_eq!(now.summary.title, "PDF export");
    assert_eq!(now.body, AWKWARD);
    assert_eq!(now.summary.base, "sync");
    assert_eq!(
        said(&now),
        [
            "closed this",
            "reopened this",
            "turned this into a draft",
            "marked this as ready for review",
            "renamed this from \"Export notes as PDF\" to \"PDF export\"",
            "changed the base branch from main to sync",
        ]
    );
}

fn labels_assignees_and_reviewers(t: Test) {
    let home = t.home();
    let names = |pull: &Pull| {
        let labels = pull.summary.labels.iter();
        labels.map(|l| l.name.clone()).collect::<Vec<_>>()
    };
    t.gh.set_label(&home, 5, "area/ui", true).unwrap();
    t.gh.set_label(&home, 5, "needs docs", false).unwrap();
    assert_eq!(names(&t.pull(5)), ["feature", "area/ui"]);
    t.gh.set_label(&home, 5, "area/ui", false).unwrap();
    assert_eq!(names(&t.pull(5)), ["feature"]);

    t.gh.set_assignee(&home, 5, "lee", true).unwrap();
    t.gh.set_asked(&home, 5, "sam", true).unwrap();
    t.gh.set_asked(&home, 5, "tester/core", true).unwrap();
    let pull = t.pull(5);
    assert_eq!(pull.assignees, ["lee"]);
    assert_eq!(pull.asked, ["sam", "tester/core"]);
    assert!(said(&pull).contains(&"asked tester/core for a review"));
    assert!(said(&pull).contains(&"assigned lee"));

    t.gh.set_assignee(&home, 5, "lee", false).unwrap();
    t.gh.set_asked(&home, 5, "sam", false).unwrap();
    t.gh.set_asked(&home, 5, "tester/core", false).unwrap();
    let pull = t.pull(5);
    assert!(pull.assignees.is_empty() && pull.asked.is_empty());
    assert!(t.gh.set_asked(&home, 5, "maria", true).is_err());
}

fn merging_by_itself(t: Test) {
    let pull = t.pull(5);
    t.gh.merge_later(&pull, Way::Squash, "My title", "My text")
        .unwrap();
    assert_eq!(t.pull(5).auto_merge, Some(Way::Squash));
    let state = std::fs::read_to_string(t.folder.join("fake-gh.json")).unwrap();
    assert!(state.contains("My title") && state.contains("My text"));
    t.gh.stop_merge_later(&pull).unwrap();
    assert_eq!(t.pull(5).auto_merge, None);
    assert_eq!(t.called("mutation").len(), 2);
}

fn what_may_not_be_seen_is_left_out(t: Test) {
    let home = t.home();
    let whole = t.pull(5);
    t.set("trouble", json!("partial"));
    assert_eq!(t.gh.pull(&home, 5, &t.cancel).unwrap(), whole);
    t.set("trouble", json!("no-threads"));
    let missing = t.gh.pull(&home, 5, &t.cancel).unwrap().missing;
    assert_eq!(missing, "It took too long", "the user has to know");
    t.set("trouble", json!("partial"));
    assert_eq!(t.numbers_of(&home, ""), [5, 4, 3]);
    assert_eq!(t.numbers_of(&home, "dark"), [4]);
    // A change must have no complaint at all.
    let error = t.gh.reply("PRRT_1", "x").unwrap_err();
    assert!(
        error.message.contains("You may not see this team"),
        "{error}"
    );
    // And with nothing usable, the complaint is the answer.
    let error = t.gh.pull(&home, 99, &t.cancel).unwrap_err();
    assert!(
        error.message.contains("You may not see this team"),
        "{error}"
    );
}

impl Test {
    /// Open ones, without asking for the repo again.
    fn numbers_of(&self, home: &Home, search: &str) -> Vec<u64> {
        let page = self
            .gh
            .list(home, Filter::Open, search, None, &self.cancel)
            .expect("list");
        page.pulls.iter().map(|p| p.number).collect()
    }
}

fn troubles_are_told_in_plain_words(t: Test) {
    let home = t.home();
    let failure = |trouble: &str| {
        t.set("trouble", json!(trouble));
        let error = t.gh.home(&t.cancel).unwrap_err();
        assert_eq!(error.problem, Problem::Failed);
        error.message
    };
    assert!(failure("no-remote").contains("no remote on GitHub"));
    assert!(failure("signed-out").contains("`gh auth login`"));

    // GraphQL says no while `gh` says all is well.
    t.set("trouble", json!("graphql"));
    let error = t.gh.pull(&home, 5, &t.cancel).unwrap_err();
    assert_eq!(error.message, "Something went wrong");
    assert!(t.gh.reply("PRRT_1", "x").is_err());
}

fn cancelling_stops_the_waiting(t: Test) {
    t.set("trouble", json!("slow"));
    let start = Instant::now();
    let cancel = Cancel::default();
    let other = cancel.clone();
    let stopper = thread::spawn(move || {
        thread::sleep(Duration::from_millis(500));
        other.cancel();
    });
    let error = t.gh.home(&cancel).unwrap_err();
    stopper.join().unwrap();
    assert_eq!(error.problem, Problem::Cancelled);
    // And nothing more is started.
    let error = t.gh.home(&cancel).unwrap_err();
    assert_eq!(error.problem, Problem::Cancelled);
    assert!(start.elapsed() < Duration::from_secs(15));
}

macro_rules! tests {
    ($($test:ident),* $(,)?) => {
        [$((stringify!($test), $test as fn(Test))),*]
    };
}

fn main() {
    fake_gh::answer_if_asked();
    let root = std::env::temp_dir().join(format!("gitnewton-pulls-{}", std::process::id()));
    fake_gh::start(&root);

    let tests = tests![
        home_says_what_may_be_done,
        list_filters_and_searches,
        list_comes_in_pages,
        pull_has_everything,
        pull_follows_every_page,
        files_of_a_pull_and_a_commit,
        choices_and_branches,
        comments_are_made_changed_and_deleted,
        lines_are_commented_on,
        reviews_are_sent,
        a_new_pull_and_no_approving_of_ones_own,
        merging_names_the_commit_that_was_seen,
        a_rebase_has_no_message,
        the_branch_is_deleted_only_as_seen,
        the_head_is_brought_up_to_date,
        closing_drafts_titles_and_bases,
        labels_assignees_and_reviewers,
        merging_by_itself,
        what_may_not_be_seen_is_left_out,
        troubles_are_told_in_plain_words,
        cancelling_stops_the_waiting,
    ];
    // A word on the command line runs only the tests with it in their names.
    let wanted = std::env::args().nth(1).unwrap_or_default();
    let failed: usize = thread::scope(|scope| {
        let running: Vec<_> = tests
            .iter()
            .filter(|(name, _)| name.contains(&wanted))
            .map(|&(name, test)| {
                let folder = root.join(name);
                let run = scope.spawn(move || test(Test::new(&folder)));
                (name, run)
            })
            .collect();
        running
            .into_iter()
            .map(|(name, run)| {
                let ok = run.join().is_ok();
                println!("test {name} ... {}", if ok { "ok" } else { "FAILED" });
                usize::from(!ok)
            })
            .sum()
    });
    let _ = fs::remove_dir_all(&root);
    if failed > 0 {
        println!("{failed} failed");
        exit(1);
    }
}
