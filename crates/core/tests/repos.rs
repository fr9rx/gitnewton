//! Every action, on throwaway repos in the temporary folder. Remotes are local folders.
//! The user's own Git settings are switched off.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    thread,
    time::{Duration, Instant},
};

use gitnewton_core::{
    git::{Cancel, Git, Problem},
    layout::layout,
    read::{Change, Kind, Local, Repo},
    recent,
};

static COUNT: AtomicU32 = AtomicU32::new(0);

/// A folder that is deleted at the end of the test.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("gitnewton-test-{}-{number}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        fs::create_dir_all(&folder).unwrap();
        // Git answers with the real path.
        Self(folder)
    }

    fn git(&self, folder: &str) -> Git {
        let folder = self.0.join(folder);
        fs::create_dir_all(&folder).unwrap();
        let config = self.0.join("config");
        if !config.exists() {
            fs::write(
                &config,
                "[user]\nname = Tester\nemail = tester@example.com\n[init]\ndefaultBranch = main\n\
                 [core]\nautocrlf = false\n[protocol \"file\"]\nallow = always\n",
            )
            .unwrap();
        }
        Git::new(folder)
            .env("GIT_CONFIG_GLOBAL", &config)
            .env("GIT_CONFIG_NOSYSTEM", "1")
    }

    /// A new repo with one commit.
    fn repo(&self, folder: &str) -> Repo {
        let git = self.git(folder);
        git.write(["init", "--quiet"]).run().unwrap();
        let repo = Repo::open_with(git).unwrap();
        commit(&repo, "a.txt", "one\ntwo\nthree\n", "First");
        repo
    }

    /// A repo, its remote, and a second clone that plays a colleague.
    fn team(&self) -> (Repo, Repo) {
        let ours = self.repo("ours");
        let remote = self.git("remote.git");
        remote.write(["init", "--quiet", "--bare"]).run().unwrap();
        let url = self.0.join("remote.git").display().to_string();
        ours.git
            .write(["remote", "add", "origin", &url])
            .run()
            .unwrap();
        ours.push(&local(&ours, "main"), &Cancel::default())
            .unwrap();
        let theirs = self.git("theirs");
        theirs.write(["clone", "--quiet", &url, "."]).run().unwrap();
        (ours, Repo::open_with(theirs).unwrap())
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write(repo: &Repo, file: &str, text: &str) {
    let path = repo.folder().join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn text(repo: &Repo, file: &str) -> String {
    fs::read_to_string(repo.folder().join(file)).unwrap()
}

fn commit(repo: &Repo, file: &str, content: &str, message: &str) {
    write(repo, file, content);
    repo.stage(&changes(repo)).unwrap();
    repo.commit(message).unwrap();
}

fn changes(repo: &Repo) -> Vec<Change> {
    repo.status(&Cancel::default()).unwrap().changes
}

fn change(repo: &Repo, path: &str) -> Change {
    let all = changes(repo);
    let found = all.iter().find(|change| change.path == path);
    found
        .unwrap_or_else(|| panic!("{path} is not in {all:?}"))
        .clone()
}

fn local(repo: &Repo, name: &str) -> Local {
    let refs = repo.refs(&Cancel::default()).unwrap();
    refs.locals.into_iter().find(|b| b.name == name).unwrap()
}

fn head(repo: &Repo) -> String {
    repo.resolve("HEAD").unwrap().unwrap()
}

/// The remote's own idea of a branch.
fn on_remote(temp: &Temp, branch: &str) -> String {
    let git = temp.git("remote.git");
    let name = format!("refs/heads/{branch}");
    git.read(["rev-parse", &name]).text().unwrap().trim().into()
}

#[test]
fn staging_and_unstaging() {
    let temp = Temp::new();
    let repo = temp.repo("r");
    write(&repo, "a.txt", "one\n2\nthree\n");
    write(&repo, "new [o]ther.txt", "x\n");
    write(&repo, "new other.txt", "y\n");
    // A pattern in a name must not match other files.
    repo.stage(&[change(&repo, "new [o]ther.txt")]).unwrap();
    assert_eq!(change(&repo, "new [o]ther.txt").staged, Some(Kind::Added));
    assert_eq!(
        change(&repo, "new other.txt").unstaged,
        Some(Kind::Untracked)
    );
    repo.stage(&changes(&repo)).unwrap();
    assert!(
        changes(&repo)
            .iter()
            .all(|c| c.staged.is_some() && c.unstaged.is_none())
    );
    repo.unstage(&[change(&repo, "a.txt")]).unwrap();
    assert_eq!(change(&repo, "a.txt").unstaged, Some(Kind::Modified));
    assert_eq!(change(&repo, "a.txt").staged, None);
    assert_eq!(
        text(&repo, "a.txt"),
        "one\n2\nthree\n",
        "the file stays as it is"
    );
}

#[test]
fn staging_deleted_and_renamed_files() {
    let temp = Temp::new();
    let repo = temp.repo("r");
    fs::rename(repo.folder().join("a.txt"), repo.folder().join("b.txt")).unwrap();
    repo.stage(&changes(&repo)).unwrap();
    let renamed = change(&repo, "b.txt");
    assert_eq!(renamed.staged, Some(Kind::Renamed));
    assert_eq!(renamed.old_path.as_deref(), Some("a.txt"));
    repo.unstage(&[renamed]).unwrap();
    assert_eq!(change(&repo, "a.txt").unstaged, Some(Kind::Deleted));
    assert_eq!(change(&repo, "b.txt").unstaged, Some(Kind::Untracked));
}

#[test]
fn the_first_commit_of_a_new_repo() {
    let temp = Temp::new();
    let git = temp.git("r");
    git.write(["init", "--quiet"]).run().unwrap();
    let repo = Repo::open_with(git).unwrap();
    let empty = repo.snapshot(100, &Cancel::default()).unwrap();
    assert!(empty.log.is_empty() && empty.status.commit.is_none());
    assert!(layout(&empty).tree.commits.is_empty());

    write(&repo, "x", "x\n");
    repo.stage(&changes(&repo)).unwrap();
    repo.unstage(&changes(&repo)).unwrap();
    assert_eq!(change(&repo, "x").unstaged, Some(Kind::Untracked));
    repo.stage(&changes(&repo)).unwrap();
    repo.commit("# Not a comment\n\nMore about it").unwrap();
    let message = repo
        .commit_message(&head(&repo), &Cancel::default())
        .unwrap();
    assert_eq!(message, "# Not a comment\n\nMore about it");
    assert!(changes(&repo).is_empty());
}

#[test]
fn a_commit_needs_a_message_and_something_staged() {
    let temp = Temp::new();
    let repo = temp.repo("r");
    assert_eq!(repo.commit("  \n").unwrap_err().problem, Problem::Refused);
    let error = repo.commit("Nothing").unwrap_err();
    assert_eq!(error.problem, Problem::Failed);
    assert!(error.message.contains("nothing to commit"), "{error}");
}

#[test]
fn diffs_of_changes_and_commits() {
    let temp = Temp::new();
    let repo = temp.repo("r");
    let cancel = Cancel::default();
    write(&repo, "a.txt", "one\n2\nthree\n");
    write(&repo, "-new.txt", "x\ny\n");
    let show = |change: &Change, staged| -> Vec<String> {
        let lines = repo.change_diff(change, staged, &cancel).unwrap();
        let lines = lines.iter().filter(|l| l.number > 0);
        lines.map(|l| format!("{:?} {}", l.kind, l.text)).collect()
    };
    assert_eq!(
        show(&change(&repo, "a.txt"), false),
        ["Same one", "Removed two", "Added 2", "Same three"]
    );
    assert_eq!(
        show(&change(&repo, "-new.txt"), false),
        ["Added x", "Added y"]
    );
    repo.stage(&changes(&repo)).unwrap();
    assert_eq!(show(&change(&repo, "a.txt"), true).len(), 4);
    repo.commit("Second").unwrap();

    let files = repo.commit_files(&head(&repo), &cancel).unwrap();
    assert_eq!(files.len(), 2);
    let file = files.iter().find(|f| f.path == "a.txt").unwrap();
    assert_eq!((file.added, file.removed), (1, 1));
    let diff = repo.commit_diff(&head(&repo), file, &cancel).unwrap();
    assert_eq!(diff.iter().filter(|l| l.number > 0).count(), 4);
}

#[test]
fn a_merge_shows_what_it_brought_in() {
    let temp = Temp::new();
    let repo = temp.repo("r");
    repo.create_branch("topic", None).unwrap();
    commit(&repo, "t.txt", "t\n", "Topic");
    repo.switch("main").unwrap();
    commit(&repo, "m.txt", "m\n", "Main");
    repo.git
        .write(["merge", "--quiet", "--no-edit", "topic"])
        .run()
        .unwrap();
    let files = repo.commit_files(&head(&repo), &Cancel::default()).unwrap();
    assert_eq!(
        files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
        ["t.txt"]
    );

    let tree = layout(&repo.snapshot(100, &Cancel::default()).unwrap()).tree;
    assert_eq!((tree.commits.len(), tree.branches.len()), (4, 2));
    assert_eq!(tree.branches[0].name, "main");
}

#[test]
fn creating_and_switching_branches() {
    let temp = Temp::new();
    let repo = temp.repo("r");
    let first = head(&repo);
    commit(&repo, "a.txt", "changed\n", "Second");
    repo.create_branch("topic/a", Some(&first)).unwrap();
    assert_eq!(head(&repo), first);
    for bad in ["", "a b", "-x", "@{-1}", "a..b", "a~1"] {
        let error = repo.create_branch(bad, None).unwrap_err();
        assert_eq!(error.problem, Problem::Refused, "{bad}");
    }
    assert!(
        repo.create_branch("topic/a", None).is_err(),
        "it exists already"
    );

    // Git protects uncommitted work when switching.
    write(&repo, "a.txt", "not committed\n");
    assert!(repo.switch("main").is_err());
    assert_eq!(text(&repo, "a.txt"), "not committed\n");
    let status = repo.status(&Cancel::default()).unwrap();
    assert_eq!(status.branch.as_deref(), Some("topic/a"));
}

#[test]
fn fetch_pull_and_push() {
    let temp = Temp::new();
    let (ours, theirs) = temp.team();
    let cancel = Cancel::default();
    let up = local(&ours, "main").upstream.unwrap();
    assert_eq!(
        (up.ahead, up.behind),
        (0, 0),
        "the first push sets the upstream"
    );

    commit(&theirs, "b.txt", "b\n", "Theirs");
    theirs.push(&local(&theirs, "main"), &cancel).unwrap();
    ours.fetch(&cancel).unwrap();
    assert_eq!(local(&ours, "main").upstream.unwrap().behind, 1);
    ours.pull(&cancel).unwrap();
    assert_eq!(head(&ours), head(&theirs));

    // Both sides have work: pulling merges.
    commit(&theirs, "c.txt", "c\n", "Theirs again");
    theirs.push(&local(&theirs, "main"), &cancel).unwrap();
    commit(&ours, "d.txt", "d\n", "Ours");
    let refused = ours.push(&local(&ours, "main"), &cancel).unwrap_err();
    assert_eq!(refused.problem, Problem::Failed);
    ours.pull(&cancel).unwrap();
    ours.push(&local(&ours, "main"), &cancel).unwrap();
    assert_eq!(on_remote(&temp, "main"), head(&ours));

    // A branch that only the remote has.
    theirs.create_branch("topic", None).unwrap();
    commit(&theirs, "t.txt", "t\n", "Topic");
    theirs.push(&local(&theirs, "topic"), &cancel).unwrap();
    ours.fetch(&cancel).unwrap();
    ours.switch_to_remote("origin/topic").unwrap();
    assert_eq!(head(&ours), head(&theirs));
    assert!(local(&ours, "topic").upstream.is_some());
}

#[test]
fn a_conflict_is_shown_and_can_be_committed_once_solved() {
    let temp = Temp::new();
    let (ours, theirs) = temp.team();
    let cancel = Cancel::default();
    commit(&theirs, "a.txt", "theirs\n", "Theirs");
    theirs.push(&local(&theirs, "main"), &cancel).unwrap();
    commit(&ours, "a.txt", "ours\n", "Ours");
    assert!(ours.pull(&cancel).is_err());
    let status = ours.status(&cancel).unwrap();
    assert!(status.merging);
    assert_eq!(status.changes[0].unstaged, Some(Kind::Conflict));
    assert_eq!(
        ours.plan_discard(&status.changes).unwrap_err().problem,
        Problem::Refused
    );

    write(&ours, "a.txt", "both\n");
    ours.stage(&changes(&ours)).unwrap();
    ours.commit("Merge both").unwrap();
    assert!(!ours.status(&cancel).unwrap().merging);
    let log = ours.snapshot(10, &cancel).unwrap().log;
    assert_eq!(log[0].parents.len(), 2);
}

#[test]
fn pushing_without_a_remote_says_so() {
    let temp = Temp::new();
    let repo = temp.repo("r");
    let error = repo
        .push(&local(&repo, "main"), &Cancel::default())
        .unwrap_err();
    assert_eq!(error.problem, Problem::Refused);
}

#[test]
fn force_push_shows_what_it_replaces_and_does_it() {
    let temp = Temp::new();
    let (ours, _) = temp.team();
    let cancel = Cancel::default();
    commit(&ours, "b.txt", "b\n", "Will be replaced");
    ours.push(&local(&ours, "main"), &cancel).unwrap();
    let old = head(&ours);
    let args = ["commit", "--quiet", "--amend", "--message=Better"];
    ours.git.write(args).run().unwrap();

    let plan = ours.plan_force_push(&local(&ours, "main")).unwrap();
    assert_eq!(plan.expected, old);
    assert_eq!(plan.lost.len(), 1);
    assert_eq!(plan.lost[0].message, "Will be replaced");
    assert_eq!(on_remote(&temp, "main"), old, "looking changes nothing");
    ours.force_push(&plan, &cancel).unwrap();
    assert_eq!(on_remote(&temp, "main"), head(&ours));
}

#[test]
fn force_push_refuses_when_someone_else_has_pushed() {
    let temp = Temp::new();
    let (ours, theirs) = temp.team();
    let cancel = Cancel::default();
    let args = ["commit", "--quiet", "--amend", "--message=Ours"];
    ours.git.write(args).run().unwrap();
    let plan = ours.plan_force_push(&local(&ours, "main")).unwrap();

    commit(&theirs, "b.txt", "b\n", "Theirs");
    theirs.push(&local(&theirs, "main"), &cancel).unwrap();
    // Even a fetch in between must not make it go through.
    ours.fetch(&cancel).unwrap();
    assert!(ours.force_push(&plan, &cancel).is_err());
    assert_eq!(on_remote(&temp, "main"), head(&theirs));

    // The same when our own branch has moved.
    let plan = ours.plan_force_push(&local(&ours, "main")).unwrap();
    commit(&ours, "c.txt", "c\n", "One more");
    let error = ours.force_push(&plan, &cancel).unwrap_err();
    assert_eq!(error.problem, Problem::Refused);
    assert_eq!(on_remote(&temp, "main"), head(&theirs));
}

#[test]
fn deleting_a_branch_shows_what_is_lost() {
    let temp = Temp::new();
    let repo = temp.repo("r");
    repo.create_branch("topic", None).unwrap();
    commit(&repo, "t.txt", "t\n", "Only here");
    let error = repo.plan_delete_branch("topic", Some("main")).unwrap_err();
    assert_eq!(error.problem, Problem::Refused, "not the current branch");
    repo.switch("main").unwrap();

    let plan = repo.plan_delete_branch("topic", Some("main")).unwrap();
    assert!(!plan.merged);
    assert_eq!(plan.lost.len(), 1);
    assert_eq!(plan.lost[0].message, "Only here");

    // It moves on after the user looked.
    repo.switch("topic").unwrap();
    commit(&repo, "t.txt", "more\n", "More");
    repo.switch("main").unwrap();
    assert_eq!(
        repo.delete_branch(&plan).unwrap_err().problem,
        Problem::Refused
    );
    assert!(repo.resolve("refs/heads/topic").unwrap().is_some());

    let plan = repo.plan_delete_branch("topic", Some("main")).unwrap();
    assert_eq!(plan.lost.len(), 2);
    repo.delete_branch(&plan).unwrap();
    assert!(repo.resolve("refs/heads/topic").unwrap().is_none());

    // A merged one loses nothing.
    repo.create_branch("done", None).unwrap();
    repo.switch("main").unwrap();
    let plan = repo.plan_delete_branch("done", Some("main")).unwrap();
    assert!(plan.merged && plan.lost.is_empty());
}

#[test]
fn discarding_loses_exactly_what_was_shown() {
    let temp = Temp::new();
    let repo = temp.repo("r");
    write(&repo, "a.txt", "one\nstaged\nthree\n");
    repo.stage(&changes(&repo)).unwrap();
    write(&repo, "a.txt", "one\nstaged\nthree\nnot staged\n");
    write(&repo, "new.txt", "x\ny\n");
    write(&repo, "other.txt", "stays\n");

    let picked = [change(&repo, "a.txt"), change(&repo, "new.txt")];
    let plan = repo.plan_discard(&picked).unwrap();
    assert_eq!((plan.files[0].added, plan.files[0].removed), (1, 0));
    assert!(!plan.files[0].deletes);
    assert!(plan.files[1].deletes);
    assert_eq!(plan.files[1].added, 2);
    repo.discard(&plan).unwrap();
    assert_eq!(
        text(&repo, "a.txt"),
        "one\nstaged\nthree\n",
        "what is staged stays"
    );
    assert!(!repo.folder().join("new.txt").exists());
    assert_eq!(text(&repo, "other.txt"), "stays\n");
}

#[test]
fn discarding_refuses_when_a_file_changed_after_looking() {
    let temp = Temp::new();
    let repo = temp.repo("r");
    write(&repo, "a.txt", "changed\n");
    write(&repo, "new.txt", "x\n");
    let plan = repo.plan_discard(&changes(&repo)).unwrap();
    write(&repo, "new.txt", "x\nimportant\n");
    let error = repo.discard(&plan).unwrap_err();
    assert_eq!(error.problem, Problem::Refused);
    assert_eq!(
        text(&repo, "a.txt"),
        "changed\n",
        "nothing at all is discarded"
    );
    assert_eq!(text(&repo, "new.txt"), "x\nimportant\n");
}

#[test]
fn a_deleted_file_comes_back() {
    let temp = Temp::new();
    let repo = temp.repo("r");
    fs::remove_file(repo.folder().join("a.txt")).unwrap();
    let plan = repo.plan_discard(&changes(&repo)).unwrap();
    repo.discard(&plan).unwrap();
    assert_eq!(text(&repo, "a.txt"), "one\ntwo\nthree\n");
}

#[test]
fn opening_folders() {
    let temp = Temp::new();
    let repo = temp.repo("r");
    write(&repo, "deep/er/x", "x");
    let inside = Repo::open_with(repo.git.at(repo.folder().join("deep/er"))).unwrap();
    assert_eq!(inside.folder(), repo.folder());
    assert_eq!(inside.name(), "r");
    // Stops Git from finding a repo further up.
    let plain = temp.git("plain").env("GIT_CEILING_DIRECTORIES", &temp.0);
    assert_eq!(Repo::open_with(plain).unwrap_err().problem, Problem::Failed);
    let missing = Repo::open(Path::new("no/such/folder")).unwrap_err();
    assert_eq!(missing.problem, Problem::Refused);
}

#[test]
fn a_shallow_clone_has_a_tree() {
    let temp = Temp::new();
    let repo = temp.repo("r");
    for number in 0..5 {
        commit(&repo, "a.txt", &format!("{number}\n"), "More");
    }
    let clone = temp.git("shallow");
    let url = format!(
        "file://{}",
        repo.folder().display().to_string().replace('\\', "/")
    );
    let args = ["clone", "--quiet", "--depth=2", &url, "."];
    clone.write(args).run().unwrap();
    let shallow = Repo::open_with(clone).unwrap();
    let snapshot = shallow.snapshot(100, &Cancel::default()).unwrap();
    assert_eq!(snapshot.log.len(), 2);
    assert!(!snapshot.more);
    let oldest = &snapshot.log[1].id;
    assert!(
        !shallow
            .commit_files(oldest, &Cancel::default())
            .unwrap()
            .is_empty()
    );
    assert_eq!(layout(&snapshot).tree.commits.len(), 2);
}

#[test]
fn a_checked_out_commit_without_a_branch() {
    let temp = Temp::new();
    let repo = temp.repo("r");
    let first = head(&repo);
    commit(&repo, "a.txt", "2\n", "Second");
    let args = ["switch", "--quiet", "--detach", &first];
    repo.git.write(args).run().unwrap();
    let snapshot = repo.snapshot(100, &Cancel::default()).unwrap();
    assert_eq!(snapshot.status.branch, None);
    let tree = layout(&snapshot).tree;
    let here = tree
        .marks
        .iter()
        .find(|m| m.text == "You are here")
        .unwrap();
    assert_eq!(tree.commits[here.commit].id, first);
}

#[test]
fn long_histories_come_in_parts_and_tags_are_marked() {
    let temp = Temp::new();
    let repo = temp.repo("r");
    for number in 0..6 {
        commit(
            &repo,
            "a.txt",
            &format!("{number}\n"),
            &format!("Commit {number}"),
        );
    }
    repo.git.write(["tag", "v1"]).run().unwrap();
    let args = ["tag", "--annotate", "--message=Two", "v2", "HEAD~1"];
    repo.git.write(args).run().unwrap();
    let part = repo.snapshot(3, &Cancel::default()).unwrap();
    assert!(part.more);
    assert_eq!(part.log.len(), 3);
    let tree = layout(&part).tree;
    assert!(tree.commits[0].goes_on);
    let marks: Vec<_> = tree.marks.iter().map(|m| m.text.as_str()).collect();
    assert!(marks.contains(&"v1") && marks.contains(&"v2"));
    assert!(!repo.snapshot(7, &Cancel::default()).unwrap().more);
}

#[test]
fn cancelling_stops_git_at_once() {
    let temp = Temp::new();
    let repo = temp.repo("r");
    // An alias that would take a minute, and starts another program for it.
    let args = ["config", "alias.slow", "!sleep 60"];
    repo.git.write(args).run().unwrap();
    let cancel = Cancel::default();
    let stop = cancel.clone();
    let started = Instant::now();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(400));
        stop.cancel();
    });
    let error = repo
        .git
        .write(["slow"])
        .cancel(&cancel)
        .run()
        .err()
        .unwrap();
    assert_eq!(error.problem, Problem::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn reading_takes_no_locks_and_changes_nothing() {
    let temp = Temp::new();
    let repo = temp.repo("r");
    write(&repo, "a.txt", "changed\n");
    // As if the user's own Git were busy.
    let lock = repo.folder().join(".git/index.lock");
    fs::write(&lock, "").unwrap();
    let before = fs::read(repo.folder().join(".git/index")).unwrap();
    let snapshot = repo.snapshot(100, &Cancel::default()).unwrap();
    assert_eq!(snapshot.status.changes.len(), 1);
    assert_eq!(fs::read(repo.folder().join(".git/index")).unwrap(), before);
    assert!(
        repo.stage(&snapshot.status.changes).is_err(),
        "writing has to wait"
    );
}

#[test]
fn recent_repos_are_remembered_newest_first() {
    let temp = Temp::new();
    let file = temp.0.join("settings/recent.txt");
    let (a, b) = (temp.0.join("a"), temp.0.join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    assert!(recent::load(&file).is_empty());
    for folder in [&a, &b, &a] {
        recent::remember(&file, folder).unwrap();
    }
    assert_eq!(recent::load(&file), [a.clone(), b.clone()]);
    fs::remove_dir(&a).unwrap();
    assert_eq!(recent::load(&file), [b]);
}
