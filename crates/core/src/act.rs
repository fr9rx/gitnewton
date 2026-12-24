//! Everything that changes a repo.
//!
//! The three actions that can lose work come in two parts. The first part only looks, and
//! returns exactly what would be lost, for the user to read. The second part takes that
//! same value, checks that nothing changed in the meantime, and then does it.

use std::{fs, path::PathBuf};

use crate::{
    diff::{self, Line, LineKind},
    git::{Cancel, Error, Result, lossy},
    read::{Change, Kind, Local, LogEntry, Repo, Status, short},
};

/// How many lost commits are listed.
const MOST_LISTED: usize = 200;

// ---- files and commits

impl Repo {
    pub fn stage(&self, changes: &[Change]) -> Result<()> {
        let args = ["add", "--all"];
        self.with_paths(&args, changes)
    }

    /// Takes changes out of the next commit. The files themselves stay as they are.
    pub fn unstage(&self, changes: &[Change]) -> Result<()> {
        let args = ["reset", "--quiet"];
        self.with_paths(&args, changes)
    }

    fn with_paths(&self, args: &[&str], changes: &[Change]) -> Result<()> {
        if changes.is_empty() {
            return Ok(());
        }
        let mut paths = Vec::new();
        for change in changes {
            // A staged rename is two changes to Git: one file gone, another one new.
            for path in [Some(&change.path), change.old_path.as_ref()]
                .into_iter()
                .flatten()
            {
                paths.extend_from_slice(path.as_bytes());
                paths.push(0);
            }
        }
        let from_input = ["--pathspec-from-file=-", "--pathspec-file-nul"];
        let args = args.iter().chain(&from_input);
        self.git.write(args).input(paths).run().map(drop)
    }

    /// Commits what is staged.
    pub fn commit(&self, message: &str) -> Result<()> {
        if message.trim().is_empty() {
            return Err(Error::refused("A commit needs a message"));
        }
        let args = ["commit", "--quiet", "--file=-"];
        self.git.write(args).input(message).run().map(drop)
    }
}

// ---- branches

impl Repo {
    /// Creates a branch at a commit and switches to it.
    pub fn create_branch(&self, name: &str, at: Option<&str>) -> Result<()> {
        self.check_name(name)?;
        let mut args = vec!["switch", "--quiet", "--no-track", "--create", name];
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
    pub fn switch(&self, name: &str) -> Result<()> {
        let args = ["switch", "--quiet", "--no-guess", name];
        self.git.write(args).run().map(drop)
    }

    /// Creates a local branch for a remote one, such as `origin/topic`, and switches to it.
    pub fn switch_to_remote(&self, name: &str) -> Result<()> {
        let args = [
            "switch",
            "--quiet",
            "--track",
            "--create",
            short(name),
            name,
        ];
        self.git.write(args).run().map(drop)
    }
}

// ---- remotes

/// Where a branch is pushed to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Destination {
    pub remote: String,
    /// The branch's name there.
    pub branch: String,
    /// The branch has no upstream yet, so pushing sets it.
    pub new: bool,
}

impl Repo {
    pub fn fetch(&self, cancel: &Cancel) -> Result<()> {
        let args = ["fetch", "--quiet", "--all"];
        self.git
            .write(args)
            .network()
            .cancel(cancel)
            .run()
            .map(drop)
    }

    /// Gets the upstream's commits into the current branch, the way the user's settings
    /// say, or with a merge.
    pub fn pull(&self, cancel: &Cancel) -> Result<()> {
        let mut args = vec!["pull", "--quiet", "--no-edit"];
        let is_set = |name| {
            let call = self.git.read(["config", "--get", name]).accept(1).run();
            call.is_ok_and(|output| output.code == 0)
        };
        if !is_set("pull.rebase") && !is_set("pull.ff") {
            args.push("--no-rebase");
        }
        self.git
            .write(args)
            .network()
            .cancel(cancel)
            .run()
            .map(drop)
    }

    /// Where pushing this branch goes.
    pub fn destination(&self, branch: &Local) -> Result<Destination> {
        let config = |name: &str| -> Result<Option<String>> {
            let key = format!("branch.{}.{name}", branch.name);
            let output = self.git.read(["config", "--get", &key]).accept(1).run()?;
            Ok((output.code == 0).then(|| lossy(&output.text).trim().to_owned()))
        };
        if let (Some(remote), Some(merge)) = (config("remote")?, config("merge")?)
            // A dot stands for this repo: the upstream is another local branch.
            && remote != "."
            && let Some(name) = merge.strip_prefix("refs/heads/")
        {
            return Ok(Destination {
                remote,
                branch: name.to_owned(),
                new: false,
            });
        }
        let remotes = self.git.read(["remote"]).text()?;
        let mut remotes = remotes.lines();
        let first = remotes.next().ok_or_else(|| {
            Error::refused("This repo has no remote yet, so there is nowhere to push to")
        })?;
        let remote = if remotes.any(|name| name == "origin") {
            "origin"
        } else {
            first
        };
        Ok(Destination {
            remote: remote.to_owned(),
            branch: branch.name.clone(),
            new: true,
        })
    }

