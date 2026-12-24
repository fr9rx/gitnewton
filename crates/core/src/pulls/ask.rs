//! How `gh` is asked about pull requests, and how its answers are read.
//!
//! Lists and whole pull requests come from GraphQL, the changed files and most changes
//! from REST. Anything the user wrote goes to `gh` through stdin, never on its command line.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::{
    diff::{self, Line},
    gh::{Gh, MISSING},
    git::{Cancel, Error, Problem, Result},
};

use super::{
    Check, CheckState, Checks, Choices, Comment, CommentKind, Commit, Decision, Draft, Event, File,
    Filter, Home, Label, Merging, New, Page, Pull, Side, Spot, State, Summary, Thread, Verdict,
    Way,
};

/// How many pull requests are on one page of the list.
const PER_PAGE: u32 = 40;
/// GitHub lists no more changed files than this, 100 at a time.
const MOST_FILE_PAGES: u32 = 30;
/// Enough for 3000 labels, people or branches.
const MOST_NAME_PAGES: u32 = 30;
/// The id Git gives an empty file.
const EMPTY_FILE: &str = "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";

// ---- Reading JSON. A field that is missing or null gives nothing, not an error.

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn number(value: &Value) -> u32 {
    value
        .as_u64()
        .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX))
}

fn flag(value: &Value) -> bool {
    value.as_bool().unwrap_or(false)
}

fn items(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// The name of a user. GitHub shows a deleted one as `ghost`.
fn login(user: &Value) -> String {
    user["login"].as_str().unwrap_or("ghost").to_owned()
}

/// Makes a name safe to be a part of a REST path. Branch names keep their slashes.
fn encode(name: &str, keep_slashes: bool) -> String {
    let mut safe = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) || (byte == b'/' && keep_slashes)
        {
            safe.push(byte as char);
        } else {
            safe.push_str(&format!("%{byte:02X}"));
        }
    }
    safe
}

fn owner_and_name(repo: &str) -> (&str, &str) {
    repo.split_once('/').unwrap_or((repo, ""))
}

// ---- The repo.

pub fn home(gh: &Gh, cancel: &Cancel) -> Result<Home> {
    let fields = "nameWithOwner,viewerPermission,mergeCommitAllowed,squashMergeAllowed,\
                  rebaseMergeAllowed,deleteBranchOnMerge,defaultBranchRef";
    let printed = gh.run(&["repo", "view", "--json", fields], None, cancel)?;
    let repo: Value = serde_json::from_slice(&printed)
        .map_err(|error| Error::refused(format!("GitHub's answer could not be read: {error}")))?;
    let name = text(&repo["nameWithOwner"]);
    let (owner, short) = owner_and_name(&name);
    let more = gh.graphql(
        "query($owner:String!,$name:String!){viewer{login} \
         repository(owner:$owner,name:$name){autoMergeAllowed viewerDefaultMergeMethod}}",
        json!({ "owner": owner, "name": short }),
        cancel,
    )?;
    let allowed = [
        (Way::Merge, "mergeCommitAllowed"),
        (Way::Squash, "squashMergeAllowed"),
        (Way::Rebase, "rebaseMergeAllowed"),
    ];
    let mut ways: Vec<Way> = allowed
        .iter()
        .filter(|(_, field)| flag(&repo[*field]))
        .map(|(way, _)| *way)
        .collect();
    // The usual one first; the others stay in their order.
    let usual = way(&more["repository"]["viewerDefaultMergeMethod"]);
    ways.sort_by_key(|way| Some(*way) != usual);
    Ok(Home {
        me: login(&more["viewer"]),
        can_write: matches!(
            repo["viewerPermission"].as_str(),
            Some("WRITE" | "MAINTAIN" | "ADMIN")
        ),
        default_branch: text(&repo["defaultBranchRef"]["name"]),
        ways,
        deletes_merged: flag(&repo["deleteBranchOnMerge"]),
        auto_merge: flag(&more["repository"]["autoMergeAllowed"]),
        name,
    })
}

fn way(value: &Value) -> Option<Way> {
    match value.as_str()? {
        "MERGE" => Some(Way::Merge),
        "SQUASH" => Some(Way::Squash),
        "REBASE" => Some(Way::Rebase),
        _ => None,
    }
}

// ---- The list.

const SUMMARY: &str = "number title state isDraft author{login} createdAt updatedAt \
    headRefName baseRefName labels(first:30){nodes{name color}} totalCommentsCount \
    reviewDecision tip:commits(last:1){nodes{commit{statusCheckRollup{state}}}}";

fn search_words(repo: &str, filter: Filter, search: &str) -> String {
    let mut words = format!("repo:{repo} is:pr");
    words.push_str(match filter {
        Filter::Open => " is:open",
        Filter::Merged => " is:merged",
        Filter::Closed => " is:closed is:unmerged",
        Filter::All => "",
    });
    let mut sorted = false;
    // GitHub takes a second repo as "or", and numbers of another repo mean nothing here.
    let elsewhere = |word: &&str| {
        let word = word.trim_start_matches('-').to_lowercase();
        ["repo:", "org:", "user:"]
            .iter()
            .any(|term| word.starts_with(term))
    };
    for word in search.split_whitespace().filter(|word| !elsewhere(word)) {
        words.push(' ');
        sorted |= word.starts_with("sort:");
        // `author:me` is what one would type; GitHub wants `author:@me`.
        match word.strip_suffix(":me") {
            Some(term) => words.push_str(&format!("{term}:@me")),
            None => words.push_str(word),
        }
    }
    if !sorted {
        words.push_str(" sort:created-desc");
    }
    words
}

