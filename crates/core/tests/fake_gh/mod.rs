//! A made-up `gh`: the test program runs itself as it.
//!
//! The test's `main` calls `answer_if_asked` first and then `start`. From then on every
//! `Gh` runs this program, which keeps a small GitHub as JSON in a folder. Each call that
//! changes something is written to `calls.txt` there.
//!
//! A `Gh` in a folder that has its own state (see `write_state`) uses that one, so tests
//! that change things don't get in each other's way.

#![allow(dead_code)]

use std::{
    fs,
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    process::exit,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

const STATE: &str = "fake-gh.json";
const CALLS: &str = "calls.txt";
const FOLDER: &str = "GITNEWTON_FAKE_GH";
const REPO: &str = "tester/notes-app";

/// Writes the first state and has every `Gh` made after this run the made-up one.
/// Call it before any other thread starts.
pub fn start(folder: &Path) {
    write_state(folder);
    let program = std::env::current_exe().expect("the test program");
    // SAFETY: nothing else runs yet, so nothing reads the environment meanwhile.
    unsafe {
        std::env::set_var("GITNEWTON_GH", program);
        std::env::set_var(FOLDER, folder);
    }
}

/// Puts a fresh state into the folder.
pub fn write_state(folder: &Path) {
    fs::create_dir_all(folder).expect("a folder for the made-up gh");
    save(folder, &first_state());
    let _ = fs::remove_file(folder.join(CALLS));
}

/// Changes one field of the state, for a test.
pub fn set(folder: &Path, field: &str, value: Value) {
    let mut state = load(folder);
    state[field] = value;
    save(folder, &state);
}

/// Somebody pushes to a pull request: its first file begins with one more line.
pub fn push_to(folder: &Path, number: u64) {
    let mut state = load(folder);
    let pull = state["pulls"]
        .as_array_mut()
        .expect("pulls")
        .iter_mut()
        .find(|pull| pull["number"] == number)
        .expect("that pull request");
    let commit = sha(9_000 + number);
    pull["headRefOid"] = json!(commit);
    let node = commit_node(&commit, "One line more", "maria", "2026-12-20T09:00:00Z");
    push(&mut pull["commits"], node);
    let patch = text(&pull["files"][0]["patch"]).replace("+1,59 @@\n", "+1,60 @@\n+// New\n");
    pull["files"][0]["patch"] = json!(patch);
    let head = text(&pull["headRefName"]).to_owned();
    state["branches"][head] = json!(commit);
    save(folder, &state);
}

/// Somebody pushes a new branch.
#[allow(dead_code, reason = "not every test program needs it")]
pub fn add_branch(folder: &Path, name: &str) {
    let mut state = load(folder);
    state["branches"][name] = json!(sha(9_900));
    save(folder, &state);
}

/// Every pull request that is open gets closed.
#[allow(dead_code, reason = "not every test program needs it")]
pub fn close_all(folder: &Path) {
    let mut state = load(folder);
    for pull in state["pulls"].as_array_mut().expect("pulls") {
        if pull["state"] == "OPEN" {
            pull["state"] = json!("CLOSED");
        }
    }
    save(folder, &state);
}

/// What was asked to change, one line each.
pub fn calls(folder: &Path) -> Vec<String> {
    let text = fs::read_to_string(folder.join(CALLS)).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

/// When this program was started as `gh`, answers and exits. Call it first in `main`.
pub fn answer_if_asked() {
    let Some(folder) = std::env::var_os(FOLDER) else {
        return;
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return;
    }
    let here = std::env::current_dir().unwrap_or_default();
    let folder = if here.join(STATE).is_file() {
        here
    } else {
        PathBuf::from(folder)
    };
    exit(run(&folder, &args));
}

fn load(folder: &Path) -> Value {
    let text = fs::read(folder.join(STATE)).expect("the state");
    serde_json::from_slice(&text).expect("the state as JSON")
}

fn save(folder: &Path, state: &Value) {
    let new = folder.join("fake-gh.new");
    fs::write(&new, state.to_string()).expect("write the state");
    fs::rename(new, folder.join(STATE)).expect("replace the state");
}

/// Only one call at a time may use a state.
struct Lock(PathBuf);

impl Lock {
    fn take(folder: &Path) -> Self {
        let path = folder.join("fake-gh.lock");
        // A call that was stopped may leave the file behind, so don't wait for ever.
        for _ in 0..200 {
            let made = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path);
            if made.is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        Self(path)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// An answer that is not a success: the HTTP code and what GitHub says.
struct No(u16, Value);

fn no(code: u16, message: &str) -> No {
    No(code, json!({ "message": message }))
}

fn not_found() -> No {
    no(404, "Not Found")
}

fn run(folder: &Path, args: &[String]) -> i32 {
    let trouble = text(&load(folder)["trouble"]).to_owned();
    match trouble.as_str() {
        "signed-out" => {
            eprintln!("To get started with GitHub CLI, please run:  gh auth login");
            return 4;
        }
        "no-remote" => {
            eprintln!(
                "none of the git remotes configured for this repository point to a known \
                 GitHub host. To tell gh about a new GitHub host, please use `gh auth login`"
            );
            return 1;
        }
        "slow" => thread::sleep(Duration::from_secs(30)),
        _ => {}
    }

    let mut input = String::new();
    if args.iter().any(|arg| arg == "--input") {
        std::io::stdin()
            .read_to_string(&mut input)
            .expect("the input");
    }
    let body: Value = serde_json::from_str(&input).unwrap_or(Value::Null);

    let _lock = Lock::take(folder);
    let mut state = load(folder);
    let before = state.clone();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let answer = match words.as_slice() {
        ["repo", "view", ..] => Ok(state["repo"].clone()),
        ["api", "graphql", ..] => graphql(folder, &mut state, &trouble, &body),
        ["api", "--method", method, path, ..] => {
            if *method != "GET" {
                log(folder, &format!("{method} {path} {body}"));
            }
            rest(&mut state, method, path, &body)
        }
        _ => Err(no(400, &format!("the made-up gh does not know: {args:?}"))),
    };
    match answer {
        Ok(answer) => {
            if state != before {
                save(folder, &state);
            }
            if !answer.is_null() {
                println!("{answer}");
            }
            // Like `gh`, which fails when GraphQL complains.
            if trouble == "partial" && !answer["errors"].is_null() {
                eprintln!("gh: {}", text(&answer["errors"][0]["message"]));
                return 1;
            }
            0
        }
        Err(No(code, body)) => {
            println!("{body}");
            eprintln!("gh: {} (HTTP {code})", text(&body["message"]));
            1
        }
    }
}

fn log(folder: &Path, line: &str) {
    let file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join(CALLS));
    writeln!(file.expect("the list of calls"), "{line}").expect("write a call");
}

// ---- Small helpers.

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn push(array: &mut Value, item: Value) {
    array.as_array_mut().expect("a list").push(item);
}

/// A new id, unlike all before.
fn id(state: &mut Value, kind: &str) -> String {
    let next = state["next"].as_u64().unwrap_or(1000) + 1;
    state["next"] = json!(next);
    format!("{kind}_{next}")
}

fn sha(seed: u64) -> String {
    format!("{:040x}", seed.wrapping_mul(0x9E37_79B9_7F4A_7C15))
}

fn now() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64);
    // Howard Hinnant's `civil_from_days`.
    let days = seconds.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    let in_day = seconds.rem_euclid(86_400);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        in_day / 3600,
        in_day / 60 % 60,
        in_day % 60
    )
}

