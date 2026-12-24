//! Reads a repo without changing anything in it.

use std::path::{Path, PathBuf};

use crate::{
    diff::{self, Line},
    git::{Cancel, Error, Git, Output, Result, lossy},
    tree::FileChange,
};

/// A diff longer than this is cut off.
const MOST_DIFF: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Repo {
    pub git: Git,
}

/// One entry of the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    pub id: String,
    pub parents: Vec<String>,
    pub author: String,
    pub date: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Upstream {
    /// The full name, such as `refs/remotes/origin/main`.
    pub full: String,
    pub ahead: u32,
    pub behind: u32,
    /// It is set, but doesn't exist (any more).
    pub gone: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Local {
    pub name: String,
    pub commit: String,
    pub upstream: Option<Upstream>,
}

/// A branch of a remote, or a tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    /// Without `refs/remotes/` or `refs/tags/`.
    pub name: String,
    pub commit: String,
}

#[derive(Clone, Debug, Default)]
pub struct Refs {
    pub locals: Vec<Local>,
    pub remotes: Vec<Named>,
    pub tags: Vec<Named>,
    /// Where a remote's `HEAD` points, such as `origin/main`.
    pub remote_head: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Added,
    Modified,
    Deleted,
    Renamed,
    /// Git doesn't know the file yet.
    Untracked,
    Conflict,
}

/// A file that differs from the last commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    /// Where a renamed file came from.
    pub old_path: Option<String>,
    /// The part that is in the next commit.
    pub staged: Option<Kind>,
    /// The part that is not.
    pub unstaged: Option<Kind>,
    /// It is not a file but a repo inside this one.
    pub submodule: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// The current branch; none when a commit is checked out without one.
    pub branch: Option<String>,
    /// The current commit; none in a repo without commits.
    pub commit: Option<String>,
    pub changes: Vec<Change>,
    /// A merge has started and is not committed yet.
    pub merging: bool,
    /// A rebase has stopped and waits for the user.
    pub rebasing: bool,
}

/// Everything the window shows about a repo at one moment.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// Newest first; a commit always comes before its parents.
    pub log: Vec<LogEntry>,
    /// There are older commits than these.
    pub more: bool,
    pub refs: Refs,
    pub status: Status,
    pub remotes: Vec<String>,
    /// The name of the main branch.
    pub main: Option<String>,
}

impl Repo {
    /// Opens the repo that a folder belongs to.
    pub fn open(folder: &Path) -> Result<Self> {
        Self::open_with(Git::new(folder))
    }

    pub fn open_with(git: Git) -> Result<Self> {
        if !git.folder().is_dir() {
            return Err(Error::refused(format!(
                "There is no folder {}",
                git.folder().display()
            )));
        }
        let top = git.read(["rev-parse", "--show-toplevel"]).text()?;
        let top = top.trim_end_matches(['\r', '\n']);
        Ok(Self {
            git: git.at(PathBuf::from(top)),
        })
    }

    pub fn folder(&self) -> &Path {
        self.git.folder()
    }

    pub fn name(&self) -> String {
        let folder = self.folder();
        folder.file_name().map_or_else(
            || folder.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        )
    }

    /// Reads everything, with at most `most` commits.
    pub fn snapshot(&self, most: usize, cancel: &Cancel) -> Result<Snapshot> {
        let status = self.status(cancel)?;
        let refs = self.refs(cancel)?;
        let remotes = self.git.read(["remote"]).cancel(cancel).text()?;
        let remotes: Vec<String> = remotes.lines().map(str::to_owned).collect();
        let (log, more) = self.log(&status, &refs, most, cancel)?;
        let main = self.main_branch(&refs, &status);
        Ok(Snapshot {
            log,
            more,
            refs,
            status,
            remotes,
            main,
        })
    }

