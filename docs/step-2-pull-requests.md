# Step 2: pull requests

Built on 2026-12-24. The owner asked for it to do the website's job for pull requests.

## What it does

- "Pull requests" is a tab next to "Tree", at the top of the sidebar. It is always there: without a
  repo, or with one that has no remote, it says why it is empty. Only the "Tree" tab, a branch or
  "Changes" leaves it. It shows how many are open.
- It lists open, merged, closed or all of them, 40 at a time, with GitHub's search words such as
  `author:me` or `label:bug`. When none is open, it begins with all of them, so the old ones show.
- One pull request has its conversation, commits, checks and changed files. The changed files are
  one long list with the comments on their lines. A click on a commit shows only its changes.
- Comments: in the conversation, on a line, and as answers. Own ones can be changed and deleted.
  Threads can be resolved. A comment on a line can wait for a review.
- Reviews: comment, approve, request changes.
- Merging: merge commit, squash or rebase, as the repo allows, with the message to change first.
  Also merging once it is ready, updating the branch, and deleting it afterwards.
- Making a new one, also from a branch that is only on this PC: the question offers to push it, or
  the commits that GitHub doesn't have yet.
- Changing its title and text, drafts, closing and opening again, labels,
  assignees and reviewers.
- The hover box of a branch in the tree names its open pull request.

## Safety rules it follows

- Merging names the commit that was on the screen, so GitHub refuses if somebody has pushed since.
- When new commits arrive while the user is writing on a line, reviewing or merging, the version on
  the screen stays, and a bar offers the new one. Merging and approving wait until it was opened.
- A comment on a line, and a review, go to the commit they were written on. The files on the
  screen are always of the same commit as the pull request.
- Changing a text is refused when somebody else has changed it since. Only what the user changed
  is sent.
- Deleting a branch is refused when it has changed since, is the default branch, or another open
  pull request goes into it, because GitHub would close that one.
- Merging, closing and deleting ask first. The merge question names the repo and the branch.
- In a low window the questions scroll, and their buttons stay in view.
- Text that was typed stays when GitHub refuses, when a question is closed, and when another pull
  request or repo is opened. Closing the app asks first when something is not sent.
- When GitHub leaves out a part of a pull request, a bar says so.
- What people write goes to `gh` through its input, never on a command line. The app never sees
  the token.

## Tests

- `crates/core/tests/pulls.rs`: every action, against a made-up `gh` that behaves like GitHub.
- `crates/window/tests/pulls.rs`: the whole app with the same made-up `gh`. Its pictures are in
  `target/images/pulls_*.png`. It also fails when a 10,000-line pull request draws too slowly for
  60 fps: a frame took 3.5 ms, and 95% took under 7.4 ms.
- Only reading was tried on the real GitHub, with the public repo `cli/cli`. To look at a real
  pull request without changing anything:

```
$env:GITNEWTON_LOOK="<folder>"; $env:GITNEWTON_PULL="<number>"; cargo test --release -p gitnewton --test pulls
```

## Known limits

- Nothing that changes something was tried on the real GitHub. That is for the owner.
- Not there: reactions, comments on several lines at once, asking a team for a review, merge
  queues, dismissing a review, and images inside texts (they are links).
- GitHub answers slowly: with `cli/cli`, the first list took 4 to 6 seconds and a pull request 2.4.
  The list is read when the repo opens, so it is usually there before it is needed.
- Memory with pull requests open was not measured.
- Conflicts are solved on the PC, not in the app.
- Only github.com. GitHub Enterprise would be asked in the wrong place.
- A review that was begun on the website and not sent doesn't show here.