fn pull_at(state: &Value, number: u64) -> Result<usize, No> {
    list(&state["pulls"])
        .iter()
        .position(|pull| pull["number"] == number)
        .ok_or_else(not_found)
}

fn pull_by_id(state: &Value, id: &Value) -> Result<usize, No> {
    list(&state["pulls"])
        .iter()
        .position(|pull| pull["id"] == *id)
        .ok_or_else(|| no(422, "Could not resolve to a node with that id"))
}

fn happened(state: &mut Value, at: usize, kind: &str, mut more: Value) {
    more["__typename"] = json!(kind);
    more["actor"] = json!({ "login": state["me"] });
    more["createdAt"] = json!(now());
    state["pulls"][at]["updatedAt"] = json!(now());
    push(&mut state["pulls"][at]["timeline"], more);
}

fn new_comment(state: &mut Value, kind: &str, body: &Value) -> Value {
    json!({
        "id": id(state, kind),
        "author": { "login": state["me"] },
        "createdAt": now(),
        "body": body,
        "lastEditedAt": null,
    })
}

// ---- GraphQL.

/// One page of a list. `page` in the state makes pages small, to try following them.
fn connection(state: &Value, nodes: Vec<Value>, after: &Value) -> Value {
    let size = state["page"]
        .as_u64()
        .map_or(usize::MAX, |size| size as usize);
    let from: usize = text(after).parse().unwrap_or(0).min(nodes.len());
    let to = from.saturating_add(size).min(nodes.len());
    json!({
        "pageInfo": { "hasNextPage": to < nodes.len(), "endCursor": to.to_string() },
        "nodes": nodes[from..to],
    })
}

fn shown_comment(state: &Value, comment: &Value) -> Value {
    let mine = comment["author"]["login"] == state["me"];
    let mut comment = comment.clone();
    comment["viewerCanUpdate"] = json!(mine);
    comment["viewerCanDelete"] = json!(true);
    comment
}

fn shown_thread(state: &Value, thread: &Value) -> Value {
    let resolved = thread["isResolved"] == true;
    let mut shown = thread.clone();
    shown["viewerCanResolve"] = json!(!resolved);
    shown["viewerCanUnresolve"] = json!(resolved);
    shown["viewerCanReply"] = json!(true);
    let comments = list(&thread["comments"])
        .iter()
        .map(|comment| shown_comment(state, comment))
        .collect();
    shown["comments"] = connection(state, comments, &Value::Null);
    shown
}

fn labels_of(state: &Value, pull: &Value) -> Value {
    let found: Vec<Value> = list(&pull["labels"])
        .iter()
        .map(|name| {
            list(&state["labels"])
                .iter()
                .find(|label| label["name"] == *name)
                .cloned()
                .unwrap_or_else(|| json!({ "name": name, "color": "888888" }))
        })
        .collect();
    json!({ "nodes": found })
}

fn comment_count(pull: &Value) -> usize {
    let plain = list(&pull["timeline"])
        .iter()
        .filter(|item| item["__typename"] == "IssueComment")
        .count();
    let on_lines: usize = list(&pull["threads"])
        .iter()
        .map(|thread| list(&thread["comments"]).len())
        .sum();
    plain + on_lines
}

fn rollup(checks: &[Value]) -> Value {
    if checks.is_empty() {
        return Value::Null;
    }
    let is = |words: &[&str]| {
        checks.iter().any(|check| {
            words.contains(&text(&check["conclusion"])) || words.contains(&text(&check["state"]))
        })
    };
    let running = checks
        .iter()
        .any(|check| check["status"] == "IN_PROGRESS" || check["state"] == "PENDING");
    json!(if is(&["FAILURE", "ERROR"]) {
        "FAILURE"
    } else if running {
        "PENDING"
    } else {
        "SUCCESS"
    })
}

/// A pull request as the queries ask for it.
fn shown(state: &Value, pull: &Value, after: &Value) -> Value {
    let mut shown = pull.clone();
    let checks = list(&pull["checks"]);
    shown["labels"] = labels_of(state, pull);
    shown["totalCommentsCount"] = json!(comment_count(pull));
    shown["tip"] = json!({ "nodes": [{ "commit": { "statusCheckRollup": if checks.is_empty() {
        Value::Null
    } else {
        json!({
            "state": rollup(checks),
            "contexts": connection(state, checks.to_vec(), after),
        })
    } } }] });
    let timeline = list(&pull["timeline"])
        .iter()
        .map(|item| match text(&item["__typename"]) {
            "IssueComment" => shown_comment(state, item),
            _ => item.clone(),
        })
        .collect();
    shown["timelineItems"] = connection(state, timeline, after);
    let threads = list(&pull["threads"])
        .iter()
        .map(|thread| shown_thread(state, thread))
        .collect();
    shown["reviewThreads"] = connection(state, threads, after);
    let commits = connection(state, list(&pull["commits"]).to_vec(), after);
    shown["all"] = commits.clone();
    shown["commits"] = commits;
    let exists = !state["branches"][text(&pull["headRefName"])].is_null();
    shown["headRef"] = if exists {
        json!({ "id": "REF" })
    } else {
        Value::Null
    };
    shown["headRepository"] = json!({ "nameWithOwner": REPO });
    shown["url"] = json!(format!("https://github.com/{REPO}/pull/{}", pull["number"]));
    shown["additions"] = json!(total(&pull["files"], "additions"));
    shown["deletions"] = json!(total(&pull["files"], "deletions"));
    shown["changedFiles"] = json!(list(&pull["files"]).len());
    shown["viewerCanUpdate"] = json!(true);
    let assignees: Vec<Value> = list(&pull["assignees"])
        .iter()
        .map(|who| json!({ "login": who }))
        .collect();
    shown["assignees"] = json!({ "nodes": assignees });
    let requests: Vec<Value> = list(&pull["asked"])
        .iter()
        .map(|who| json!({ "requestedReviewer": reviewer(text(who)) }))
        .collect();
    shown["reviewRequests"] = json!({ "nodes": requests });
    shown
}