/// With no words to search for, the repo's own list is asked: the search index is some
/// seconds behind, so what was just merged or made would be shown wrongly.
pub fn list(
    gh: &Gh,
    home: &Home,
    filter: Filter,
    search: &str,
    after: Option<&str>,
    cancel: &Cancel,
) -> Result<Page> {
    if search.trim().is_empty() {
        return newest(gh, home, filter, after, cancel);
    }
    let query = format!(
        "query($q:String!,$after:String){{search(type:ISSUE,query:$q,first:{PER_PAGE},after:$after)\
         {{issueCount pageInfo{{hasNextPage endCursor}} nodes{{... on PullRequest{{{SUMMARY}}}}}}}}}"
    );
    let words = search_words(&home.name, filter, search);
    let data = gh.graphql(&query, json!({ "q": words, "after": after }), cancel)?;
    let found = &data["search"];
    Ok(page(found, &found["issueCount"]))
}

/// The list without a search, newest first.
fn newest(
    gh: &Gh,
    home: &Home,
    filter: Filter,
    after: Option<&str>,
    cancel: &Cancel,
) -> Result<Page> {
    let query = format!(
        "query($owner:String!,$name:String!,$states:[PullRequestState!],$after:String)\
         {{repository(owner:$owner,name:$name){{pullRequests(states:$states,first:{PER_PAGE},\
         after:$after,orderBy:{{field:CREATED_AT,direction:DESC}})\
         {{totalCount pageInfo{{hasNextPage endCursor}} nodes{{{SUMMARY}}}}}}}}}"
    );
    // GitHub's `CLOSED` is only what was closed without merging.
    let states = match filter {
        Filter::Open => json!(["OPEN"]),
        Filter::Merged => json!(["MERGED"]),
        Filter::Closed => json!(["CLOSED"]),
        Filter::All => Value::Null,
    };
    let (owner, name) = owner_and_name(&home.name);
    let variables = json!({ "owner": owner, "name": name, "states": states, "after": after });
    let data = gh.graphql(&query, variables, cancel)?;
    let found = &data["repository"]["pullRequests"];
    Ok(page(found, &found["totalCount"]))
}

fn page(connection: &Value, total: &Value) -> Page {
    Page {
        pulls: items(&connection["nodes"])
            .iter()
            .filter(|node| node["number"].is_u64())
            .map(summary)
            .collect(),
        next: next_page(connection),
        total: number(total),
    }
}

/// The cursor for the page after this one, if there is one.
fn next_page(connection: &Value) -> Option<String> {
    let info = &connection["pageInfo"];
    flag(&info["hasNextPage"]).then(|| text(&info["endCursor"]))
}

fn summary(node: &Value) -> Summary {
    let rollup = &node["tip"]["nodes"][0]["commit"]["statusCheckRollup"]["state"];
    Summary {
        number: node["number"].as_u64().unwrap_or_default(),
        title: text(&node["title"]),
        state: match node["state"].as_str() {
            Some("MERGED") => State::Merged,
            Some("CLOSED") => State::Closed,
            _ => State::Open,
        },
        draft: flag(&node["isDraft"]),
        author: login(&node["author"]),
        created: text(&node["createdAt"]),
        updated: text(&node["updatedAt"]),
        head: text(&node["headRefName"]),
        base: text(&node["baseRefName"]),
        labels: items(&node["labels"]["nodes"]).iter().map(label).collect(),
        comments: number(&node["totalCommentsCount"]),
        checks: match rollup.as_str() {
            Some("SUCCESS") => Checks::Passed,
            Some("FAILURE" | "ERROR") => Checks::Failed,
            Some("PENDING" | "EXPECTED") => Checks::Running,
            _ => Checks::None,
        },
        decision: match node["reviewDecision"].as_str() {
            Some("APPROVED") => Decision::Approved,
            Some("CHANGES_REQUESTED") => Decision::ChangesWanted,
            Some("REVIEW_REQUIRED") => Decision::Needed,
            _ => Decision::None,
        },
    }
}

fn label(node: &Value) -> Label {
    Label {
        name: text(&node["name"]),
        color: node["color"]
            .as_str()
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .unwrap_or(0x88_88_88),
    }
}

// ---- One pull request. Each long list is asked for with the rest at first, and its
// further pages on their own, so the same text of each serves both.

const DETAILS: &str = "id url body headRefOid headRepository{nameWithOwner} headRef{id} \
    additions deletions changedFiles mergeable mergeStateStatus autoMergeRequest{mergeMethod} \
    mergedBy{login} viewerCanUpdate assignees(first:100){nodes{login}} \
    reviewRequests(first:100){nodes{requestedReviewer{... on User{login} ... on Bot{login} \
    ... on Mannequin{login} ... on Team{combinedSlug}}}}";

const COMMENT: &str = "id author{login} createdAt body lastEditedAt viewerCanUpdate \
    viewerCanDelete";

