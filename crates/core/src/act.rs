//! Everything that changes a repo.
//!
//! Actions that can lose work come in two parts. The first part only looks, and returns
//! exactly what would be lost, for the user to read. The second part takes that same
//! value, checks that nothing changed in the meantime, and then does it.

use std::{
    fs,
    path::{Component, Path, PathBuf},
};

use crate::{
    diff::{self, Line, LineKind},
    git::{Cancel, Error, Problem, Result, lossy},
    read::{Change, Kind, Local, LogEntry, Repo, Status, short},
};

/// How many lost commits are listed.
const MOST_LISTED: usize = 200;

/// A file with something in it that would be gone.
#[derive(Clone, Debug)]
pub struct LostFile {
    pub change: Change,
    pub added: u32,
    pub removed: u32,
    /// The file is not in Git at all, so it is deleted for good.
    pub deletes: bool,
    /// The content the user saw: a diff, or the file itself.
    seen: Vec<u8>,
}

/// The lines that would be lost, file by file.
pub fn lost_lines(files: &[LostFile]) -> Vec<Line> {
    let mut lines = Vec::new();
    for file in files {
        lines.push(Line::note(file.change.path.as_str()));
        if !file.deletes {
            // All but the line numbers of the hunks.
            let is_shown =
                |line: &Line| line.kind != LineKind::Note || !line.text.starts_with("@@");
            lines.extend(diff::parse(&file.seen).into_iter().filter(is_shown));
        } else if file.seen.contains(&0) {
            lines.push(Line::note(
                "This is not a text file, so there are no lines to show",
            ));
        } else {
            let text = lossy(&file.seen);
            lines.extend(text.lines().enumerate().map(|(index, text)| Line {
                number: index as u32 + 1,
                kind: LineKind::Added,
                text: text.replace('\t', "    ").into(),
            }));
        }
    }
    lines
}

// ---- files and commits

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Stage,
    Unstage,
}

impl Step {
    /// Whether this step throws away a version of the file that is only in the index.
    pub fn loses_staged(self, change: &Change) -> bool {
        if change.submodule {
            // Its commits are kept in the submodule.
            return false;
        }
        match self {
            // The file is gone from the folder, so staging that removes the last copy.
            Self::Stage => change.staged.is_some() && change.unstaged == Some(Kind::Deleted),
            // The folder has another version by now.
            Self::Unstage => change.staged.is_some() && change.unstaged.is_some(),
        }
    }
}

/// What staging or unstaging would lose.
#[derive(Clone, Debug)]
pub struct DropStaged {
    pub step: Step,
    pub changes: Vec<Change>,
    /// The staged versions that exist nowhere else.
    pub files: Vec<LostFile>,
}

impl Repo {
    pub fn stage(&self, changes: &[Change]) -> Result<()> {
        self.refuse_to_lose_staged(changes, Step::Stage)?;
        self.with_paths(&["add", "--all"], changes, false)
    }

    /// Takes changes out of the next commit. The files themselves stay as they are.
    pub fn unstage(&self, changes: &[Change]) -> Result<()> {
        self.refuse_to_lose_staged(changes, Step::Unstage)?;
        self.with_paths(&["reset", "--quiet"], changes, true)
    }

    fn refuse_to_lose_staged(&self, changes: &[Change], step: Step) -> Result<()> {
        let now = self.status(&Cancel::default())?;
        let lost = now.changes.iter().find(|now| {
            step.loses_staged(now) && changes.iter().any(|change| change.path == now.path)
        });
        match lost {
            Some(change) => Err(Error::refused(format!(
                "The staged version of {} exists nowhere else. Look at the file again first.",
                change.path
            ))),
            None => Ok(()),
        }
    }

    /// Looks at the staged versions that a step would throw away.
    pub fn plan_drop_staged(&self, changes: &[Change], step: Step) -> Result<DropStaged> {
        let files = changes
            .iter()
            .filter(|change| step.loses_staged(change))
            .map(|change| self.look_at(change, true))
            .collect::<Result<_>>()?;
        Ok(DropStaged {
            step,
            changes: changes.to_vec(),
            files,
        })
    }