fn reviewer(who: &str) -> Value {
    if who.contains('/') {
        json!({ "combinedSlug": who })
    } else {
        json!({ "login": who })
    }
}

fn total(files: &Value, field: &str) -> u64 {
    list(files)
        .iter()
        .filter_map(|file| file[field].as_u64())
        .sum()
}

fn matches(state: &Value, pull: &Value, word: &str) -> bool {
    let wanted = |value: &str| {
        if value == "@me" {
            text(&state["me"]).to_owned()
        } else {
            value.to_owned()
        }
    };
    match word.split_once(':') {
        Some(("repo", repo)) => repo == REPO,
        Some(("is", "pr")) | Some(("sort", _)) => true,
        Some(("is", "open")) => pull["state"] == "OPEN",
        Some(("is", "closed")) => pull["state"] != "OPEN",
        Some(("is", "merged")) => pull["state"] == "MERGED",
        Some(("is", "unmerged")) => pull["state"] != "MERGED",
        Some(("author", who)) => pull["author"]["login"] == wanted(who),
        Some(("label", name)) => list(&pull["labels"]).iter().any(|label| label == name),
        _ => text(&pull["title"])
            .to_lowercase()
            .contains(&word.to_lowercase()),
    }
}

fn graphql(folder: &Path, state: &mut Value, trouble: &str, body: &Value) -> Result<Value, No> {
    let query = text(&body["query"]);
    let variables = &body["variables"];
    if trouble == "graphql" {
        return Ok(json!({ "data": null, "errors": [{ "message": "Something went wrong" }] }));
    }
    let data = if query.starts_with("mutation") {
        let name = query
            .split("){")
            .nth(1)
            .and_then(|rest| rest.split('(').next())
            .unwrap_or_default();
        log(folder, &format!("mutation {name} {}", variables["input"]));
        mutation(state, name, &variables["input"])?;
        json!({ name: { "clientMutationId": null } })
    } else if query.contains("viewer{login}") {
        json!({
            "viewer": { "login": state["me"] },
            "repository": { "autoMergeAllowed": true, "viewerDefaultMergeMethod": "SQUASH" },
        })
    } else if query.contains("pullRequests(states:") {
        let list = newest(state, &variables["states"], &variables["after"]);
        json!({ "repository": { "pullRequests": list } })
    } else if query.contains("search(type:ISSUE") {
        json!({ "search": search(state, text(&variables["q"]), &variables["after"]) })
    } else if query.contains("pullRequest(number:$number)") {
        let number = variables["number"].as_u64().unwrap_or_default();
        let found = match pull_at(state, number) {
            Ok(at) => shown(state, &state["pulls"][at], &variables["after"]),
            Err(_) => Value::Null,
        };
        json!({ "repository": { "pullRequest": found } })
    } else if query.contains("IssueComment{body}") {
        let everything = list(&state["pulls"]).iter().flat_map(|pull| {
            let on_lines = list(&pull["threads"]).iter();
            let on_lines = on_lines.flat_map(|thread| list(&thread["comments"]));
            list(&pull["timeline"]).iter().chain(on_lines)
        });
        let mut found = everything.filter(|item| item["id"] == variables["id"]);
        json!({ "node": found.next().map(|item| json!({ "body": item["body"] })) })
    } else if query.contains("node(id:$id)") {
        let comments = list(&state["pulls"])
            .iter()
            .flat_map(|pull| list(&pull["threads"]))
            .find(|thread| thread["id"] == variables["id"])
            .map(|thread| list(&thread["comments"]))
            .unwrap_or_default();
        let comments = comments
            .iter()
            .map(|comment| shown_comment(state, comment))
            .collect();
        json!({ "node": { "comments": connection(state, comments, &variables["after"]) } })
    } else {
        return Err(no(400, "the made-up gh does not know this query"));
    };
    // Something is left out, as GitHub does for what the user may not see.
    if trouble == "partial" && !query.contains("viewer{login}") {
        return Ok(json!({
            "data": data,
            "errors": [{
                "type": "FORBIDDEN",
                "message": "You may not see this team",
                "path": ["repository", "pullRequest", "reviewRequests", "nodes", 0, "requestedReviewer"],
            }],
        }));
    }
    if trouble == "no-threads" && query.contains("pullRequest(number:$number)") {
        let mut data = data;
        data["repository"]["pullRequest"]["reviewThreads"] = Value::Null;
        return Ok(json!({
            "data": data,
            "errors": [{
                "message": "It took too long",
                "path": ["repository", "pullRequest", "reviewThreads"],
            }],
        }));
    }
    Ok(json!({ "data": data }))
}

/// The repo's own list of pull requests, newest first. No `states` means all.
fn newest(state: &Value, states: &Value, after: &Value) -> Value {
    let mut found: Vec<&Value> = list(&state["pulls"])
        .iter()
        .filter(|pull| states.is_null() || list(states).contains(&pull["state"]))
        .collect();
    found.sort_by(|a, b| text(&b["createdAt"]).cmp(text(&a["createdAt"])));
    let total = found.len();
    let nodes = found
        .into_iter()
        .map(|pull| shown(state, pull, &Value::Null))
        .collect();
    let mut page = connection(state, nodes, after);
    page["totalCount"] = json!(total);
    page
}

fn search(state: &Value, words: &str, after: &Value) -> Value {
    let mut found: Vec<&Value> = list(&state["pulls"])
        .iter()
        .filter(|pull| {
            words
                .split_whitespace()
                .all(|word| matches(state, pull, word))
        })
        .collect();
    found.sort_by(|a, b| text(&b["createdAt"]).cmp(text(&a["createdAt"])));
    let total = found.len();
    let nodes = found
        .into_iter()
        .map(|pull| shown(state, pull, &Value::Null))
        .collect();
    let mut page = connection(state, nodes, after);
    page["issueCount"] = json!(total);
    page
}

/// Finds a comment by its id, and does something with the list it is in.
fn with_comment(
    state: &mut Value,
    id: &Value,
    change: impl Fn(&mut Vec<Value>, usize),
) -> Result<(), No> {
    for pull in state["pulls"].as_array_mut().expect("pulls") {
        let items = pull["timeline"].as_array_mut().expect("timeline");
        if let Some(at) = items.iter().position(|item| item["id"] == *id) {
            change(items, at);
            return Ok(());
        }
        for thread in pull["threads"].as_array_mut().expect("threads") {
            let comments = thread["comments"].as_array_mut().expect("comments");
            if let Some(at) = comments.iter().position(|comment| comment["id"] == *id) {
                change(comments, at);
                return Ok(());
            }
        }
    }
    Err(no(422, "Could not resolve to a node with that id"))
}