const TIMELINE: &str = "timelineItems(first:100,after:$after,itemTypes:[ISSUE_COMMENT,\
    PULL_REQUEST_REVIEW,HEAD_REF_FORCE_PUSHED_EVENT,CLOSED_EVENT,REOPENED_EVENT,MERGED_EVENT,\
    RENAMED_TITLE_EVENT,LABELED_EVENT,UNLABELED_EVENT,ASSIGNED_EVENT,UNASSIGNED_EVENT,\
    REVIEW_REQUESTED_EVENT,REVIEW_REQUEST_REMOVED_EVENT,READY_FOR_REVIEW_EVENT,\
    CONVERT_TO_DRAFT_EVENT,BASE_REF_CHANGED_EVENT,HEAD_REF_DELETED_EVENT,\
    CROSS_REFERENCED_EVENT]){pageInfo{hasNextPage endCursor} nodes{__typename \
    ... on IssueComment{@comment} \
    ... on PullRequestReview{id author{login} createdAt submittedAt state body} \
    ... on HeadRefForcePushedEvent{actor{login} createdAt beforeCommit{abbreviatedOid} \
    afterCommit{abbreviatedOid}} \
    ... on ClosedEvent{actor{login} createdAt} \
    ... on ReopenedEvent{actor{login} createdAt} \
    ... on MergedEvent{actor{login} createdAt mergeRefName} \
    ... on RenamedTitleEvent{actor{login} createdAt previousTitle currentTitle} \
    ... on LabeledEvent{actor{login} createdAt label{name}} \
    ... on UnlabeledEvent{actor{login} createdAt label{name}} \
    ... on AssignedEvent{actor{login} createdAt assignee{... on User{login} ... on Bot{login} \
    ... on Mannequin{login} ... on Organization{login}}} \
    ... on UnassignedEvent{actor{login} createdAt assignee{... on User{login} ... on Bot{login} \
    ... on Mannequin{login} ... on Organization{login}}} \
    ... on ReviewRequestedEvent{actor{login} createdAt requestedReviewer{... on User{login} \
    ... on Bot{login} ... on Mannequin{login} ... on Team{combinedSlug}}} \
    ... on ReviewRequestRemovedEvent{actor{login} createdAt requestedReviewer{... on User{login} \
    ... on Bot{login} ... on Mannequin{login} ... on Team{combinedSlug}}} \
    ... on ReadyForReviewEvent{actor{login} createdAt} \
    ... on ConvertToDraftEvent{actor{login} createdAt} \
    ... on BaseRefChangedEvent{actor{login} createdAt previousRefName currentRefName} \
    ... on HeadRefDeletedEvent{actor{login} createdAt headRefName} \
    ... on CrossReferencedEvent{actor{login} createdAt source{... on Issue{number title \
    repository{nameWithOwner}} ... on PullRequest{number title repository{nameWithOwner}}}}}}";

const THREADS: &str = "reviewThreads(first:100,after:$after){pageInfo{hasNextPage endCursor} \
    nodes{id path line diffSide subjectType isResolved isOutdated viewerCanResolve \
    viewerCanUnresolve viewerCanReply comments(first:50){pageInfo{hasNextPage endCursor} \
    nodes{@comment state diffHunk pullRequestReview{id}}}}}";

const COMMITS: &str = "commits(first:100,after:$after){pageInfo{hasNextPage endCursor} \
    nodes{commit{oid message committedDate author{name user{login}}}}}";

const CHECKS: &str = "tip:commits(last:1){nodes{commit{statusCheckRollup{state \
    contexts(first:100,after:$after){pageInfo{hasNextPage endCursor} nodes{__typename \
    ... on CheckRun{name status conclusion title detailsUrl \
    checkSuite{workflowRun{workflow{name}}}} \
    ... on StatusContext{context state description targetUrl}}}}}}}";

/// Puts the fields of a comment, which two lists share, into a query.
fn filled(query: &str) -> String {
    query.replace("@comment", COMMENT)
}

fn pull_query(fields: &str) -> String {
    filled(&format!(
        "query($owner:String!,$name:String!,$number:Int!,$after:String)\
         {{repository(owner:$owner,name:$name){{pullRequest(number:$number){{{fields}}}}}}}"
    ))
}

/// Where the list that `fields` asks for is inside a pull request.
fn connection<'a>(pull: &'a Value, fields: &str) -> &'a Value {
    match fields {
        TIMELINE => &pull["timelineItems"],
        THREADS => &pull["reviewThreads"],
        COMMITS => &pull["commits"],
        _ => &pull["tip"]["nodes"][0]["commit"]["statusCheckRollup"]["contexts"],
    }
}

/// All of one list of a pull request: the first page came with it, the others are fetched.
fn whole(
    gh: &Gh,
    variables: &Value,
    first: &Value,
    fields: &str,
    missing: &mut String,
    cancel: &Cancel,
) -> Result<Vec<Value>> {
    let page = connection(first, fields);
    let mut nodes = items(&page["nodes"]).to_vec();
    let mut next = next_page(page);
    while let Some(after) = next {
        let mut variables = variables.clone();
        variables["after"] = json!(after);
        let data = gh.graphql(&pull_query(fields), variables, cancel)?;
        if let Some(why) = data[MISSING].as_str() {
            *missing = why.to_owned();
        }
        let page = connection(&data["repository"]["pullRequest"], fields);
        nodes.extend_from_slice(items(&page["nodes"]));
        next = next_page(page);
    }
    Ok(nodes)
}

pub fn pull(gh: &Gh, home: &Home, number: u64, cancel: &Cancel) -> Result<Pull> {
    let (owner, name) = owner_and_name(&home.name);
    let variables = json!({ "owner": owner, "name": name, "number": number, "after": null });
    // `tip` is in the summary and in the checks; GraphQL joins the two.
    let fields = format!("{SUMMARY} {DETAILS} {TIMELINE} {THREADS} all:{COMMITS} {CHECKS}");
    let mut data = gh.graphql(&pull_query(&fields), variables.clone(), cancel)?;
    let mut node = data["repository"]["pullRequest"].take();
    if node.is_null() {
        return Err(Error {
            problem: Problem::Failed,
            message: format!("There is no pull request #{number} in {}", home.name),
        });
    }
    node["commits"] = node["all"].take();

    let mut missing = text(&data[MISSING]);
    let mut all = |fields| whole(gh, &variables, &node, fields, &mut missing, cancel);
    let mut threads = Vec::new();
    for found in all(THREADS)? {
        threads.extend(thread(gh, &found, cancel)?);
    }
    let events = all(TIMELINE)?
        .iter()
        .filter_map(|item| event(item, &threads))
        .collect();
    let commits = all(COMMITS)?
        .iter()
        .map(|item| commit(&item["commit"]))
        .collect();
    let checks = all(CHECKS)?.iter().map(check).collect();

    let summary = summary(&node);
    Ok(Pull {
        id: text(&node["id"]),
        url: text(&node["url"]),
        body: text(&node["body"]),
        head_commit: text(&node["headRefOid"]),
        head_repo: text(&node["headRepository"]["nameWithOwner"]),
        head_exists: !node["headRef"].is_null(),
        added: self::number(&node["additions"]),
        removed: self::number(&node["deletions"]),
        changed_files: self::number(&node["changedFiles"]),
        merging: merging(&node, summary.draft),
        auto_merge: way(&node["autoMergeRequest"]["mergeMethod"]),
        merged_by: match &node["mergedBy"] {
            Value::Null => String::new(),
            user => login(user),
        },
        can_edit: flag(&node["viewerCanUpdate"]),
        assignees: items(&node["assignees"]["nodes"])
            .iter()
            .map(login)
            .collect(),
        asked: items(&node["reviewRequests"]["nodes"])
            .iter()
            .filter_map(|request| reviewer(&request["requestedReviewer"]))
            .collect(),
        events,
        threads,
        commits,
        checks,
        missing,
        summary,
    })
}