    pub fn drop_staged(&self, plan: &DropStaged) -> Result<()> {
        let now = self.status(&Cancel::default())?;
        for change in &plan.changes {
            let shown = plan.files.iter().find(|file| file.change == *change);
            let same = now.changes.contains(change)
                && match shown {
                    Some(file) => self.is_unchanged(file, true),
                    None => !plan.step.loses_staged(change),
                };
            if !same {
                return Err(changed(&change.path));
            }
        }
        match plan.step {
            Step::Stage => self.with_paths(&["add", "--all"], &plan.changes, false),
            Step::Unstage => self.with_paths(&["reset", "--quiet"], &plan.changes, true),
        }
    }

    /// A staged rename is two changes to Git: one file gone, another one new.
    fn with_paths(&self, args: &[&str], changes: &[Change], old_too: bool) -> Result<()> {
        if changes.is_empty() {
            return Ok(());
        }
        let mut paths = Vec::new();
        for change in changes {
            // Once a rename is staged, the old path is unknown to `git add`.
            let old_too = old_too || change.unstaged == Some(Kind::Renamed);
            let old = change.old_path.as_ref().filter(|_| old_too);
            for path in [Some(&change.path), old].into_iter().flatten() {
                paths.extend_from_slice(path.as_bytes());
                paths.push(0);
            }
        }
        let from_input = ["--pathspec-from-file=-", "--pathspec-file-nul"];
        let args = args.iter().chain(&from_input);
        self.git.write(args).paths().input(paths).run().map(drop)
    }

    /// Commits what is staged.
    pub fn commit(&self, message: &str, cancel: &Cancel) -> Result<()> {
        if message.trim().is_empty() {
            return Err(Error::refused("A commit needs a message"));
        }
        let args = ["commit", "--quiet", "--file=-"];
        let call = self.git.write(args).input(message).cancel(cancel);
        call.run().map(drop)
    }
}

// ---- branches

/// Without this, switching replaces a file that Git ignores, such as `.env`, when the other
/// branch has a file with that name.
const KEEP_IGNORED: &str = "--no-overwrite-ignore";

impl Repo {
    /// Creates a branch at a commit and switches to it.
    pub fn create_branch(&self, name: &str, at: Option<&str>) -> Result<()> {
        self.check_name(name)?;
        let mut args = vec![
            "switch",
            "--quiet",
            KEEP_IGNORED,
            "--no-track",
            "--create",
            name,
        ];
        args.extend(at);
        self.git.write(args).run().map(drop)
    }

    fn check_name(&self, name: &str) -> Result<()> {
        let args = ["check-ref-format", "--branch", name];
        let answer = self.git.read(args).accept(128).run()?;
        // Shorthands such as `@{-1}` come back as another name.
        if answer.code != 0 || lossy(&answer.text).trim() != name || name.starts_with('-') {
            return Err(Error::refused(format!(
                "\"{name}\" can't be a branch name. Leave out spaces and the characters ~ ^ : ? * [ \\"
            )));
        }
        Ok(())
    }

    /// Switches to a local branch. Git refuses if that would overwrite uncommitted changes.
    /// It can't be cancelled, because that would leave the files half switched.
    pub fn switch(&self, name: &str) -> Result<()> {
        let args = ["switch", "--quiet", KEEP_IGNORED, "--no-guess", name];
        self.git.write(args).run().map(drop)
    }

    /// Creates a local branch for a remote one, such as `origin/topic`, and switches to it.
    pub fn switch_to_remote(&self, name: &str) -> Result<()> {
        let args = [
            "switch",
            "--quiet",
            KEEP_IGNORED,
            "--track",
            "--create",
            short(name),
            name,
        ];
        self.git.write(args).run().map(drop)
    }
}

// ---- remotes: getting

impl Repo {
    fn config(&self, name: &str) -> Result<Option<String>> {
        let output = self.git.read(["config", "--get", name]).accept(1).run()?;
        Ok((output.code == 0).then(|| lossy(&output.text).trim().to_owned()))
    }

    pub fn fetch(&self, cancel: &Cancel) -> Result<()> {
        let args = ["fetch", "--quiet", "--all"];
        let call = self.git.write(args).network().cancel(cancel);
        call.run().map(drop)
    }

