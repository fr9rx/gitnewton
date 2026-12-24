//! Runs the installed `gh`: directly, without a shell or a console window.

use std::{
    ffi::OsString,
    io::Write as _,
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use serde_json::{Value, json};

use crate::git::{Cancel, Error, Problem, Reader, Result, lossy, without_console};

/// More output than this is refused, so a huge answer can't fill the memory.
const MOST_OUTPUT: usize = 64 * 1024 * 1024;

const NOT_FOUND: &str = "GitHub CLI was not found. Install it from cli.github.com, then try again.";
const NOT_SIGNED_IN: &str =
    "GitHub CLI is not signed in. Run `gh auth login` in a terminal, then try again.";

/// The installed `gh` in one folder. `GITNEWTON_GH` names another program, for tests.
#[derive(Clone, Debug)]
pub struct Gh {
    folder: PathBuf,
    program: OsString,
}

impl Gh {
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
            program: std::env::var_os("GITNEWTON_GH").unwrap_or_else(|| "gh".into()),
        }
    }

    /// Runs `gh` with these arguments and returns what it printed. Text the user wrote
    /// goes in `input`, never in the arguments.
    pub(crate) fn run(
        &self,
        args: &[&str],
        input: Option<Vec<u8>>,
        cancel: &Cancel,
    ) -> Result<Vec<u8>> {
        let ran = self.finish(args, input, cancel)?;
        if ran.code != 0 {
            return Err(failed(ran.code, &ran.output, &ran.errors));
        }
        Ok(ran.output)
    }

    /// Runs `gh` to its end, whatever it says then.
    fn finish(&self, args: &[&str], input: Option<Vec<u8>>, cancel: &Cancel) -> Result<Ran> {
        let stopped = || Error {
            problem: Problem::Cancelled,
            message: "Cancelled".into(),
        };
        if cancel.is_cancelled() {
            return Err(stopped());
        }
        let mut child = self
            .command(args, input.is_some())
            .spawn()
            .map_err(|error| {
                let missing = error.kind() == std::io::ErrorKind::NotFound && self.folder.is_dir();
                Error {
                    problem: Problem::NotStarted,
                    message: if missing {
                        NOT_FOUND.into()
                    } else {
                        format!(
                            "GitHub CLI could not start in {}: {error}",
                            self.folder.display()
                        )
                    },
                }
            })?;
        cancel.attach(&child);

        // All three streams at once, or a full pipe could block both sides.
        if let Some((input, mut stdin)) = input.zip(child.stdin.take()) {
            thread::spawn(move || {
                // Fails when `gh` stops reading early; its exit code tells the story.
                let _ = stdin.write_all(&input);
            });
        }
        let errors = Reader::start(child.stderr.take(), MOST_OUTPUT);
        let output = Reader::start(child.stdout.take(), MOST_OUTPUT);
        let status = child.wait();
        let patience = Duration::from_secs(10);
        let (text, whole) = output.finish(patience);
        let (errors, _) = errors.finish(patience);
        let cancelled = cancel.is_cancelled();
        cancel.detach();
        if cancelled {
            return Err(stopped());
        }
        let code = status.ok().and_then(|status| status.code()).unwrap_or(-1);
        if code == 0 && (!whole || text.len() > MOST_OUTPUT) {
            return Err(said_no("GitHub's answer was too long to read".into()));
        }
        Ok(Ran {
            code,
            output: text,
            errors: lossy(&errors),
        })
    }

    fn command(&self, args: &[&str], piped: bool) -> Command {
        let mut command = Command::new(&self.program);
        command
            .args(args)
            .current_dir(&self.folder)
            .stdin(if piped { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("GH_PROMPT_DISABLED", "1")
            .env("NO_COLOR", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("GH_PAGER", "cat")
            // These would make `gh` colour its answers even into a pipe.
            .env_remove("GH_FORCE_TTY")
            .env_remove("CLICOLOR_FORCE")
            // And these would point it at another repo than the folder's.
            .env_remove("GH_REPO")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE");
        without_console(&mut command);
        command
    }

    /// One REST request. The body, if any, goes through stdin as JSON.
    pub(crate) fn rest(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        cancel: &Cancel,
    ) -> Result<Value> {
        let mut args = vec!["api", "--method", method, path];
        let input = body.map(|body| body.to_string().into_bytes());
        if input.is_some() {
            args.extend(["--input", "-"]);
        }
        let text = self.run(&args, input, cancel)?;
        answer(&text)
    }

    /// One GraphQL query or mutation. Returns its `data`.
    ///
    /// GitHub leaves out what the user may not see, such as a team, and says so beside
    /// the rest. A query that still got the pull requests it asked for is taken as it is.
    /// A mutation must have no complaint at all.
    pub(crate) fn graphql(&self, query: &str, variables: Value, cancel: &Cancel) -> Result<Value> {
        let body = json!({ "query": query, "variables": variables });
        let ran = self.finish(
            &["api", "graphql", "--input", "-"],
            Some(body.to_string().into_bytes()),
            cancel,
        )?;
        let reply = answer(&ran.output);
        if !query.starts_with("mutation")
            && let Ok(reply) = &reply
            && usable(&reply["data"])
        {
            let mut data = reply["data"].clone();
            if let Some(why) = left_out(reply) {
                data[MISSING] = json!(why);
            }
            return Ok(data);
        }
        if ran.code != 0 {
            return Err(failed(ran.code, &ran.output, &ran.errors));
        }
        let mut reply = reply?;
        if let Some(message) = complaints(&reply) {
            return Err(said_no(message));
        }
        Ok(reply["data"].take())
    }
}

/// Beside the data of a query: why a part of it is not there. The user has to know, or an
/// empty list of comments or checks would look like there are none.
pub(crate) const MISSING: &str = "gitnewton: missing";

/// GitHub's complaints, but for the names of teams and people the user may not see.
fn left_out(reply: &Value) -> Option<String> {
    let harmless = ["requestedReviewer", "assignee", "source"];
    let errors = reply["errors"].as_array()?;
    let errors: Vec<&Value> = errors
        .iter()
        .filter(|error| {
            let mut path = error["path"].as_array().into_iter().flatten();
            !path.any(|part| part.as_str().is_some_and(|part| harmless.contains(&part)))
        })
        .collect();
    (!errors.is_empty())
        .then(|| complaints(&json!({ "errors": errors })).unwrap_or_else(|| "unknown".into()))
}

/// How a run of `gh` ended.
struct Ran {
    code: i32,
    output: Vec<u8>,
    errors: String,
}

/// The answer has the pull request, or the list of them, that was asked for.
fn usable(data: &Value) -> bool {
    let repo = &data["repository"];
    [&repo["pullRequest"], &repo["pullRequests"], &data["search"]]
        .iter()
        .any(|part| !part.is_null())
}

/// The JSON `gh` printed. Some requests answer with nothing at all.
fn answer(text: &[u8]) -> Result<Value> {
    if text.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Null);
    }
    serde_json::from_slice(text)
        .map_err(|error| said_no(format!("GitHub's answer could not be read: {error}")))
}