/// A person by name, or a team as `owner/team`.
fn reviewer(value: &Value) -> Option<String> {
    value["combinedSlug"]
        .as_str()
        .or_else(|| value["login"].as_str())
        .map(str::to_owned)
}

fn merging(node: &Value, draft: bool) -> Merging {
    let state = node["mergeStateStatus"].as_str().unwrap_or_default();
    if node["mergeable"] == "CONFLICTING" || state == "DIRTY" {
        return Merging::Conflicts;
    }
    if draft {
        return Merging::Draft;
    }
    match state {
        "CLEAN" | "HAS_HOOKS" => Merging::Ready,
        "UNSTABLE" => Merging::ReadyChecksFail,
        "BEHIND" => Merging::Behind,
        "BLOCKED" => Merging::Blocked,
        "DRAFT" => Merging::Draft,
        _ => Merging::Unknown,
    }
}

fn comment_of(node: &Value, kind: CommentKind) -> Comment {
    Comment {
        id: text(&node["id"]),
        kind,
        author: login(&node["author"]),
        time: text(&node["createdAt"]),
        body: text(&node["body"]),
        edited: !node["lastEditedAt"].is_null(),
        can_edit: flag(&node["viewerCanUpdate"]),
        can_delete: flag(&node["viewerCanDelete"]),
    }
}

/// None when all of it still waits to be sent with a review.
fn thread(gh: &Gh, node: &Value, cancel: &Cancel) -> Result<Option<Thread>> {
    let id = text(&node["id"]);
    let mut comments = items(&node["comments"]["nodes"]).to_vec();
    let mut next = next_page(&node["comments"]);
    while let Some(after) = next {
        let query = filled(
            "query($id:ID!,$after:String){node(id:$id){... on PullRequestReviewThread\
             {comments(first:100,after:$after){pageInfo{hasNextPage endCursor} \
             nodes{@comment state diffHunk pullRequestReview{id}}}}}}",
        );
        let data = gh.graphql(&query, json!({ "id": id, "after": after }), cancel)?;
        let page = &data["node"]["comments"];
        comments.extend_from_slice(items(&page["nodes"]));
        next = next_page(page);
    }
    comments.retain(|comment| comment["state"] != "PENDING");
    let Some(first) = comments.first() else {
        return Ok(None);
    };
    let path = text(&node["path"]);
    let resolved = flag(&node["isResolved"]);
    let outdated = flag(&node["isOutdated"]);
    let spot = node["line"]
        .as_u64()
        .filter(|_| !outdated && node["subjectType"] != "FILE")
        .map(|line| Spot {
            path: path.clone(),
            side: if node["diffSide"] == "LEFT" {
                Side::Old
            } else {
                Side::New
            },
            line: u32::try_from(line).unwrap_or(0),
        });
    let mut lines = diff::parse(first["diffHunk"].as_str().unwrap_or_default().as_bytes());
    lines.drain(..lines.len().saturating_sub(4));
    Ok(Some(Thread {
        review: text(&first["pullRequestReview"]["id"]),
        spot,
        resolved,
        outdated,
        can_resolve: flag(
            &node[if resolved {
                "viewerCanUnresolve"
            } else {
                "viewerCanResolve"
            }],
        ),
        can_reply: flag(&node["viewerCanReply"]),
        lines,
        comments: comments
            .iter()
            .map(|comment| comment_of(comment, CommentKind::Review))
            .collect(),
        id,
        path,
    }))
}

/// None for what is not shown: a review that waits to be sent, and the empty one GitHub
/// makes around an answer in a thread.
fn event(node: &Value, threads: &[Thread]) -> Option<Event> {
    let kind = node["__typename"].as_str()?;
    if kind == "IssueComment" {
        return Some(Event::Comment(comment_of(node, CommentKind::Plain)));
    }
    if kind == "PullRequestReview" {
        return review_event(node, threads);
    }
    // Nobody is named for a team the user can't see.
    let reviewer = || reviewer(&node["requestedReviewer"]).unwrap_or_else(|| "a team".into());
    let what = match kind {
        "ClosedEvent" => "closed this".into(),
        "ReopenedEvent" => "reopened this".into(),
        "MergedEvent" => format!("merged this into {}", text(&node["mergeRefName"])),
        "HeadRefForcePushedEvent" => format!(
            "force-pushed the branch from {} to {}",
            text(&node["beforeCommit"]["abbreviatedOid"]),
            text(&node["afterCommit"]["abbreviatedOid"])
        ),
        "RenamedTitleEvent" => format!(
            "renamed this from \"{}\" to \"{}\"",
            text(&node["previousTitle"]),
            text(&node["currentTitle"])
        ),
        "LabeledEvent" => format!("added the label {}", text(&node["label"]["name"])),
        "UnlabeledEvent" => format!("removed the label {}", text(&node["label"]["name"])),
        "AssignedEvent" => format!("assigned {}", login(&node["assignee"])),
        "UnassignedEvent" => format!("unassigned {}", login(&node["assignee"])),
        "ReviewRequestedEvent" => format!("asked {} for a review", reviewer()),
        "ReviewRequestRemovedEvent" => {
            format!("no longer asks {} for a review", reviewer())
        }
        "ReadyForReviewEvent" => "marked this as ready for review".into(),
        "ConvertToDraftEvent" => "turned this into a draft".into(),
        "BaseRefChangedEvent" => format!(
            "changed the base branch from {} to {}",
            text(&node["previousRefName"]),
            text(&node["currentRefName"])
        ),
        "HeadRefDeletedEvent" => format!("deleted the branch {}", text(&node["headRefName"])),
        "CrossReferencedEvent" => mention(&node["source"])?,
        _ => return None,
    };
    Some(Event::Other {
        author: login(&node["actor"]),
        time: text(&node["createdAt"]),
        what,
    })
}