    /// Gets the upstream's commits into the current branch, the way the user's settings
    /// say, or with a merge. Only the download can be cancelled: stopping Git while it
    /// changes files would leave them half done.
    pub fn pull(&self, cancel: &Cancel) -> Result<()> {
        let status = self.status(cancel)?;
        let Some(branch) = &status.branch else {
            return Err(Error::refused(
                "You are not on a branch, so there is nothing to pull",
            ));
        };
        if status.merging || status.rebasing {
            return Err(Error::refused(
                "Finish the merge or rebase that is going on first",
            ));
        }
        let call = self.git.write(["fetch", "--quiet"]).network();
        call.cancel(cancel).run()?;
        let Some(theirs) = self.resolve("@{upstream}")? else {
            return Err(Error::refused(format!(
                "{branch} doesn't follow a branch on a remote yet. Push it first."
            )));
        };
        if let Some(ours) = &status.commit {
            let args = ["merge-base", "--is-ancestor", &theirs, ours];
            if self.git.read(args).accept(1).run()?.code == 0 {
                return Ok(());
            }
        }
        self.refuse_to_overwrite_ignored(status.commit.as_deref(), &theirs)?;

        let rebase = match self.config(&format!("branch.{branch}.rebase"))? {
            Some(own) => Some(own),
            None => self.config("pull.rebase")?,
        };
        let rebase = rebase.filter(|value| !matches!(value.as_str(), "false" | "no" | "off" | "0"));
        let answer = if let Some(kind) = rebase {
            let mut args = vec!["rebase", "--quiet"];
            if matches!(kind.as_str(), "merges" | "m") {
                args.push("--rebase-merges");
            }
            args.push(&theirs);
            self.git.write(args).run()
        } else {
            let mut args = vec!["merge", "--quiet", "--no-edit"];
            match self.config("pull.ff")?.as_deref() {
                Some("only") => args.push("--ff-only"),
                Some("false" | "no" | "off" | "0") => args.push("--no-ff"),
                _ => {}
            }
            // By name, so that the message of the merge says where it came from.
            args.push("@{upstream}");
            self.git.write(args).run()
        };

        // Git may leave conflicts and still call it a success, when it brings back changes
        // that it had put aside.
        let now = self.status(&Cancel::default())?;
        let conflicts: Vec<&str> = now
            .changes
            .iter()
            .filter(|change| change.unstaged == Some(Kind::Conflict))
            .map(|change| change.path.as_str())
            .collect();
        if conflicts.is_empty() {
            return answer.map(drop);
        }
        let notes = match answer {
            Ok(output) => lossy(&output.notes),
            Err(error) => error.message,
        };
        Err(Error {
            problem: Problem::Failed,
            message: format!(
                "Both sides changed the same lines in {}. Solve that in your editor, then stage the files{}.\n\n{}",
                conflicts.join(", "),
                if now.rebasing {
                    " and run \"git rebase --continue\""
                } else {
                    ""
                },
                notes.trim()
            )
            .trim()
            .to_owned(),
        })
    }

    /// Merging replaces ignored files without a word, too, and has no switch against it.
    fn refuse_to_overwrite_ignored(&self, ours: Option<&str>, theirs: &str) -> Result<()> {
        let ours = match ours {
            Some(ours) => ours.to_owned(),
            // Compared with nothing at all.
            None => {
                let args = ["hash-object", "-t", "tree", "--stdin"];
                let empty = self.git.read(args).input(Vec::new()).text()?;
                empty.trim().to_owned()
            }
        };
        let args = [
            "diff",
            "--name-only",
            "--no-renames",
            "--diff-filter=A",
            "-z",
            &ours,
            theirs,
            "--",
        ];
        let new = self.git.read(args).run()?.text;
        let mut in_the_way = Vec::new();
        for path in new.split(|&byte| byte == 0).filter(|path| !path.is_empty()) {
            // The file itself, or a file where a folder has to be.
            let path = lossy(path);
            let mut place = PathBuf::new();
            for part in Path::new(&path).components() {
                place.push(part);
                let is_whole = place == Path::new(&path);
                let found = fs::symlink_metadata(self.folder().join(&place));
                if found.is_ok_and(|data| is_whole || !data.is_dir()) {
                    in_the_way.extend(place.to_string_lossy().replace('\\', "/").into_bytes());
                    in_the_way.push(0);
                }
            }
        }
        if in_the_way.is_empty() {
            return Ok(());
        }
        let args = ["check-ignore", "-z", "--stdin"];
        let ignored = self.git.read(args).input(in_the_way).accept(1).run()?.text;
        let ignored: Vec<String> = ignored
            .split(|&byte| byte == 0)
            .filter(|path| !path.is_empty())
            .map(lossy)
            .collect();
        if ignored.is_empty() {
            return Ok(());
        }
        Err(Error::refused(format!(
            "The new commits bring files that you have here, too, and that Git ignores: {}. They would be replaced. Move them away first.",
            ignored.join(", ")
        )))
    }
}