    pub fn status(&self, cancel: &Cancel) -> Result<Status> {
        let output = self
            .git
            .read([
                "status",
                "--porcelain=v2",
                "-z",
                "--branch",
                "--untracked-files=all",
                "--find-renames",
            ])
            .cancel(cancel)
            .run()?;
        let mut status = parse_status(&output.text);
        status.merging = self
            .git
            .read(["rev-parse", "--quiet", "--verify", "MERGE_HEAD"])
            .accept(1)
            .cancel(cancel)
            .run()?
            .code
            == 0;
        let places = self
            .git
            .read([
                "rev-parse",
                "--git-path",
                "rebase-merge",
                "--git-path",
                "rebase-apply",
            ])
            .cancel(cancel)
            .text()?;
        let mut places = places.lines().map(|place| self.folder().join(place));
        status.rebasing = places.any(|place| place.exists());
        Ok(status)
    }

    pub fn refs(&self, cancel: &Cancel) -> Result<Refs> {
        let format = "%(refname)%00%(objecttype)%00%(objectname)%00%(*objecttype)%00%(*objectname)%00%(symref)%00%(upstream)%00%(upstream:track,nobracket)";
        let text = self
            .git
            .read([
                "for-each-ref",
                "--sort=-committerdate",
                &format!("--format={format}"),
                "refs/heads",
                "refs/remotes",
                "refs/tags",
            ])
            .cancel(cancel)
            .run()?
            .text;
        Ok(parse_refs(&lossy(&text)))
    }

    fn log(
        &self,
        status: &Status,
        refs: &Refs,
        most: usize,
        cancel: &Cancel,
    ) -> Result<(Vec<LogEntry>, bool)> {
        let mut args = vec![
            "log".to_owned(),
            "--date-order".into(),
            "-z".into(),
            format!("--max-count={}", most + 1),
            "--no-show-signature".into(),
            "--date=format-local:%d %b %Y, %H:%M".into(),
            "--format=tformat:%H%x00%P%x00%an%x00%ad%x00%s".into(),
            "--branches".into(),
            "--remotes".into(),
            "--tags".into(),
        ];
        match &status.commit {
            Some(commit) => args.push(commit.clone()),
            None if refs.locals.is_empty() && refs.remotes.is_empty() && refs.tags.is_empty() => {
                return Ok((Vec::new(), false));
            }
            None => {}
        }
        args.push("--".into());
        let output = self
            .git
            .read(args)
            .cancel(cancel)
            .limit(1024 * 1024 * 1024)
            .run()?;
        let mut log = parse_log(&output.text);
        let more = log.len() > most;
        log.truncate(most);
        Ok((log, more))
    }

    /// The branch for the middle row.
    fn main_branch(&self, refs: &Refs, status: &Status) -> Option<String> {
        let exists = |name: &str| {
            refs.locals.iter().any(|branch| branch.name == name)
                || refs.remotes.iter().any(|r| short(&r.name) == name)
        };
        let configured = || {
            let text = self.git.read(["config", "--get", "init.defaultBranch"]);
            text.accept(1)
                .text()
                .ok()
                .map(|name| name.trim().to_owned())
        };
        let candidates = refs
            .remote_head
            .as_ref()
            .map(|name| short(name).to_owned())
            .into_iter()
            .chain(["main".into(), "master".into()])
            .chain(configured())
            .chain(status.branch.clone())
            .chain(refs.locals.first().map(|branch| branch.name.clone()));
        candidates.into_iter().find(|name| exists(name))
    }

    /// The files a commit changed, compared with its first parent.
    pub fn commit_files(&self, id: &str, cancel: &Cancel) -> Result<Vec<FileChange>> {
        let output = self
            .git
            .read(show_args(id, &["--numstat", "-z"], &[]))
            .cancel(cancel)
            .limit(MOST_DIFF)
            .run()?;
        Ok(parse_numstat(&output.text))
    }

    /// The whole message of a commit.
    pub fn commit_message(&self, id: &str, cancel: &Cancel) -> Result<String> {
        let args = [
            "show",
            "--no-patch",
            "--no-show-signature",
            "--format=%B",
            id,
            "--",
        ];
        let text = self.git.read(args).cancel(cancel).text()?;
        Ok(text.trim_end().to_owned())
    }