fn mention(source: &Value) -> Option<String> {
    let number = source["number"].as_u64()?;
    Some(format!(
        "mentioned this in {}#{number}: {}",
        text(&source["repository"]["nameWithOwner"]),
        text(&source["title"])
    ))
}

fn review_event(node: &Value, threads: &[Thread]) -> Option<Event> {
    let id = text(&node["id"]);
    let body = text(&node["body"]);
    let verdict = match node["state"].as_str() {
        Some("APPROVED") => Verdict::Approve,
        Some("CHANGES_REQUESTED") => Verdict::ChangesWanted,
        Some("DISMISSED") => Verdict::Dismissed,
        Some("COMMENTED") => Verdict::Comment,
        _ => return None,
    };
    if verdict == Verdict::Comment
        && body.trim().is_empty()
        && !threads.iter().any(|thread| thread.review == id)
    {
        return None;
    }
    let time = node["submittedAt"]
        .as_str()
        .or_else(|| node["createdAt"].as_str());
    Some(Event::Review {
        id,
        author: login(&node["author"]),
        time: time.unwrap_or_default().to_owned(),
        verdict,
        body,
    })
}

fn commit(node: &Value) -> Commit {
    let author = &node["author"];
    Commit {
        id: text(&node["oid"]),
        message: text(&node["message"]),
        author: author["user"]["login"]
            .as_str()
            .or_else(|| author["name"].as_str())
            .unwrap_or("ghost")
            .to_owned(),
        time: text(&node["committedDate"]),
    }
}

/// A check run of GitHub Actions and the like, or the older kind of commit status.
fn check(node: &Value) -> Check {
    if node["__typename"] == "StatusContext" {
        return Check {
            name: text(&node["context"]),
            state: match node["state"].as_str() {
                Some("SUCCESS") => CheckState::Passed,
                Some("FAILURE" | "ERROR") => CheckState::Failed,
                _ => CheckState::Running,
            },
            about: text(&node["description"]),
            url: text(&node["targetUrl"]),
        };
    }
    let name = text(&node["name"]);
    let workflow = node["checkSuite"]["workflowRun"]["workflow"]["name"].as_str();
    Check {
        name: match workflow {
            Some(workflow) => format!("{workflow} / {name}"),
            None => name,
        },
        state: match node["conclusion"].as_str() {
            _ if node["status"] != "COMPLETED" => CheckState::Running,
            Some("SUCCESS") => CheckState::Passed,
            Some("SKIPPED" | "NEUTRAL" | "CANCELLED" | "STALE") => CheckState::Skipped,
            _ => CheckState::Failed,
        },
        about: text(&node["title"]),
        url: text(&node["detailsUrl"]),
    }
}

// ---- Changed files.

pub fn files(gh: &Gh, home: &Home, number: u64, cancel: &Cancel) -> Result<(String, Vec<File>)> {
    let path = format!("repos/{}/pulls/{number}/files", home.name);
    let found = paged(gh, &path, MOST_FILE_PAGES, cancel, |reply| items(reply))?;
    // Each file's address ends with the commit it was read from.
    let mut commits = found.iter().map(|file| {
        let address = file["contents_url"].as_str().unwrap_or_default();
        address
            .rsplit_once("?ref=")
            .map_or("", |(_, commit)| commit)
    });
    let commit = commits.next().unwrap_or_default().to_owned();
    if commits.any(|other| other != commit) {
        return Err(Error::refused(
            "Somebody pushed while the files were being read. Try again.",
        ));
    }
    Ok((commit, found.iter().map(file).collect()))
}

pub fn commit_files(gh: &Gh, home: &Home, commit: &str, cancel: &Cancel) -> Result<Vec<File>> {
    let path = format!("repos/{}/commits/{}", home.name, encode(commit, false));
    paged(gh, &path, MOST_FILE_PAGES, cancel, |reply| {
        items(&reply["files"])
    })
    .map(|found| found.iter().map(file).collect())
}

/// Asks for one page of 100 after another until one is not full.
fn paged(
    gh: &Gh,
    path: &str,
    most_pages: u32,
    cancel: &Cancel,
    part: impl Fn(&Value) -> &[Value],
) -> Result<Vec<Value>> {
    let mut all = Vec::new();
    for page in 1..=most_pages {
        let path = format!("{path}?per_page=100&page={page}");
        let reply = gh.rest("GET", &path, None, cancel)?;
        let found = part(&reply);
        all.extend_from_slice(found);
        if found.len() < 100 {
            break;
        }
    }
    Ok(all)
}

fn file(node: &Value) -> File {
    let added = number(&node["additions"]);
    let removed = number(&node["deletions"]);
    let lines = match node["patch"].as_str() {
        Some(patch) if !patch.is_empty() => diff::parse(patch.as_bytes()),
        _ => Vec::new(),
    };
    File {
        path: text(&node["filename"]),
        old_path: node["previous_filename"].as_str().map(str::to_owned),
        added,
        removed,
        lines: if lines.is_empty() {
            vec![Line::note(why_no_lines(node, added + removed))]
        } else {
            lines
        },
    }
}

fn why_no_lines(node: &Value, changed: u32) -> &'static str {
    let status = node["status"].as_str().unwrap_or_default();
    if changed > 0 {
        "This file's changes are too large to show"
    } else if status == "renamed" || status == "copied" {
        "Only renamed: its text did not change"
    } else if node["sha"] == EMPTY_FILE {
        "This file is empty"
    } else if status == "changed" || status == "unchanged" {
        "Its text did not change"
    } else {
        "This is not a text file, so there are no lines to show"
    }
}