// ---- remotes: pushing

/// Where a branch is pushed to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    pub remote: String,
    /// The branch's name there.
    pub branch: String,
    /// From now on the branch follows this one.
    pub new: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Where {
    Clear(Destination),
    /// The branch follows one with another name, as after `git switch -c topic
    /// origin/main`. Pushing to that one would change it for everybody.
    Ask {
        own_name: Destination,
        followed: Destination,
    },
}

impl Repo {
    /// Where pushing this branch goes.
    pub fn destination(&self, branch: &Local) -> Result<Where> {
        let own = |name: &str| self.config(&format!("branch.{}.{name}", branch.name));
        let push_remote = match own("pushRemote")? {
            Some(remote) => Some(remote),
            None => self.config("remote.pushDefault")?,
        };
        let there = |remote: &str, name: &str, new| Destination {
            remote: remote.to_owned(),
            branch: name.to_owned(),
            new,
        };
        if let (Some(remote), Some(merge)) = (own("remote")?, own("merge")?)
            // A dot stands for this repo: it follows another local branch.
            && remote != "."
            && let Some(name) = merge.strip_prefix("refs/heads/")
        {
            return Ok(match push_remote {
                Some(other) if other != remote => Where::Clear(there(&other, &branch.name, false)),
                _ if name == branch.name => Where::Clear(there(&remote, name, false)),
                _ => Where::Ask {
                    own_name: there(&remote, &branch.name, true),
                    followed: there(&remote, name, false),
                },
            });
        }
        let remotes = self.git.read(["remote"]).text()?;
        let remotes: Vec<&str> = remotes.lines().collect();
        let usual = remotes.iter().find(|name| **name == "origin");
        let remote = push_remote
            .or(usual.or(remotes.first()).map(|name| name.to_string()))
            .ok_or_else(|| {
                Error::refused("This repo has no remote yet, so there is nowhere to push to")
            })?;
        Ok(Where::Clear(there(&remote, &branch.name, true)))
    }

    /// Pushes a branch. The remote refuses if it has commits that this branch hasn't.
    pub fn push(&self, branch: &Local, to: &Destination, cancel: &Cancel) -> Result<()> {
        let refs = format!("refs/heads/{}:refs/heads/{}", branch.name, to.branch);
        let mut args = vec!["push", "--quiet"];
        if to.new {
            args.push("--set-upstream");
        }
        args.extend(["--", &to.remote, &refs]);
        let call = self.git.write(args).network().cancel(cancel);
        call.run().map(drop)
    }
}

// ---- risky: force push

/// What a force push would replace.
#[derive(Clone, Debug)]
pub struct ForcePush {
    pub branch: String,
    pub to: Destination,
    /// The commit that would be pushed.
    pub ours: String,
    /// The commit the remote branch must still be at.
    pub expected: String,
    /// Commits that only the remote branch has, newest first.
    pub lost: Vec<LogEntry>,
    /// How many there are, when that is more than are listed.
    pub lost_count: usize,
}

impl Repo {
    pub fn plan_force_push(&self, branch: &Local) -> Result<ForcePush> {
        let to = match self.destination(branch)? {
            Where::Clear(to) => to,
            Where::Ask { followed, .. } => {
                return Err(Error::refused(format!(
                    "{} follows {} on {}, which has another name. It is not force pushed from here.",
                    branch.name, followed.branch, followed.remote
                )));
            }
        };
        let remote_ref = format!("refs/remotes/{}/{}", to.remote, to.branch);
        let expected = self.resolve(&remote_ref)?.ok_or_else(|| {
            Error::refused("The remote doesn't have this branch, so a normal push is enough")
        })?;
        let ours = self.current_commit(&branch.name)?;
        let lost = self.commits_only_in(&expected, &[&ours], MOST_LISTED)?;
        let lost_count = self.count_only_in(&expected, &[&ours])?;
        Ok(ForcePush {
            branch: branch.name.clone(),
            to,
            ours,
            expected,
            lost,
            lost_count,
        })
    }