fn thread_at(state: &Value, id: &Value) -> Result<(usize, usize), No> {
    for (pull, found) in list(&state["pulls"]).iter().enumerate() {
        if let Some(thread) = list(&found["threads"]).iter().position(|t| t["id"] == *id) {
            return Ok((pull, thread));
        }
    }
    Err(no(422, "Could not resolve to a node with that id"))
}

fn mutation(state: &mut Value, name: &str, input: &Value) -> Result<(), No> {
    match name {
        "updateIssueComment" | "updatePullRequestReviewComment" => {
            let key = if input["id"].is_null() {
                &input["pullRequestReviewCommentId"]
            } else {
                &input["id"]
            };
            with_comment(state, key, |comments, at| {
                comments[at]["body"] = input["body"].clone();
                comments[at]["lastEditedAt"] = json!(now());
            })?;
        }
        "deleteIssueComment" | "deletePullRequestReviewComment" => {
            with_comment(state, &input["id"], |comments, at| {
                comments.remove(at);
            })?;
            for pull in state["pulls"].as_array_mut().expect("pulls") {
                let threads = pull["threads"].as_array_mut().expect("threads");
                threads.retain(|thread| !list(&thread["comments"]).is_empty());
            }
        }
        "addPullRequestReviewThreadReply" => {
            let (pull, thread) = thread_at(state, &input["pullRequestReviewThreadId"])?;
            let mut comment = new_comment(state, "PRRC", &input["body"]);
            comment["state"] = json!("SUBMITTED");
            comment["pullRequestReview"] = json!({ "id": id(state, "PRR") });
            comment["diffHunk"] =
                state["pulls"][pull]["threads"][thread]["comments"][0]["diffHunk"].clone();
            push(
                &mut state["pulls"][pull]["threads"][thread]["comments"],
                comment,
            );
        }
        "resolveReviewThread" | "unresolveReviewThread" => {
            let (pull, thread) = thread_at(state, &input["threadId"])?;
            state["pulls"][pull]["threads"][thread]["isResolved"] =
                json!(name == "resolveReviewThread");
        }
        "enablePullRequestAutoMerge" => {
            let at = pull_by_id(state, &input["pullRequestId"])?;
            if input["expectedHeadOid"] != state["pulls"][at]["headRefOid"] {
                return Err(no(422, "Head branch was modified"));
            }
            state["pulls"][at]["autoMergeRequest"] = json!({
                "mergeMethod": input["mergeMethod"],
                "commitHeadline": input["commitHeadline"],
                "commitBody": input["commitBody"],
            });
        }
        "disablePullRequestAutoMerge" => {
            let at = pull_by_id(state, &input["pullRequestId"])?;
            state["pulls"][at]["autoMergeRequest"] = Value::Null;
        }
        "convertPullRequestToDraft" | "markPullRequestReadyForReview" => {
            let at = pull_by_id(state, &input["pullRequestId"])?;
            let draft = name == "convertPullRequestToDraft";
            state["pulls"][at]["isDraft"] = json!(draft);
            state["pulls"][at]["mergeStateStatus"] = json!(if draft { "DRAFT" } else { "CLEAN" });
            let kind = if draft {
                "ConvertToDraftEvent"
            } else {
                "ReadyForReviewEvent"
            };
            happened(state, at, kind, json!({}));
        }
        _ => return Err(no(400, &format!("unknown mutation {name}"))),
    }
    Ok(())
}

// ---- REST.

fn unescape(part: &str) -> String {
    let bytes = part.as_bytes();
    let mut plain = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let hex = part.get(at + 1..at + 3);
        match hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) if bytes[at] == b'%' => {
                plain.push(byte);
                at += 3;
            }
            _ => {
                plain.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&plain).into_owned()
}

/// The page of a list that `?per_page=N&page=K` asks for.
fn page_of(items: &[Value], query: &str) -> Value {
    let number = |name: &str, or: usize| {
        query
            .split('&')
            .find_map(|part| part.strip_prefix(name)?.strip_prefix('=')?.parse().ok())
            .unwrap_or(or)
    };
    let size = number("per_page", 30);
    let skip = (number("page", 1).max(1) - 1) * size;
    json!(items.iter().skip(skip).take(size).collect::<Vec<_>>())
}