// ---- What there is to pick from.

pub fn choices(gh: &Gh, home: &Home, cancel: &Cancel) -> Result<Choices> {
    let labels = format!("repos/{}/labels", home.name);
    let people = format!("repos/{}/assignees", home.name);
    Ok(Choices {
        labels: paged(gh, &labels, MOST_NAME_PAGES, cancel, |reply| items(reply))?
            .iter()
            .map(label)
            .collect(),
        people: paged(gh, &people, MOST_NAME_PAGES, cancel, |reply| items(reply))?
            .iter()
            .map(login)
            .collect(),
    })
}

pub fn branches(gh: &Gh, home: &Home, cancel: &Cancel) -> Result<Vec<String>> {
    let path = format!("repos/{}/branches", home.name);
    let found = paged(gh, &path, MOST_NAME_PAGES, cancel, |reply| items(reply))?;
    Ok(found.iter().map(|branch| text(&branch["name"])).collect())
}

// ---- Changes.

/// One REST request that changes something.
fn send(gh: &Gh, method: &str, path: &str, body: Option<Value>) -> Result<Value> {
    gh.rest(method, path, body.as_ref(), &Cancel::default())
}

/// One GraphQL mutation that takes an input object.
fn mutate(gh: &Gh, name: &str, input: Value) -> Result<()> {
    let mut kind = name.to_owned();
    kind[..1].make_ascii_uppercase();
    let query =
        format!("mutation($input:{kind}Input!){{{name}(input:$input){{clientMutationId}}}}");
    gh.graphql(&query, json!({ "input": input }), &Cancel::default())?;
    Ok(())
}

pub fn create(gh: &Gh, home: &Home, new: &New) -> Result<u64> {
    let body = json!({
        "base": new.base,
        "head": new.head,
        "title": new.title,
        "body": new.body,
        "draft": new.draft,
    });
    let made = send(
        gh,
        "POST",
        &format!("repos/{}/pulls", home.name),
        Some(body),
    )?;
    made["number"].as_u64().ok_or_else(|| Error {
        problem: Problem::Failed,
        message: "GitHub did not say which number the new pull request has".into(),
    })
}

pub fn comment(gh: &Gh, home: &Home, number: u64, body: &str) -> Result<()> {
    let path = format!("repos/{}/issues/{number}/comments", home.name);
    send(gh, "POST", &path, Some(json!({ "body": body })))?;
    Ok(())
}

/// Whether two texts are the same but for the line ends, which the website writes its own way.
fn same(one: &str, other: &str) -> bool {
    one.replace("\r\n", "\n").trim() == other.replace("\r\n", "\n").trim()
}

fn changed_meanwhile() -> Error {
    Error::refused(
        "Somebody changed this on GitHub since you opened it, so nothing was saved. Copy your text, cancel, and edit the new version.",
    )
}

pub fn edit_comment(gh: &Gh, comment: &Comment, body: &str) -> Result<()> {
    let query = "query($id:ID!){node(id:$id){... on IssueComment{body} \
                 ... on PullRequestReviewComment{body}}}";
    let now = gh.graphql(query, json!({ "id": comment.id }), &Cancel::default())?;
    if !same(&text(&now["node"]["body"]), &comment.body) {
        return Err(changed_meanwhile());
    }
    match comment.kind {
        CommentKind::Plain => mutate(
            gh,
            "updateIssueComment",
            json!({ "id": comment.id, "body": body }),
        ),
        CommentKind::Review => mutate(
            gh,
            "updatePullRequestReviewComment",
            json!({ "pullRequestReviewCommentId": comment.id, "body": body }),
        ),
    }
}

pub fn delete_comment(gh: &Gh, comment: &Comment) -> Result<()> {
    let name = match comment.kind {
        CommentKind::Plain => "deleteIssueComment",
        CommentKind::Review => "deletePullRequestReviewComment",
    };
    mutate(gh, name, json!({ "id": comment.id }))
}

fn draft_json(draft: &Draft) -> Value {
    json!({
        "path": draft.spot.path,
        "line": draft.spot.line,
        "side": match draft.spot.side {
            Side::Old => "LEFT",
            Side::New => "RIGHT",
        },
        "body": draft.body,
    })
}

pub fn comment_line(gh: &Gh, home: &Home, pull: &Pull, draft: &Draft) -> Result<()> {
    let mut body = draft_json(draft);
    body["commit_id"] = json!(pull.head_commit);
    let path = format!("repos/{}/pulls/{}/comments", home.name, pull.summary.number);
    send(gh, "POST", &path, Some(body))?;
    Ok(())
}

pub fn reply(gh: &Gh, thread: &str, body: &str) -> Result<bool> {
    let query = "mutation($input:AddPullRequestReviewThreadReplyInput!)\
                 {addPullRequestReviewThreadReply(input:$input){comment{state}}}";
    let input = json!({ "pullRequestReviewThreadId": thread, "body": body });
    let sent = gh.graphql(query, json!({ "input": input }), &Cancel::default())?;
    let state = &sent["addPullRequestReviewThreadReply"]["comment"]["state"];
    Ok(state != "PENDING")
}

pub fn resolve(gh: &Gh, thread: &str, resolved: bool) -> Result<()> {
    let name = if resolved {
        "resolveReviewThread"
    } else {
        "unresolveReviewThread"
    };
    mutate(gh, name, json!({ "threadId": thread }))
}