    /// What a commit changed in one file.
    pub fn commit_diff(&self, id: &str, file: &FileChange, cancel: &Cancel) -> Result<Vec<Line>> {
        let mut paths = vec![file.path.as_str()];
        paths.extend(file.old_path.as_deref());
        let output = self
            .git
            .read(show_args(id, &["--patch"], &paths))
            .paths()
            .cancel(cancel)
            .limit(MOST_DIFF)
            .run()?;
        Ok(lines(output))
    }

    /// The staged or the unstaged changes in one file.
    pub fn change_diff(&self, change: &Change, staged: bool, cancel: &Cancel) -> Result<Vec<Line>> {
        self.raw_change_diff(change, staged, cancel).map(lines)
    }

    pub(crate) fn raw_change_diff(
        &self,
        change: &Change,
        staged: bool,
        cancel: &Cancel,
    ) -> Result<Output> {
        let mut args = vec![
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--find-renames",
        ];
        if !staged && change.unstaged == Some(Kind::Untracked) {
            // Compared with nothing. Git answers 1 because the two differ.
            args.extend(["--no-index", "--", "/dev/null", &change.path]);
            return self
                .git
                .read(args)
                .accept(1)
                .cancel(cancel)
                .limit(MOST_DIFF)
                .run();
        }
        if staged {
            args.push("--cached");
        }
        args.extend(["--", &change.path]);
        if staged {
            args.extend(change.old_path.as_deref());
        }
        let call = self.git.read(args).paths().cancel(cancel);
        call.limit(MOST_DIFF).run()
    }

    /// How many commits `from` has that none of `without` have.
    pub fn count_only_in(&self, from: &str, without: &[&str]) -> Result<usize> {
        let mut args = vec!["rev-list", "--count", from, "--not"];
        args.extend(without);
        args.push("--");
        let count = self.git.read(args).text()?;
        Ok(count.trim().parse().unwrap_or(0))
    }

    /// The commits that `from` has and none of `without` have, newest first.
    pub fn commits_only_in(
        &self,
        from: &str,
        without: &[&str],
        most: usize,
    ) -> Result<Vec<LogEntry>> {
        let mut args = vec![
            "log".to_owned(),
            "-z".into(),
            format!("--max-count={most}"),
            "--no-show-signature".into(),
            "--date=format-local:%d %b %Y, %H:%M".into(),
            "--format=tformat:%H%x00%P%x00%an%x00%ad%x00%s".into(),
            from.to_owned(),
            "--not".into(),
        ];
        args.extend(without.iter().map(|name| name.to_string()));
        args.push("--".into());
        Ok(parse_log(&self.git.read(args).run()?.text))
    }

    /// The commit a full ref name points at, if it exists.
    pub fn resolve(&self, name: &str) -> Result<Option<String>> {
        let name = format!("{name}^{{commit}}");
        let output = self
            .git
            .read([
                "rev-parse",
                "--quiet",
                "--verify",
                "--end-of-options",
                &name,
            ])
            .accept(1)
            .run()?;
        Ok((output.code == 0).then(|| lossy(&output.text).trim().to_owned()))
    }
}

fn show_args<'a>(id: &'a str, what: &[&'a str], paths: &[&'a str]) -> Vec<&'a str> {
    let mut args = vec![
        "show",
        "--first-parent",
        "-m",
        "--format=",
        "--no-show-signature",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--find-renames",
    ];
    args.extend(what);
    args.extend([id, "--"]);
    args.extend(paths);
    args
}

fn lines(output: Output) -> Vec<Line> {
    let mut lines = diff::parse(&output.text);
    if output.cut {
        lines.push(Line::note(
            "The rest is left out, because this diff is very long",
        ));
    }
    lines
}

/// `origin/topic/x` without the remote: `topic/x`.
pub fn short(remote_branch: &str) -> &str {
    remote_branch
        .split_once('/')
        .map_or(remote_branch, |(_, name)| name)
}