fn rest(state: &mut Value, method: &str, path: &str, body: &Value) -> Result<Value, No> {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let rest = path
        .strip_prefix(&format!("repos/{REPO}"))
        .ok_or_else(not_found)?;
    let parts: Vec<&str> = rest.split('/').filter(|part| !part.is_empty()).collect();
    let number = |part: &str| part.parse::<u64>().map_err(|_| not_found());
    match (method, parts.as_slice()) {
        ("GET", []) => Ok(json!({ "default_branch": "main" })),
        ("GET", ["labels"]) => Ok(page_of(list(&state["labels"]), query)),
        ("GET", ["assignees"]) => {
            let people: Vec<Value> = list(&state["people"])
                .iter()
                .map(|who| json!({ "login": who }))
                .collect();
            Ok(page_of(&people, query))
        }
        ("GET", ["branches"]) => {
            let branches: Vec<Value> = state["branches"]
                .as_object()
                .expect("branches")
                .keys()
                .map(|name| json!({ "name": name }))
                .collect();
            Ok(page_of(&branches, query))
        }
        ("GET", ["commits", commit]) => {
            let files = list(&state["pulls"])
                .iter()
                .find(|pull| {
                    list(&pull["commits"])
                        .iter()
                        .any(|found| found["commit"]["oid"] == *commit)
                })
                .map(|pull| list(&pull["files"]))
                .ok_or_else(|| no(422, "No commit found for SHA"))?;
            Ok(json!({ "sha": commit, "files": page_of(files, query) }))
        }
        ("GET", ["git", "ref", "heads", branch @ ..]) => {
            let sha = &state["branches"][unescape(&branch.join("/"))];
            if sha.is_null() {
                return Err(not_found());
            }
            Ok(json!({ "object": { "sha": sha } }))
        }
        ("DELETE", ["git", "refs", "heads", branch @ ..]) => {
            let name = unescape(&branch.join("/"));
            let branches = state["branches"].as_object_mut().expect("branches");
            branches
                .remove(&name)
                .ok_or_else(|| no(422, "Reference does not exist"))?;
            let author = list(&state["pulls"])
                .iter()
                .position(|pull| pull["headRefName"] == name.as_str());
            if let Some(at) = author {
                happened(
                    state,
                    at,
                    "HeadRefDeletedEvent",
                    json!({ "headRefName": name }),
                );
            }
            Ok(Value::Null)
        }
        ("POST", ["pulls"]) => create(state, body),
        ("GET", ["pulls", n, "files"]) => {
            let at = pull_at(state, number(n)?)?;
            let pull = &state["pulls"][at];
            let mut files = list(&pull["files"]).to_vec();
            for file in &mut files {
                let version = text(&pull["headRefOid"]);
                file["contents_url"] = json!(format!("https://example.com/x?ref={version}"));
            }
            Ok(page_of(&files, query))
        }
        ("GET", ["pulls", n]) => {
            let pull = &state["pulls"][pull_at(state, number(n)?)?];
            Ok(json!({ "title": pull["title"], "body": pull["body"] }))
        }
        ("GET", ["pulls"]) => {
            let base = query.split('&').find_map(|part| part.strip_prefix("base="));
            let base = unescape(base.unwrap_or_default());
            let found = list(&state["pulls"])
                .iter()
                .filter(|pull| pull["state"] == "OPEN" && pull["baseRefName"] == base.as_str());
            Ok(json!(found.collect::<Vec<_>>()))
        }
        ("PATCH", ["pulls", n]) => {
            let at = pull_at(state, number(n)?)?;
            edit(state, at, body)
        }
        ("PUT", ["pulls", n, "merge"]) => {
            let at = pull_at(state, number(n)?)?;
            merge(state, at, body)
        }
        ("PUT", ["pulls", n, "update-branch"]) => {
            let at = pull_at(state, number(n)?)?;
            update_branch(state, at, body)
        }
        ("POST", ["pulls", n, "reviews"]) => {
            let at = pull_at(state, number(n)?)?;
            review(state, at, body)
        }
        ("POST", ["pulls", n, "comments"]) => {
            let at = pull_at(state, number(n)?)?;
            let review = id(state, "PRR");
            add_thread(state, at, &review, body)?;
            Ok(json!({}))
        }
        ("POST", ["issues", n, "comments"]) => {
            let at = pull_at(state, number(n)?)?;
            let mut comment = new_comment(state, "IC", &body["body"]);
            comment["__typename"] = json!("IssueComment");
            push(&mut state["pulls"][at]["timeline"], comment);
            state["pulls"][at]["updatedAt"] = json!(now());
            Ok(json!({}))
        }
        ("POST", ["issues", n, "labels"]) => {
            let at = pull_at(state, number(n)?)?;
            for name in list(&body["labels"]) {
                if !list(&state["pulls"][at]["labels"]).contains(name) {
                    push(&mut state["pulls"][at]["labels"], name.clone());
                    happened(
                        state,
                        at,
                        "LabeledEvent",
                        json!({ "label": { "name": name } }),
                    );
                }
            }
            Ok(json!([]))
        }
        ("DELETE", ["issues", n, "labels", label]) => {
            let at = pull_at(state, number(n)?)?;
            let name = unescape(label);
            let labels = state["pulls"][at]["labels"].as_array_mut().expect("labels");
            let before = labels.len();
            labels.retain(|label| *label != name.as_str());
            if labels.len() == before {
                return Err(no(404, "Label does not exist"));
            }
            happened(
                state,
                at,
                "UnlabeledEvent",
                json!({ "label": { "name": name } }),
            );
            Ok(json!([]))
        }
        ("POST" | "DELETE", ["issues", n, "assignees"]) => {
            let at = pull_at(state, number(n)?)?;
            let on = method == "POST";
            for who in list(&body["assignees"]) {
                toggle(&mut state["pulls"][at]["assignees"], who, on);
                let kind = if on {
                    "AssignedEvent"
                } else {
                    "UnassignedEvent"
                };
                happened(state, at, kind, json!({ "assignee": { "login": who } }));
            }
            Ok(json!({}))
        }
        ("POST" | "DELETE", ["pulls", n, "requested_reviewers"]) => {
            let at = pull_at(state, number(n)?)?;
            let on = method == "POST";
            let mut names: Vec<Value> = list(&body["reviewers"]).to_vec();
            for team in list(&body["team_reviewers"]) {
                names.push(json!(format!("tester/{}", text(team))));
            }
            for who in names {
                if on && who == state["pulls"][at]["author"]["login"] {
                    return Err(no(
                        422,
                        "Review cannot be requested from pull request author.",
                    ));
                }
                toggle(&mut state["pulls"][at]["asked"], &who, on);
                let kind = if on {
                    "ReviewRequestedEvent"
                } else {
                    "ReviewRequestRemovedEvent"
                };
                let asked = reviewer(text(&who));
                happened(state, at, kind, json!({ "requestedReviewer": asked }));
            }
            Ok(json!({}))
        }
        _ => Err(not_found()),
    }
}

fn toggle(names: &mut Value, who: &Value, on: bool) {
    let names = names.as_array_mut().expect("names");
    names.retain(|name| name != who);
    if on {
        names.push(who.clone());
    }
}

fn create(state: &mut Value, body: &Value) -> Result<Value, No> {
    let head = text(&body["head"]);
    let commit = state["branches"][head].clone();
    let base_exists = !state["branches"][text(&body["base"])].is_null();
    let invalid = |detail: &str| {
        No(
            422,
            json!({ "message": "Validation Failed", "errors": [{ "message": detail }] }),
        )
    };
    if commit.is_null() || !base_exists {
        return Err(invalid("No such branch"));
    }
    if list(&state["pulls"])
        .iter()
        .any(|pull| pull["state"] == "OPEN" && pull["headRefName"] == head)
    {
        return Err(invalid(&format!(
            "A pull request already exists for tester:{head}."
        )));
    }
    let number = list(&state["pulls"])
        .iter()
        .filter_map(|pull| pull["number"].as_u64())
        .max()
        .unwrap_or(0)
        + 1;
    let me = text(&state["me"]).to_owned();
    let mut pull = blank(number, text(&body["title"]), &me, head);
    pull["baseRefName"] = body["base"].clone();
    pull["body"] = body["body"].clone();
    pull["isDraft"] = body["draft"].clone();
    pull["headRefOid"] = commit.clone();
    pull["commits"] = json!([commit_node(
        text(&commit),
        text(&body["title"]),
        &me,
        &now()
    )]);
    pull["createdAt"] = json!(now());
    pull["updatedAt"] = json!(now());
    push(&mut state["pulls"], pull);
    Ok(json!({ "number": number }))
}