pub fn review(
    gh: &Gh,
    home: &Home,
    number: u64,
    commit: &str,
    verdict: Verdict,
    body: &str,
    drafts: &[Draft],
) -> Result<()> {
    let event = match verdict {
        Verdict::Comment => "COMMENT",
        Verdict::Approve => "APPROVE",
        Verdict::ChangesWanted => "REQUEST_CHANGES",
        Verdict::Dismissed => return Err(Error::refused("A review can't be sent as dismissed")),
    };
    let review = json!({
        "commit_id": commit,
        "event": event,
        "body": body,
        "comments": drafts.iter().map(draft_json).collect::<Vec<_>>(),
    });
    let path = format!("repos/{}/pulls/{number}/reviews", home.name);
    send(gh, "POST", &path, Some(review))?;
    Ok(())
}

fn way_name(way: Way) -> &'static str {
    match way {
        Way::Merge => "MERGE",
        Way::Squash => "SQUASH",
        Way::Rebase => "REBASE",
    }
}

pub fn merge(gh: &Gh, home: &Home, pull: &Pull, way: Way, title: &str, body: &str) -> Result<()> {
    let mut merge = json!({
        "sha": pull.head_commit,
        "merge_method": way_name(way).to_ascii_lowercase(),
    });
    if way != Way::Rebase {
        if !title.is_empty() {
            merge["commit_title"] = json!(title);
        }
        merge["commit_message"] = json!(body);
    }
    let path = format!("repos/{}/pulls/{}/merge", home.name, pull.summary.number);
    send(gh, "PUT", &path, Some(merge))?;
    Ok(())
}

pub fn merge_later(gh: &Gh, pull: &Pull, way: Way, title: &str, body: &str) -> Result<()> {
    let mut input = json!({
        "pullRequestId": pull.id,
        "mergeMethod": way_name(way),
        "expectedHeadOid": pull.head_commit,
    });
    if way != Way::Rebase {
        if !title.is_empty() {
            input["commitHeadline"] = json!(title);
        }
        input["commitBody"] = json!(body);
    }
    mutate(gh, "enablePullRequestAutoMerge", input)
}

pub fn stop_merge_later(gh: &Gh, pull: &Pull) -> Result<()> {
    mutate(
        gh,
        "disablePullRequestAutoMerge",
        json!({ "pullRequestId": pull.id }),
    )
}

pub fn delete_head(gh: &Gh, pull: &Pull) -> Result<()> {
    let repo = &pull.head_repo;
    let branch = &pull.summary.head;
    if repo.is_empty() || branch.is_empty() {
        return Err(Error::refused(
            "The repo of this branch is gone, so there is nothing to delete",
        ));
    }
    let cancel = Cancel::default();
    let about = gh.rest("GET", &format!("repos/{repo}"), None, &cancel)?;
    if about["default_branch"].as_str() == Some(branch) {
        return Err(Error::refused(format!(
            "{branch} is the default branch of {repo}, so it is not deleted"
        )));
    }
    let name = encode(branch, true);
    let found = gh.rest(
        "GET",
        &format!("repos/{repo}/git/ref/heads/{name}"),
        None,
        &cancel,
    )?;
    if found["object"]["sha"].as_str() != Some(&pull.head_commit) {
        return Err(Error::refused(format!(
            "{branch} has changed on GitHub since you looked, so it was not deleted"
        )));
    }
    // GitHub would close every pull request that goes into it.
    let into = format!(
        "repos/{repo}/pulls?state=open&per_page=100&base={}",
        encode(branch, false)
    );
    let into = gh.rest("GET", &into, None, &cancel)?;
    let into: Vec<String> = items(&into)
        .iter()
        .map(|pull| format!("#{}", pull["number"]))
        .collect();
    if !into.is_empty() {
        return Err(Error::refused(format!(
            "{branch} was not deleted, because {} would be closed by that. Change what they go into first.",
            into.join(", ")
        )));
    }
    send(
        gh,
        "DELETE",
        &format!("repos/{repo}/git/refs/heads/{name}"),
        None,
    )?;
    Ok(())
}

pub fn update_head(gh: &Gh, home: &Home, pull: &Pull) -> Result<()> {
    let path = format!(
        "repos/{}/pulls/{}/update-branch",
        home.name, pull.summary.number
    );
    let body = json!({ "expected_head_sha": pull.head_commit });
    send(gh, "PUT", &path, Some(body))?;
    Ok(())
}

/// Changes fields of the pull request itself.
fn patch(gh: &Gh, home: &Home, number: u64, fields: Value) -> Result<()> {
    let path = format!("repos/{}/pulls/{number}", home.name);
    send(gh, "PATCH", &path, Some(fields))?;
    Ok(())
}

pub fn set_open(gh: &Gh, home: &Home, number: u64, open: bool) -> Result<()> {
    let state = if open { "open" } else { "closed" };
    patch(gh, home, number, json!({ "state": state }))
}

pub fn set_draft(gh: &Gh, pull: &Pull, draft: bool) -> Result<()> {
    let name = if draft {
        "convertPullRequestToDraft"
    } else {
        "markPullRequestReadyForReview"
    };
    mutate(gh, name, json!({ "pullRequestId": pull.id }))
}

pub fn edit(gh: &Gh, home: &Home, number: u64, was: [&str; 2], new: [&str; 2]) -> Result<()> {
    let path = format!("repos/{}/pulls/{number}", home.name);
    let now = gh.rest("GET", &path, None, &Cancel::default())?;
    let mut fields = json!({});
    for (index, name) in ["title", "body"].into_iter().enumerate() {
        // Only what the user changed is sent, so nobody else's change is undone.
        if same(was[index], new[index]) {
            continue;
        }
        if !same(&text(&now[name]), was[index]) {
            return Err(changed_meanwhile());
        }
        fields[name] = json!(new[index]);
    }
    if fields.as_object().is_some_and(|fields| fields.is_empty()) {
        return Ok(());
    }
    patch(gh, home, number, fields)
}

pub fn set_base(gh: &Gh, home: &Home, number: u64, base: &str) -> Result<()> {
    patch(gh, home, number, json!({ "base": base }))
}