    /// Refuses if anyone has pushed since the plan was made.
    pub fn force_push(&self, plan: &ForcePush, cancel: &Cancel) -> Result<()> {
        if self.current_commit(&plan.branch)? != plan.ours {
            return Err(Error::refused(
                "The branch has changed since you looked. Nothing was pushed.",
            ));
        }
        let target = format!("refs/heads/{}", plan.to.branch);
        let lease = format!("--force-with-lease={target}:{}", plan.expected);
        let refs = format!("{}:{target}", plan.ours);
        let args = ["push", "--quiet", &lease, "--", &plan.to.remote, &refs];
        let call = self.git.write(args).network().cancel(cancel);
        call.run().map(drop)
    }

    fn current_commit(&self, branch: &str) -> Result<String> {
        self.resolve(&format!("refs/heads/{branch}"))?
            .ok_or_else(|| Error::refused(format!("There is no branch {branch} any more")))
    }
}

// ---- risky: delete a branch

/// What deleting a branch would lose.
#[derive(Clone, Debug)]
pub struct DeleteBranch {
    pub name: String,
    pub commit: String,
    /// Commits that no other branch or tag has, newest first.
    pub lost: Vec<LogEntry>,
    /// How many there are, when that is more than are listed.
    pub lost_count: usize,
    /// The branch it is compared with, and whether all its work is in there.
    pub main: Option<String>,
    pub merged: bool,
}

impl Repo {
    pub fn plan_delete_branch(&self, name: &str, main: Option<&str>) -> Result<DeleteBranch> {
        if self.status(&Cancel::default())?.branch.as_deref() == Some(name) {
            return Err(Error::refused(format!(
                "You are on {name}. Switch to another branch first."
            )));
        }
        let commit = self.current_commit(name)?;
        let exclude = format!("--exclude={}", literal(name));
        let mut without = vec![exclude.as_str(), "--branches", "--remotes", "--tags"];
        if self.resolve("HEAD")?.is_some() {
            without.push("HEAD");
        }
        let lost = self.commits_only_in(&commit, &without, MOST_LISTED)?;
        let lost_count = self.count_only_in(&commit, &without)?;
        let main = main.filter(|main| *main != name);
        let mut merged = false;
        if let Some(main) = main {
            for full in [
                format!("refs/heads/{main}"),
                format!("refs/remotes/origin/{main}"),
            ] {
                if let Some(main) = self.resolve(&full)? {
                    let args = ["merge-base", "--is-ancestor", &commit, &main];
                    merged |= self.git.read(args).accept(1).run()?.code == 0;
                }
            }
        }
        Ok(DeleteBranch {
            name: name.to_owned(),
            commit,
            lost,
            lost_count,
            main: main.map(str::to_owned),
            merged,
        })
    }

    /// Deletes the local branch. The remote one stays.
    pub fn delete_branch(&self, plan: &DeleteBranch) -> Result<()> {
        if self.current_commit(&plan.name)? != plan.commit {
            return Err(Error::refused(
                "The branch has changed since you looked. Nothing was deleted.",
            ));
        }
        let args = ["branch", "--quiet", "--delete", "--force", "--", &plan.name];
        self.git.write(args).run().map(drop)
    }
}

/// A branch name as a pattern that matches only itself.
fn literal(name: &str) -> String {
    let mut pattern = String::new();
    for letter in name.chars() {
        if matches!(letter, '*' | '?' | '[' | ']' | '\\') {
            pattern.push('\\');
        }
        pattern.push(letter);
    }
    pattern
}

// ---- risky: discard changes

/// What discarding changes would lose.
#[derive(Clone, Debug)]
pub struct Discard {
    pub files: Vec<LostFile>,
}

impl Repo {
    /// Looks at the unstaged changes of these files. What is staged is never discarded.
    pub fn plan_discard(&self, changes: &[Change]) -> Result<Discard> {
        let files = changes
            .iter()
            .filter(|change| change.unstaged.is_some())
            .map(|change| self.look_at(change, false))
            .collect::<Result<Vec<_>>>()?;
        if files.is_empty() {
            return Err(Error::refused("There is nothing to discard"));
        }
        Ok(Discard { files })
    }