fn edit(state: &mut Value, at: usize, body: &Value) -> Result<Value, No> {
    if let Some(wanted) = body["state"].as_str() {
        let pull = &mut state["pulls"][at];
        if pull["state"] == "MERGED" {
            return Err(no(422, "A merged pull request can't be reopened"));
        }
        let open = wanted == "open";
        pull["state"] = json!(if open { "OPEN" } else { "CLOSED" });
        let kind = if open { "ReopenedEvent" } else { "ClosedEvent" };
        happened(state, at, kind, json!({}));
    }
    if let Some(title) = body["title"].as_str() {
        let previous = state["pulls"][at]["title"].clone();
        if previous != title {
            state["pulls"][at]["title"] = json!(title);
            let change = json!({ "previousTitle": previous, "currentTitle": title });
            happened(state, at, "RenamedTitleEvent", change);
        }
    }
    if !body["body"].is_null() {
        state["pulls"][at]["body"] = body["body"].clone();
    }
    if let Some(base) = body["base"].as_str() {
        if state["branches"][base].is_null() {
            return Err(no(422, "Proposed base branch was not found"));
        }
        let previous = state["pulls"][at]["baseRefName"].clone();
        state["pulls"][at]["baseRefName"] = json!(base);
        let change = json!({ "previousRefName": previous, "currentRefName": base });
        happened(state, at, "BaseRefChangedEvent", change);
    }
    Ok(json!({}))
}

fn merge(state: &mut Value, at: usize, body: &Value) -> Result<Value, No> {
    let pull = &state["pulls"][at];
    if pull["state"] != "OPEN" || pull["isDraft"] == true || pull["mergeable"] == "CONFLICTING" {
        return Err(no(405, "Pull Request is not mergeable"));
    }
    if body["sha"] != pull["headRefOid"] {
        return Err(no(
            409,
            "Head branch was modified. Review and try the merge again.",
        ));
    }
    let base = text(&pull["baseRefName"]).to_owned();
    let me = state["me"].clone();
    state["pulls"][at]["state"] = json!("MERGED");
    state["pulls"][at]["mergedBy"] = json!({ "login": me });
    state["pulls"][at]["autoMergeRequest"] = Value::Null;
    state["pulls"][at]["mergeable"] = json!("UNKNOWN");
    state["pulls"][at]["mergeStateStatus"] = json!("UNKNOWN");
    let merged = sha(99 + at as u64);
    state["branches"][&base] = json!(merged);
    happened(state, at, "MergedEvent", json!({ "mergeRefName": base }));
    Ok(json!({ "merged": true, "sha": merged }))
}

fn update_branch(state: &mut Value, at: usize, body: &Value) -> Result<Value, No> {
    if body["expected_head_sha"] != state["pulls"][at]["headRefOid"] {
        return Err(no(422, "expected head sha didn't match current head ref."));
    }
    let commit = sha(500 + state["next"].as_u64().unwrap_or(0));
    id(state, "C");
    let pull = &state["pulls"][at];
    let head = text(&pull["headRefName"]).to_owned();
    let message = format!("Merge branch '{}' into {head}", text(&pull["baseRefName"]));
    let me = text(&state["me"]).to_owned();
    state["branches"][&head] = json!(commit);
    state["pulls"][at]["headRefOid"] = json!(commit);
    state["pulls"][at]["mergeStateStatus"] = json!("CLEAN");
    let node = commit_node(&commit, &message, &me, &now());
    push(&mut state["pulls"][at]["commits"], node);
    Ok(json!({ "message": "Updating pull request branch." }))
}

fn review(state: &mut Value, at: usize, body: &Value) -> Result<Value, No> {
    let verdict = match text(&body["event"]) {
        "APPROVE" => "APPROVED",
        "REQUEST_CHANGES" => "CHANGES_REQUESTED",
        "COMMENT" => "COMMENTED",
        _ => return Err(no(422, "Invalid event")),
    };
    let own = state["pulls"][at]["author"]["login"] == state["me"];
    if own && verdict != "COMMENTED" {
        let what = if verdict == "APPROVED" {
            "approve"
        } else {
            "request changes on"
        };
        return Err(No(
            422,
            json!({
                "message": "Unprocessable Entity",
                "errors": [format!("Can not {what} your own pull request")],
            }),
        ));
    }
    let review = id(state, "PRR");
    for draft in list(&body["comments"]) {
        add_thread(state, at, &review, draft)?;
    }
    let node = json!({
        "__typename": "PullRequestReview",
        "id": review,
        "author": { "login": state["me"] },
        "createdAt": now(),
        "submittedAt": now(),
        "state": verdict,
        "body": body["body"],
    });
    push(&mut state["pulls"][at]["timeline"], node);
    state["pulls"][at]["reviewDecision"] = match verdict {
        "APPROVED" => json!("APPROVED"),
        "CHANGES_REQUESTED" => json!("CHANGES_REQUESTED"),
        _ => state["pulls"][at]["reviewDecision"].clone(),
    };
    state["pulls"][at]["updatedAt"] = json!(now());
    Ok(json!({ "id": 1 }))
}

/// The patch up to the line that is commented on, as GitHub quotes it.
fn hunk_up_to(patch: &str, line: u64, left: bool) -> Option<String> {
    let (mut old, mut new) = (0, 0);
    let mut hunk = Vec::new();
    for row in patch.lines() {
        if let Some(ranges) = row.strip_prefix("@@ ") {
            let mut starts = ranges.split(' ').map(|range| {
                let range = range.trim_start_matches(['-', '+']);
                range.split(',').next().and_then(|n| n.parse::<u64>().ok())
            });
            old = starts.next().flatten()?;
            new = starts.next().flatten()?;
            hunk = vec![row];
            continue;
        }
        hunk.push(row);
        let mark = row.chars().next().unwrap_or(' ');
        let here = match (left, mark) {
            (true, '-' | ' ') => old == line,
            (false, '+' | ' ') => new == line,
            _ => false,
        };
        old += u64::from(mark != '+');
        new += u64::from(mark != '-');
        if here {
            return Some(hunk.join("\n"));
        }
    }
    None
}