pub fn set_label(gh: &Gh, home: &Home, number: u64, label: &str, on: bool) -> Result<()> {
    let path = format!("repos/{}/issues/{number}/labels", home.name);
    if on {
        send(gh, "POST", &path, Some(json!({ "labels": [label] })))?;
    } else {
        let path = format!("{path}/{}", encode(label, false));
        send(gh, "DELETE", &path, None)?;
    }
    Ok(())
}

pub fn set_assignee(gh: &Gh, home: &Home, number: u64, who: &str, on: bool) -> Result<()> {
    let path = format!("repos/{}/issues/{number}/assignees", home.name);
    let method = if on { "POST" } else { "DELETE" };
    send(gh, method, &path, Some(json!({ "assignees": [who] })))?;
    Ok(())
}

pub fn set_asked(gh: &Gh, home: &Home, number: u64, who: &str, on: bool) -> Result<()> {
    let path = format!("repos/{}/pulls/{number}/requested_reviewers", home.name);
    let method = if on { "POST" } else { "DELETE" };
    let body = match who.split_once('/') {
        Some((_, team)) => json!({ "team_reviewers": [team] }),
        None => json!({ "reviewers": [who] }),
    };
    send(gh, method, &path, Some(body))?;
    Ok(())
}

// ---- Times.

pub fn ago(time: &str) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64);
    ago_from(time, now)
}

/// `ago` as seen at `now`, in seconds since 1970. What can't be read is returned as it is.
fn ago_from(time: &str, now: i64) -> String {
    let Some((then, date)) = read_time(time) else {
        return time.to_owned();
    };
    let count = |n: i64, unit: &str| {
        let more = if n == 1 { "" } else { "s" };
        format!("{n} {unit}{more} ago")
    };
    // A clock that is a little behind GitHub's must not give times in the future.
    match now - then {
        ..60 => "just now".into(),
        seconds @ 60..3600 => count(seconds / 60, "minute"),
        seconds @ 3600..86_400 => count(seconds / 3600, "hour"),
        86_400..172_800 => "yesterday".into(),
        seconds @ 172_800..2_592_000 => count(seconds / 86_400, "day"),
        _ => date,
    }
}

/// Reads `2026-12-24T10:00:00Z`, or with `+02:00` for the `Z`. Returns the seconds since
/// 1970 and the date in words.
fn read_time(time: &str) -> Option<(i64, String)> {
    let part = |from: usize, to: usize| time.get(from..to)?.parse::<i64>().ok();
    let (year, month, day) = (part(0, 4)?, part(5, 7)?, part(8, 10)?);
    let (hour, minute, second) = (part(11, 13)?, part(14, 16)?, part(17, 19)?);
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let name = MONTHS.get(usize::try_from(month - 1).ok()?)?;
    // Fractions of a second may come before the zone.
    let zone = time
        .get(19..)?
        .trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let offset = match zone.get(..1) {
        Some(sign @ ("+" | "-")) => {
            let hours: i64 = zone.get(1..3)?.parse().ok()?;
            let minutes: i64 = zone.get(4..6)?.parse().ok()?;
            let seconds = hours * 3600 + minutes * 60;
            if sign == "+" { seconds } else { -seconds }
        }
        _ => 0,
    };
    let seconds = days_since_1970(year, month, day) * 86_400 + hour * 3600 + minute * 60 + second;
    Some((seconds - offset, format!("{day} {name} {year}")))
}

/// Howard Hinnant's `days_from_civil`: the year is counted from March, so that the day a
/// leap year adds is its last.
fn days_since_1970(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_said_in_words() {
        let (now, _) = read_time("2026-12-24T12:00:00Z").unwrap();
        let said = |time| ago_from(time, now);
        assert_eq!(said("2026-12-24T11:59:30Z"), "just now");
        assert_eq!(said("2026-12-24T12:05:00Z"), "just now");
        assert_eq!(said("2026-12-24T11:59:00Z"), "1 minute ago");
        assert_eq!(said("2026-12-24T11:55:00Z"), "5 minutes ago");
        assert_eq!(said("2026-12-24T09:00:00Z"), "3 hours ago");
        assert_eq!(said("2026-12-24T11:00:00+02:00"), "3 hours ago");
        assert_eq!(said("2026-12-23T10:00:00Z"), "yesterday");
        assert_eq!(said("2026-12-20T12:00:00Z"), "4 days ago");
        assert_eq!(said("2025-12-24T10:00:00Z"), "24 Dec 2025");
        assert_eq!(said("soon"), "soon");
    }

    #[test]
    fn days_are_counted_over_leap_years() {
        assert_eq!(days_since_1970(1970, 1, 1), 0);
        assert_eq!(days_since_1970(2000, 3, 1), 11_017);
        assert_eq!(days_since_1970(2024, 2, 29), 19_782);
    }

    #[test]
    fn names_are_made_safe_for_paths() {
        assert_eq!(encode("feat/a b#1", true), "feat/a%20b%231");
        assert_eq!(encode("area/ui?", false), "area%2Fui%3F");
    }

    #[test]
    fn search_words_say_which_and_how_sorted() {
        assert_eq!(
            search_words("o/r", Filter::Closed, "author:me fix"),
            "repo:o/r is:pr is:closed is:unmerged author:@me fix sort:created-desc"
        );
        assert_eq!(
            search_words("o/r", Filter::All, "sort:updated-desc"),
            "repo:o/r is:pr sort:updated-desc"
        );
        assert_eq!(
            search_words("o/r", Filter::All, "repo:other/r fix ORG:x"),
            "repo:o/r is:pr fix sort:created-desc"
        );
    }

    #[test]
    fn files_without_lines_say_why() {
        let note = |node: Value| file(&node).lines[0].text.clone();
        assert!(note(json!({"status": "modified", "additions": 9000})).contains("too large"));
        assert!(note(json!({"status": "renamed"})).contains("renamed"));
        assert!(note(json!({"status": "added", "sha": EMPTY_FILE})).contains("empty"));
        assert!(note(json!({"status": "modified"})).contains("not a text file"));
    }
}