    /// Reads the staged or the unstaged part of a change, for the user to see.
    fn look_at(&self, change: &Change, staged: bool) -> Result<LostFile> {
        let deletes = !staged && change.unstaged == Some(Kind::Untracked);
        let path = &change.path;
        if change.unstaged == Some(Kind::Conflict) {
            return Err(Error::refused(format!(
                "{path} has a merge conflict. Solve that first."
            )));
        }
        if change.submodule {
            return Err(Error::refused(format!(
                "{path} is a repo of its own inside this one. Open that repo to change it."
            )));
        }
        if !staged {
            self.plain_place(path, deletes)?;
        }
        let seen = if deletes {
            fs::read(self.folder().join(path))
                .map_err(|error| Error::refused(format!("{path}: {error}")))?
        } else {
            let output = self.raw_change_diff(change, staged, &Cancel::default())?;
            if output.cut {
                return Err(Error::refused(format!(
                    "The changes in {path} are too long to show, so this is not done here"
                )));
            }
            output.text
        };
        let count = |mark: u8| {
            let lines = seen.split(|&byte| byte == b'\n');
            lines.filter(|line| line.first() == Some(&mark)).count() as u32
        };
        let (added, removed) = if deletes {
            (String::from_utf8_lossy(&seen).lines().count() as u32, 0)
        } else {
            // Without the two header lines, `+++` and `---`.
            (count(b'+').saturating_sub(1), count(b'-').saturating_sub(1))
        };
        Ok(LostFile {
            change: change.clone(),
            added,
            removed,
            deletes,
            seen,
        })
    }

    fn is_unchanged(&self, file: &LostFile, staged: bool) -> bool {
        self.look_at(&file.change, staged)
            .is_ok_and(|now| now.seen == file.seen)
    }

    /// Discards exactly what the plan shows, or nothing if a file has changed since.
    pub fn discard(&self, plan: &Discard) -> Result<()> {
        let now = self.status(&Cancel::default())?;
        for file in &plan.files {
            if !is_listed(&now, &file.change) || !self.is_unchanged(file, false) {
                return Err(changed(&file.change.path));
            }
        }
        let tracked = plan.files.iter().filter(|file| !file.deletes);
        let tracked: Vec<Change> = tracked.map(|file| file.change.clone()).collect();
        let args = [
            "restore",
            "--quiet",
            "--worktree",
            "--no-recurse-submodules",
        ];
        self.with_paths(&args, &tracked, false)?;
        for file in plan.files.iter().filter(|file| file.deletes) {
            let place = self.plain_place(&file.change.path, true)?;
            fs::remove_file(&place)
                .map_err(|error| Error::refused(format!("{}: {error}", file.change.path)))?;
        }
        Ok(())
    }

    /// The place of a file in the folder. Refuses when something else is there: a folder
    /// with the file's name, or a file or link where one of its folders should be. Git
    /// would remove that, with everything in it that nobody was shown.
    fn plain_place(&self, path: &str, must_exist: bool) -> Result<PathBuf> {
        let refuse = |why: &str| Err(Error::refused(format!("{path} {why}, so it is left alone")));
        let relative = Path::new(path);
        let mut place = self.folder().to_owned();
        for part in relative.components() {
            if !matches!(part, Component::Normal(_)) {
                return refuse("is not inside this repo");
            }
            place.push(part);
            let is_whole = place == self.folder().join(relative);
            match fs::symlink_metadata(&place) {
                Ok(data) if is_whole && data.is_dir() => return refuse("is a folder now"),
                Ok(data) if !is_whole && !data.is_dir() => {
                    return refuse("has a file where its folder was");
                }
                Ok(data) if must_exist && is_whole && !data.is_file() => {
                    return refuse("is not a plain file");
                }
                Err(_) if must_exist => return refuse("is gone"),
                _ => {}
            }
        }
        Ok(place)
    }
}

fn changed(path: &str) -> Error {
    Error::refused(format!(
        "{path} has changed since you looked. Nothing was done."
    ))
}

fn is_listed(status: &Status, change: &Change) -> bool {
    // One path can be there twice: staged as deleted, and new again.
    let mut now = status.changes.iter();
    now.any(|now| now.path == change.path && now.unstaged == change.unstaged)
}