fn add_thread(state: &mut Value, at: usize, review: &str, draft: &Value) -> Result<(), No> {
    let line = draft["line"].as_u64().unwrap_or(0);
    let left = draft["side"] == "LEFT";
    let hunk = list(&state["pulls"][at]["files"])
        .iter()
        .find(|file| file["filename"] == draft["path"])
        .and_then(|file| hunk_up_to(text(&file["patch"]), line, left))
        .ok_or_else(|| no(422, "Line could not be resolved"))?;
    let mut comment = new_comment(state, "PRRC", &draft["body"]);
    comment["state"] = json!("SUBMITTED");
    comment["pullRequestReview"] = json!({ "id": review });
    comment["diffHunk"] = json!(hunk);
    let thread = json!({
        "id": id(state, "PRRT"),
        "path": draft["path"],
        "line": line,
        "diffSide": draft["side"],
        "subjectType": "LINE",
        "isResolved": false,
        "isOutdated": false,
        "comments": [comment],
    });
    push(&mut state["pulls"][at]["threads"], thread);
    Ok(())
}

// ---- The first state.

fn commit_node(oid: &str, message: &str, who: &str, time: &str) -> Value {
    json!({ "commit": {
        "oid": oid,
        "message": message,
        "committedDate": time,
        "author": { "name": who, "user": { "login": who } },
    } })
}

/// An open pull request that nothing has happened to.
fn blank(number: u64, title: &str, author: &str, head: &str) -> Value {
    json!({
        "number": number,
        "id": format!("PR_{number}"),
        "title": title,
        "state": "OPEN",
        "isDraft": false,
        "author": { "login": author },
        "createdAt": format!("2026-12-{:02}T09:00:00Z", 10 + number),
        "updatedAt": format!("2026-12-{:02}T15:00:00Z", 10 + number),
        "headRefName": head,
        "baseRefName": "main",
        "headRefOid": sha(number * 10 + 2),
        "labels": [],
        "reviewDecision": null,
        "body": "",
        "mergeable": "MERGEABLE",
        "mergeStateStatus": "CLEAN",
        "autoMergeRequest": null,
        "mergedBy": null,
        "assignees": [],
        "asked": [],
        "timeline": [],
        "threads": [],
        "commits": [],
        "checks": [],
        "files": [],
    })
}

fn changed(name: &str, status: &str, added: u32, removed: u32, patch: &str) -> Value {
    json!({
        "filename": name,
        "status": status,
        "additions": added,
        "deletions": removed,
        "changes": added + removed,
        "sha": sha(u64::from(added) + 7),
        "patch": patch,
    })
}

/// The new file of pull request 5, long enough to scroll.
fn export_patch() -> (u32, String) {
    let code = r#"//! Saves the notes as a PDF file.

use std::{fs, io::Write as _};

use crate::notes::Note;

const PAGE_HEIGHT: u32 = 842;
const MARGIN: u32 = 56;
const LINE: u32 = 16;

/// Writes all notes to `path`, one page after another.
pub fn save(notes: &[Note], path: &str) {
    let pages = pages(notes);
    let mut file = fs::File::create(path).unwrap();
    writeln!(file, "%PDF-1.4").unwrap();
    for (number, page) in pages.iter().enumerate() {
        write_page(&mut file, number, page);
    }
}

/// Splits the lines of all notes into pages.
fn pages(notes: &[Note]) -> Vec<Vec<String>> {
    let per_page = ((PAGE_HEIGHT - 2 * MARGIN) / LINE) as usize;
    let lines: Vec<String> = notes
        .iter()
        .flat_map(|note| {
            std::iter::once(note.title.clone())
                .chain(note.text.lines().map(str::to_owned))
                .chain(std::iter::once(String::new()))
        })
        .collect();
    lines.chunks(per_page).map(<[String]>::to_vec).collect()
}

fn write_page(file: &mut fs::File, number: usize, lines: &[String]) {
    writeln!(file, "% page {}", number + 1).unwrap();
    let mut height = PAGE_HEIGHT - MARGIN;
    for line in lines {
        writeln!(file, "BT /F1 11 Tf {MARGIN} {height} Td ({}) Tj ET", escape(line)).unwrap();
        height -= LINE;
    }
}

/// Brackets and backslashes mean something in PDF.
fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brackets_are_escaped() {
        assert_eq!(escape("(a)"), "\\(a\\)");
    }
}"#;
    let count = code.lines().count() as u32;
    let mut patch = format!("@@ -0,0 +1,{count} @@");
    for line in code.lines() {
        patch.push_str("\n+");
        patch.push_str(line);
    }
    (count, patch)
}

fn first_state() -> Value {
    let pulls = json!([
        ready_pull(),
        draft_pull(),
        conflicting_pull(),
        merged_pull(),
        closed_pull(),
    ]);
    json!({
        "me": "tester",
        "trouble": null,
        "page": null,
        "next": 1000,
        "repo": {
            "nameWithOwner": REPO,
            "viewerPermission": "ADMIN",
            "mergeCommitAllowed": true,
            "squashMergeAllowed": true,
            "rebaseMergeAllowed": true,
            "deleteBranchOnMerge": false,
            "defaultBranchRef": { "name": "main" },
        },
        "labels": [
            { "name": "feature", "color": "0e8a16" },
            { "name": "needs docs", "color": "fbca04" },
            { "name": "bug", "color": "d73a4a" },
            { "name": "area/ui", "color": "1d76db" },
        ],
        "people": ["tester", "maria", "sam", "lee"],
        "branches": {
            "main": sha(1),
            "export": sha(52),
            "dark-theme": sha(42),
            "sync": sha(32),
            "database": sha(12),
            "feature/tags": sha(77),
        },
        "pulls": pulls,
    })
}