    /// Pushes a branch. The remote refuses if it has commits that this branch hasn't.
    pub fn push(&self, branch: &Local, cancel: &Cancel) -> Result<()> {
        let to = self.destination(branch)?;
        let refs = format!("refs/heads/{}:refs/heads/{}", branch.name, to.branch);
        let mut args = vec!["push", "--quiet"];
        if to.new {
            args.push("--set-upstream");
        }
        args.extend(["--", &to.remote, &refs]);
        self.git
            .write(args)
            .network()
            .cancel(cancel)
            .run()
            .map(drop)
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
}

impl Repo {
    pub fn plan_force_push(&self, branch: &Local) -> Result<ForcePush> {
        let to = self.destination(branch)?;
        let remote_ref = format!("refs/remotes/{}/{}", to.remote, to.branch);
        let expected = self.resolve(&remote_ref)?.ok_or_else(|| {
            Error::refused("The remote doesn't have this branch, so a normal push is enough")
        })?;
        let ours = self.current_commit(&branch.name)?;
        let lost = self.commits_only_in(&expected, &[&ours], MOST_LISTED)?;
        Ok(ForcePush {
            branch: branch.name.clone(),
            to,
            ours,
            expected,
            lost,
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
        self.git
            .write(args)
            .network()
            .cancel(cancel)
            .run()
            .map(drop)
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
    pub files: Vec<DiscardFile>,
}

#[derive(Clone, Debug)]
pub struct DiscardFile {
    pub change: Change,
    pub added: u32,
    pub removed: u32,
    /// The file is not in Git at all, so it is deleted for good.
    pub deletes: bool,
    /// The content the user saw: the diff, or the file itself.
    seen: Vec<u8>,
}

impl Discard {
    /// The lines that would be lost, file by file.
    pub fn lines(&self) -> Vec<Line> {
        let mut lines = Vec::new();
        for file in &self.files {
            lines.push(Line::note(file.change.path.as_str()));
            if !file.deletes {
                let changes = diff::parse(&file.seen);
                lines.extend(
                    changes
                        .into_iter()
                        .filter(|line| line.kind != LineKind::Note),
                );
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
}

impl Repo {
    /// Looks at the unstaged changes of these files. What is staged is never discarded.
    pub fn plan_discard(&self, changes: &[Change]) -> Result<Discard> {
        let files = changes
            .iter()
            .filter(|change| change.unstaged.is_some())
            .map(|change| self.look_at(change))
            .collect::<Result<Vec<_>>>()?;
        if files.is_empty() {
            return Err(Error::refused("There is nothing to discard"));
        }
        Ok(Discard { files })
    }

    fn look_at(&self, change: &Change) -> Result<DiscardFile> {
        let deletes = change.unstaged == Some(Kind::Untracked);
        if change.unstaged == Some(Kind::Conflict) {
            return Err(Error::refused(format!(
                "{} has a merge conflict. Solve that first.",
                change.path
            )));
        }
        let seen = if deletes {
            let path = self.path_of(change)?;
            fs::read(&path)
                .map_err(|error| Error::refused(format!("{}: {error}", path.display())))?
        } else {
            let output = self.raw_change_diff(change, false, &Cancel::default())?;
            if output.cut {
                return Err(Error::refused(format!(
                    "The changes in {} are too long to show, so they are not discarded here",
                    change.path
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
        Ok(DiscardFile {
            change: change.clone(),
            added,
            removed,
            deletes,
            seen,
        })
    }

    /// Discards exactly what the plan shows, or nothing if a file has changed since.
    pub fn discard(&self, plan: &Discard) -> Result<()> {
        let now = self.status(&Cancel::default())?;
        for file in &plan.files {
            let same = is_listed(&now, &file.change)
                && self
                    .look_at(&file.change)
                    .is_ok_and(|now| now.seen == file.seen);
            if !same {
                return Err(Error::refused(format!(
                    "{} has changed since you looked. Nothing was discarded.",
                    file.change.path
                )));
            }
        }
        let tracked: Vec<Change> = plan
            .files
            .iter()
            .filter(|file| !file.deletes)
            .map(|file| Change {
                old_path: None,
                ..file.change.clone()
            })
            .collect();
        self.with_paths(&["restore", "--quiet", "--worktree"], &tracked)?;
        for file in plan.files.iter().filter(|file| file.deletes) {
            let path = self.path_of(&file.change)?;
            fs::remove_file(&path)
                .map_err(|error| Error::refused(format!("{}: {error}", path.display())))?;
        }
        Ok(())
    }

    /// The place of a changed file, which must be a file inside the repo.
    fn path_of(&self, change: &Change) -> Result<PathBuf> {
        let relative = PathBuf::from(&change.path);
        let inside = relative
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)));
        let path = self.folder().join(&relative);
        let is_file = fs::symlink_metadata(&path).is_ok_and(|data| data.is_file());
        if inside && is_file {
            Ok(path)
        } else {
            Err(Error::refused(format!(
                "{} is not a plain file, so it is left alone",
                change.path
            )))
        }
    }
}

fn is_listed(status: &Status, change: &Change) -> bool {
    let now = status.changes.iter().find(|now| now.path == change.path);
    now.is_some_and(|now| now.unstaged == change.unstaged)
}