fn parse_log(text: &[u8]) -> Vec<LogEntry> {
    let mut fields = text.split(|&byte| byte == 0);
    let mut log = Vec::new();
    while let Some(id) = fields.next().filter(|id| !id.is_empty()) {
        let mut next = || fields.next().map(lossy).unwrap_or_default();
        let parents = next();
        let author = next();
        let date = next();
        log.push(LogEntry {
            id: lossy(id),
            parents: parents.split_whitespace().map(str::to_owned).collect(),
            author,
            date: date.trim_start_matches('0').to_owned(),
            message: next(),
        });
    }
    log
}

fn parse_refs(text: &str) -> Refs {
    let mut refs = Refs::default();
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\0').collect();
        let [
            name,
            kind,
            object,
            inner_kind,
            inner,
            symref,
            upstream,
            track,
        ] = fields[..]
        else {
            continue;
        };
        // An annotated tag points at a tag object, which points at the commit.
        let commit = match (kind, inner_kind) {
            ("commit", _) => object.to_owned(),
            ("tag", "commit") => inner.to_owned(),
            _ => continue,
        };
        if let Some(name) = name.strip_prefix("refs/heads/") {
            refs.locals.push(Local {
                name: name.to_owned(),
                commit,
                upstream: (!upstream.is_empty()).then(|| parse_upstream(upstream, track)),
            });
        } else if let Some(name) = name.strip_prefix("refs/remotes/") {
            if symref.is_empty() {
                refs.remotes.push(Named {
                    name: name.to_owned(),
                    commit,
                });
            } else if refs.remote_head.is_none() || name.starts_with("origin/") {
                refs.remote_head = symref.strip_prefix("refs/remotes/").map(str::to_owned);
            }
        } else if let Some(name) = name.strip_prefix("refs/tags/") {
            refs.tags.push(Named {
                name: name.to_owned(),
                commit,
            });
        }
    }
    refs
}

/// `ahead 2, behind 1`, `gone` or nothing.
fn parse_upstream(full: &str, track: &str) -> Upstream {
    let mut upstream = Upstream {
        full: full.to_owned(),
        gone: track == "gone",
        ..Upstream::default()
    };
    for part in track.split(", ") {
        if let Some(count) = part.strip_prefix("ahead ") {
            upstream.ahead = count.parse().unwrap_or(0);
        } else if let Some(count) = part.strip_prefix("behind ") {
            upstream.behind = count.parse().unwrap_or(0);
        }
    }
    upstream
}

fn parse_status(text: &[u8]) -> Status {
    let mut status = Status::default();
    let mut entries = text.split(|&byte| byte == 0).map(lossy);
    while let Some(entry) = entries.next() {
        let Some((mark, rest)) = entry.split_once(' ') else {
            continue;
        };
        match mark {
            "#" => match rest.split_once(' ') {
                Some(("branch.oid", id)) if id != "(initial)" => status.commit = Some(id.into()),
                Some(("branch.head", name)) if name != "(detached)" => {
                    status.branch = Some(name.into());
                }
                _ => {}
            },
            // XY sub mH mI mW hH hI path
            "1" => {
                let fields: Vec<&str> = rest.splitn(8, ' ').collect();
                if let [xy, sub, .., path] = fields[..] {
                    status.changes.push(change(xy, sub, path, None));
                }
            }
            // XY sub mH mI mW hH hI score path, then the old path
            "2" => {
                let fields: Vec<&str> = rest.splitn(9, ' ').collect();
                let old_path = entries.next();
                if let [xy, sub, .., path] = fields[..] {
                    status.changes.push(change(xy, sub, path, old_path));
                }
            }
            // XY sub m1 m2 m3 mW h1 h2 h3 path
            "u" => {
                if let Some(path) = rest.splitn(10, ' ').nth(9) {
                    status.changes.push(Change {
                        unstaged: Some(Kind::Conflict),
                        ..change("..", "N...", path, None)
                    });
                }
            }
            "?" => status.changes.push(Change {
                unstaged: Some(Kind::Untracked),
                ..change("..", "N...", rest, None)
            }),
            _ => {}
        }
    }
    status.changes.sort_by(|a, b| a.path.cmp(&b.path));
    status
}