/// #5: open, ready to merge, with a conversation.
fn ready_pull() -> Value {
    let mut pull = blank(5, "Export notes as PDF", "maria", "export");
    let (count, export) = export_patch();
    let main = "@@ -1,6 +1,9 @@\n mod notes;\n+mod export;\n \n fn main() {\n     let notes = notes::load();\n-    notes::print(&notes);\n+    if std::env::args().any(|arg| arg == \"--pdf\") {\n+        export::save(&notes, \"notes.pdf\");\n+    } else { notes::print(&notes); }\n }";
    let readme = "@@ -3,3 +3,5 @@\n A small notes app.\n \n+Run it with `--pdf` to save your notes as a PDF.\n+\n ## Notes";
    pull["files"] = json!([
        changed("src/export.rs", "added", count, 0, &export),
        changed("src/main.rs", "modified", 4, 1, main),
        changed("README.md", "modified", 2, 0, readme),
    ]);
    pull["body"] = json!(
        "## Export notes as PDF\n\nRun the app with `--pdf` to get a file you can print.\n\n\
         - one page after another\n- titles come first\n- no new dependencies\n\n\
         The format is explained in [the PDF reference](https://opensource.adobe.com/dc-acrobat-sdk-docs/pdfstandards/PDF32000_2008.pdf).\n\n\
         ```sh\ncargo run -- --pdf\n```\n"
    );
    pull["labels"] = json!(["feature", "needs docs"]);
    pull["commits"] = json!([
        commit_node(
            &sha(51),
            "Add the PDF writer",
            "maria",
            "2026-12-15T09:10:00Z"
        ),
        commit_node(
            &sha(52),
            "Call it with --pdf\n\nAnd say so in the README.",
            "maria",
            "2026-12-15T11:30:00Z"
        ),
    ]);
    pull["checks"] = json!([
        check_run("test", "SUCCESS", "All 24 tests passed"),
        check_run("lint", "SUCCESS", ""),
        {
            "__typename": "StatusContext",
            "context": "build/windows",
            "state": "SUCCESS",
            "description": "Build finished",
            "targetUrl": "https://example.com/build/5",
        },
    ]);
    let hunk = hunk_up_to(&export, 14, false).expect("line 14");
    let on_line = |id: &str, review: &str, who: &str, time: &str, body: &str| {
        json!({
            "id": id,
            "author": { "login": who },
            "createdAt": time,
            "body": body,
            "lastEditedAt": null,
            "state": "SUBMITTED",
            "pullRequestReview": { "id": review },
            "diffHunk": hunk,
        })
    };
    pull["threads"] = json!([{
        "id": "PRRT_1",
        "path": "src/export.rs",
        "line": 14,
        "diffSide": "RIGHT",
        "subjectType": "LINE",
        "isResolved": false,
        "isOutdated": false,
        "comments": [
            on_line(
                "PRRC_1",
                "PRR_1",
                "sam",
                "2026-12-16T10:00:00Z",
                "This panics when the folder can't be written. Could it return the error?"
            ),
            on_line(
                "PRRC_2",
                "PRR_2",
                "maria",
                "2026-12-16T11:00:00Z",
                "Good point, I will do that next."
            ),
        ],
    }]);
    pull["timeline"] = json!([
        {
            "__typename": "IssueComment",
            "id": "IC_1",
            "author": { "login": "tester" },
            "createdAt": "2026-12-15T12:00:00Z",
            "body": "I have been waiting for this. Thank you!",
            "lastEditedAt": null,
        },
        {
            "__typename": "PullRequestReview",
            "id": "PRR_1",
            "author": { "login": "sam" },
            "createdAt": "2026-12-16T10:00:00Z",
            "submittedAt": "2026-12-16T10:00:00Z",
            "state": "COMMENTED",
            "body": "Looks good, one thought.",
        },
        {
            "__typename": "PullRequestReview",
            "id": "PRR_2",
            "author": { "login": "maria" },
            "createdAt": "2026-12-16T11:00:00Z",
            "submittedAt": "2026-12-16T11:00:00Z",
            "state": "COMMENTED",
            "body": "",
        },
    ]);
    pull
}

fn check_run(name: &str, conclusion: &str, title: &str) -> Value {
    json!({
        "__typename": "CheckRun",
        "name": name,
        "status": "COMPLETED",
        "conclusion": conclusion,
        "title": title,
        "detailsUrl": format!("https://example.com/checks/{name}"),
        "checkSuite": { "workflowRun": { "workflow": { "name": "CI" } } },
    })
}

/// #4: a draft.
fn draft_pull() -> Value {
    let mut pull = blank(4, "Dark theme", "lee", "dark-theme");
    pull["isDraft"] = json!(true);
    pull["mergeStateStatus"] = json!("DRAFT");
    pull["body"] = json!("Not finished yet.");
    pull["commits"] = json!([commit_node(
        &sha(42),
        "Try darker colours",
        "lee",
        "2026-12-14T09:00:00Z"
    )]);
    pull["files"] = json!([changed(
        "src/theme.rs",
        "modified",
        1,
        1,
        "@@ -1 +1 @@\n-const BACKGROUND: u32 = 0xffffff;\n+const BACKGROUND: u32 = 0x1e1e1e;"
    )]);
    pull
}

/// #3: conflicts, and a check that failed.
fn conflicting_pull() -> Value {
    let mut pull = blank(3, "Sync notes between computers", "lee", "sync");
    pull["mergeable"] = json!("CONFLICTING");
    pull["mergeStateStatus"] = json!("DIRTY");
    pull["body"] = json!("Keeps the notes the same everywhere.");
    pull["labels"] = json!(["area/ui"]);
    pull["commits"] = json!([commit_node(
        &sha(32),
        "Sync the notes",
        "lee",
        "2026-12-13T09:00:00Z"
    )]);
    pull["checks"] = json!([check_run("test", "FAILURE", "2 tests failed")]);
    pull["files"] = json!([changed(
        "src/sync.rs",
        "added",
        1,
        0,
        "@@ -0,0 +1 @@\n+pub fn sync() {}"
    )]);
    pull
}

/// #2: merged, and its branch deleted.
fn merged_pull() -> Value {
    let mut pull = blank(2, "Search notes", "maria", "search");
    pull["state"] = json!("MERGED");
    pull["mergedBy"] = json!({ "login": "tester" });
    pull["mergeable"] = json!("UNKNOWN");
    pull["mergeStateStatus"] = json!("UNKNOWN");
    pull["reviewDecision"] = json!("APPROVED");
    pull["commits"] = json!([commit_node(
        &sha(22),
        "Find notes by a word",
        "maria",
        "2026-12-12T09:00:00Z"
    )]);
    pull["timeline"] = json!([{
        "__typename": "MergedEvent",
        "actor": { "login": "tester" },
        "createdAt": "2026-12-12T15:00:00Z",
        "mergeRefName": "main",
    }]);
    pull["files"] = json!([{
        "filename": "docs/icon.png",
        "status": "added",
        "additions": 0,
        "deletions": 0,
        "changes": 0,
        "sha": sha(3),
    }]);
    pull
}

/// #1: closed without merging.
fn closed_pull() -> Value {
    let mut pull = blank(1, "Use a database", "sam", "database");
    pull["state"] = json!("CLOSED");
    pull["mergeable"] = json!("UNKNOWN");
    pull["mergeStateStatus"] = json!("UNKNOWN");
    pull["commits"] = json!([commit_node(
        &sha(12),
        "Store notes in a database",
        "sam",
        "2026-12-11T09:00:00Z"
    )]);
    pull["timeline"] = json!([{
        "__typename": "ClosedEvent",
        "actor": { "login": "tester" },
        "createdAt": "2026-12-11T15:00:00Z",
    }]);
    pull["files"] = json!([{
        "filename": "src/store.rs",
        "previous_filename": "src/files.rs",
        "status": "renamed",
        "additions": 0,
        "deletions": 0,
        "changes": 0,
        "sha": sha(4),
    }]);
    pull
}
