# Step 1: local Git

Built on 2026-12-24. The app now works with real repos.

## What it does

- Opens a repo from the command line, a folder picker (Ctrl+O) or the recent list, and starts
  on the last one used.
- Draws the branch tree from the repo's history: 1,500 commits at first, older ones as you move.
- Shows a commit's files and diffs, and the files that are not committed.
- Stages, unstages, commits, creates and switches branches, fetches, pulls and pushes.
- Discards changes, deletes a branch and force pushes. Each shows what would be lost and asks
  first, and refuses if anything changed after you looked.

## Safety rules it follows

Git allows some of these without a word. Each has a test.

- A branch that follows another one, such as `topic` following `origin/main`, is not pushed
  there without asking.
- Discarding never touches a folder or file that took the place of the discarded file, and
  never a repo inside the repo.
- Switching, creating a branch and pulling stop when they would replace a file that Git
  ignores, such as `.env`.
- Unstaging asks first when the staged version exists nowhere else.
- A pull that leaves conflicts is never reported as a success.
- Force push names the commit it expects on the remote, so it fails if someone else has pushed.
- A late answer never opens a question about another file or repo.

## Measured

Release build on the owner's PC, window maximized at 1920x1080. "Big repo" is a made-up one with
20,004 commits.

| What | Result | Goal |
|---|---|---|
| Gliding while older commits load, big repo | 60.0 fps, 0 late frames, 3 runs | 60 fps |
| Hovering, big repo | 60.0 fps, 0 late frames, 3 runs | 60 fps |
| Scrolling a 10,000-line diff | 60.0 fps, 0 late frames | 60 fps |
| Memory (private working set), big repo | 70 MB | under 150 MB |
| CPU when idle | 16 ms in 10 s | almost none |
| Window opens | 0.15 s | under 1 s |
| Big repo is on screen | about 0.5 s | under 1 s |

A late frame took more than 25 ms.

## Tests

- 54 tests of the engine, 36 of them on throwaway repos with local folders as remotes.
- 19 tests of the window and glass code, and 8 tests that compare pictures.
- One test uses the whole app for "a day of work" with a throwaway repo, partly with real mouse
  clicks and keys. Its pictures are saved in `target/images/`.

Run them with:

```
cargo test --release -j 4 -p gitnewton-core -p gitnewton-glass -p gitnewton
```

## Known limits

- Never tried with GitHub or any other real remote, or with a sign-in window.
- Changes made in other programs show up when the window gets the focus, or with F5.
- Switching branches can't be cancelled, because that would leave the files half switched. Only
  the download part of a pull can.
- Conflicts are solved in an editor. A pull that rebases and stops has to be finished with
  `git rebase --continue` in a terminal.
- Commits in the tree can't be reached with the keyboard.
- When a branch's first two points are far apart, a long name floats between them.