fn said_no(message: String) -> Error {
    Error {
        problem: Problem::Failed,
        message,
    }
}

/// Why `gh` failed, in words for the user.
fn failed(code: i32, output: &[u8], errors: &str) -> Error {
    let errors = errors.trim();
    let lower = errors.to_lowercase();
    // Before signing in is looked for: for a remote on another host, `gh` also suggests it.
    if lower.contains("none of the git remotes")
        || lower.contains("no git remotes")
        || lower.contains("not a git repository")
    {
        return said_no("This folder has no remote on GitHub, so it has no pull requests.".into());
    }
    // Code 4 is `gh`'s own for "sign in first".
    if code == 4
        || lower.contains("gh auth login")
        || lower.contains("bad credentials")
        || lower.contains("(http 401)")
    {
        return said_no(NOT_SIGNED_IN.into());
    }
    let body = serde_json::from_slice::<Value>(output).ok();
    if let Some(message) = body.as_ref().and_then(complaints) {
        return said_no(message);
    }
    if !errors.is_empty() {
        return said_no(errors.strip_prefix("gh: ").unwrap_or(errors).to_owned());
    }
    said_no(format!("GitHub CLI stopped with code {code}"))
}

/// GitHub's own message in an error answer, with the details it gives. REST answers have
/// a `message` beside `errors`, GraphQL ones only `errors`.
fn complaints(reply: &Value) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    parts.extend(reply["message"].as_str());
    for error in reply["errors"].as_array().into_iter().flatten() {
        let detail = error
            .as_str()
            .or_else(|| error["message"].as_str())
            .or_else(|| error["code"].as_str());
        if let Some(detail) = detail
            && !parts.contains(&detail)
        {
            parts.push(detail);
        }
    }
    (!parts.is_empty()).then(|| parts.join(": "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_are_githubs_own_words() {
        let body = br#"{"message":"Validation Failed","errors":[{"message":"A pull request already exists"}]}"#;
        let error = failed(1, body, "gh: Validation Failed (HTTP 422)\n");
        assert_eq!(error.problem, Problem::Failed);
        assert_eq!(
            error.message,
            "Validation Failed: A pull request already exists"
        );
        assert_eq!(
            failed(1, b"", "gh: Not Found (HTTP 404)").message,
            "Not Found (HTTP 404)"
        );
        assert_eq!(failed(1, b"", "").message, "GitHub CLI stopped with code 1");
    }

    #[test]
    fn not_signed_in_says_what_to_run() {
        let asks = "To get started with GitHub CLI, please run:  gh auth login";
        assert!(failed(4, b"", asks).message.contains("`gh auth login`"));
        let bad = br#"{"message":"Bad credentials"}"#;
        let error = failed(1, bad, "gh: Bad credentials (HTTP 401)");
        assert!(error.message.contains("`gh auth login`"));
    }

    #[test]
    fn a_folder_without_github_says_so() {
        let text =
            "none of the git remotes configured for this repository point to a known GitHub host";
        assert!(failed(1, b"", text).message.contains("no remote on GitHub"));
    }

    #[test]
    fn a_missing_gh_says_where_to_get_it() {
        let mut gh = Gh::new(".");
        gh.program = "gitnewton-no-such-program".into();
        let error = gh
            .run(&["--version"], None, &Cancel::default())
            .unwrap_err();
        assert_eq!(error.problem, Problem::NotStarted);
        assert_eq!(error.message, NOT_FOUND);
    }
}