fn change(xy: &str, sub: &str, path: &str, old_path: Option<String>) -> Change {
    let kind = |letter: Option<char>| match letter {
        Some('.') | None => None,
        Some('A') => Some(Kind::Added),
        Some('D') => Some(Kind::Deleted),
        Some('R' | 'C') => Some(Kind::Renamed),
        Some(_) => Some(Kind::Modified),
    };
    let mut letters = xy.chars();
    Change {
        path: path.to_owned(),
        old_path,
        staged: kind(letters.next()),
        unstaged: kind(letters.next()),
        submodule: sub.starts_with('S'),
    }
}

/// `added\tremoved\tpath`, or for a rename `added\tremoved\t`, the old and the new path.
fn parse_numstat(text: &[u8]) -> Vec<FileChange> {
    let mut entries = text.split(|&byte| byte == 0).map(lossy);
    let mut files = Vec::new();
    while let Some(entry) = entries.next() {
        let mut fields = entry.trim_start_matches('\n').splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let (old_path, path) = if path.is_empty() {
            (entries.next(), entries.next().unwrap_or_default())
        } else {
            (None, path.to_owned())
        };
        files.push(FileChange {
            path,
            old_path,
            // Git prints `-` for files that aren't text.
            added: added.parse().unwrap_or(0),
            removed: removed.parse().unwrap_or(0),
        });
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_is_read_with_odd_paths_and_renames() {
        let text = b"# branch.oid 0123\0# branch.head topic/a b\0# branch.ab +1 -0\0\
            1 M. N... 100644 100644 100644 aa bb src/with space.rs\0\
            1 .D N... 100644 100644 000000 aa bb gone.txt\0\
            2 R. N... 100644 100644 100644 aa bb R100 new name\0old name\0\
            u UU N... 100644 100644 100644 100644 aa bb cc both.txt\0\
            ? -odd\nname\0";
        let status = parse_status(text);
        assert_eq!(status.branch.as_deref(), Some("topic/a b"));
        assert_eq!(status.commit.as_deref(), Some("0123"));
        let find = |path: &str| status.changes.iter().find(|c| c.path == path).unwrap();
        assert_eq!(find("src/with space.rs").staged, Some(Kind::Modified));
        assert_eq!(find("src/with space.rs").unstaged, None);
        assert_eq!(find("gone.txt").unstaged, Some(Kind::Deleted));
        assert_eq!(find("new name").old_path.as_deref(), Some("old name"));
        assert_eq!(find("both.txt").unstaged, Some(Kind::Conflict));
        assert_eq!(find("-odd\nname").unstaged, Some(Kind::Untracked));
    }

    #[test]
    fn a_new_repo_has_no_commit() {
        let status = parse_status(b"# branch.oid (initial)\0# branch.head main\0");
        assert_eq!(
            (status.commit, status.branch.as_deref()),
            (None, Some("main"))
        );
    }

    #[test]
    fn numstat_is_read_with_renames_and_binary_files() {
        let files = parse_numstat(b"3\t1\tsrc/a.rs\0-\t-\tlogo.png\x000\t2\t\0old\0new\0");
        assert_eq!(files.len(), 3);
        assert_eq!((files[0].added, files[0].removed), (3, 1));
        assert_eq!(files[1].path, "logo.png");
        assert_eq!(files[2].path, "new");
        assert_eq!(files[2].old_path.as_deref(), Some("old"));
    }

    #[test]
    fn upstream_counts_are_read() {
        let upstream = parse_upstream("refs/remotes/origin/x", "ahead 2, behind 13");
        assert_eq!((upstream.ahead, upstream.behind), (2, 13));
        assert!(parse_upstream("refs/remotes/origin/x", "gone").gone);
    }
}
