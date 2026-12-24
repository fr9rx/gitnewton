# gitnewton v1: spec

Status: confirmed by the owner on 2026-12-24. Progress is in `TASKS.md`.

## Purpose

A fast, light desktop app for daily Git and GitHub work, so the owner doesn't need a
browser tab or typed `git` and `gh` commands. It is built first for the owner's own use.
Other users are a bonus.

## What gets built

A liquid glass window for Windows, written in Rust. A TUI follows after v1 and uses the
same core. Claude writes the code in small steps; the owner reviews.

## Build order

v1 is steps 0 to 4. Do one step per session. At the end of a step, check it, update
`TASKS.md`, report and stop, so the owner can try it before the next step starts.

0. **Glass test.** A small window with a glass sidebar, a sample branch tree with hover
   boxes, and a 10,000-line diff. It checks speed, memory and text quality on the
   owner's PC before anything is built on top. Its checklist is under "UI framework and
   glass".
1. **Local Git.** Branch tree, changed files, diffs, stage and unstage, commit, create and
   switch branches, fetch, pull, push, and the three risky actions below.
2. **Pull requests.** List, diff, comment, approve, merge. Widened by the owner on 2026-12-24:
   it should do the website's job for pull requests, old and new ones included.
3. **Issues and notifications.** One inbox of what needs attention.
4. **CI.** GitHub Actions runs, failed logs, rerun.
5. **TUI** (after v1).

## Engine

- The installed `git` and `gh` do all the work. The owner asked for the proven tools, so
  no gitoxide, libgit2 or own Git code.
- Start both programs directly with an argument list, never through a shell.
- Read machine formats only: `git status --porcelain=v2 -z`, `git log` with an explicit
  format and NUL separators, `gh ... --json` and `gh api`.
- Run them off the UI thread, with a way to cancel. The window never freezes while waiting.
- Turn off terminal prompts (`GIT_TERMINAL_PROMPT=0`) so a hidden prompt can't hang the app.
- Background reads set `GIT_OPTIONAL_LOCKS=0`, so they never touch the index or get in the
  way of a `git` command the owner is running.
- Start child processes without a console window.
- `gh` handles sign-in. The app never reads, shows, logs or stores the token.
- Show the tool's own error text when a command fails.

## Structure

A Cargo workspace:

- a **core** crate: runs `git` and `gh`, parses the output, holds the data and works out the
  tree layout. It has no UI dependency, so the TUI can reuse it.
- a **window** crate: the app's views, built with GPUI.
- a **glass** crate: our own liquid glass for GPUI, drawn on the graphics chip.

- `vendor/`: our pinned copies of the GPUI crates we change.

No web view of any kind. Keep GPUI types out of the core crate.

The folder is not a Git repo yet. Start step 0 with `git init`, a `.gitignore` for `target/`,
the two licence files, and a commit of the spec and mockup.

The app opens a repo from its command line (`gitnewton <folder>`), a folder picker or a list
of recent repos, and starts on the last one used.

## UI framework and glass

Decided by the owner on 2026-12-24, replacing `rust-glass`: GPUI, plus our own
hardware-accelerated glass extension in the spirit of glassloom. Performance and memory come
first in every choice here.

**Where it plugs in.** GPUI 0.3.0 draws on Windows with Direct3D 11, in a separate crate,
`gpui_renderer_d3d11`. Its scene has a fixed list of things it can draw, and no public hook
for custom shaders was found (its README mentions a custom shader example; look for it first,
because an official hook would be better). Without one, we pin our own version of GPUI, with
its Windows renderer replaced by ours:

- Copy `gpui` (for new scene items) and `gpui_renderer_d3d11` (for drawing them) at exactly
  0.3.0 into `vendor/`, and apply them with Cargo's `[patch.crates-io]`. Pin every other
  `gpui_*` crate to `=0.3.0` too.
- "Our renderer" means GPUI's renderer with glass added, not one written from nothing. Its
  text, clipping and batching stay as they are.
- Commit the untouched copies first, then our changes in separate small commits, so moving to
  a newer GPUI stays cheap. Keep the Apache-2.0 licence files and mark changed files.
- Everything that can live outside those copies goes in the glass crate.

**Two new things to draw:**

1. **Glass panel**, for the sidebar, toolbar, menus and hover box. Copies what is already
   drawn behind it, blurs it, and bends it at the bevelled edge.
2. **Glass tree**, for the branches and commits. It only bends its own dotted ground, so it
   needs no copy of the window. Draw the visible tube pieces into one small distance texture
   with "keep the smallest" blending, shade that in one pass, then draw the discs as instances.

**Rules for speed and memory:**

- Draw only what is on screen. Never bake the whole history into a texture as the mockup
  does: at 5,000 commits that map would take over a gigabyte.
- Copy only the area behind a panel plus its bend margin, not the whole window. Share one
  copy between panels that don't overlap. Blur at reduced size.
- Create textures once and reuse them; recreate only on resize or device loss.
- Draw nothing when nothing changes.
- Compile shaders at build time, not at startup.
- If a frame runs late, lower blur quality before dropping frames.

**Existing work to learn from**, checking licences before copying any code:

- vetro (MIT, its GPUI patches Apache-2.0): patches GPUI 0.3.0 for Direct3D 11 glass the same
  way. It copies the full window for each glass element, which our rules avoid.
- glassloom (MIT): Direct3D 11 glass on the older GPUI 0.2.2. Its Windows checks ran only on
  Microsoft's software renderer, not on a real graphics chip.

**Step 0 is done when**, in a release build on the owner's PC:

- [ ] The sample tree, sidebar and hover box match the mockup, compared side by side in
      screenshots, including gliding, dragging, zooming and the hover animation
- [ ] The Newton effect works on branches and commits, and screenshots of it at rest, half way
      and settled are in the report for the owner to judge
- [ ] It holds 60 fps while gliding and hovering, and in the 10,000-line diff
- [ ] A generated tree of 5,000 commits also holds 60 fps
- [ ] Diff text is as sharp as in the Zed editor
- [ ] Private working set is recorded for a plain GPUI window and for the full test, and the
      full test is under 150 MB. The owner's Zed editor, also GPUI, stays at or below about
      100 MB, so memory is not expected to be a problem
- [ ] CPU use is almost none after 10 seconds without input
- [ ] Glass drawing has automated image tests, using the renderer's own offscreen mode
      (`headless-renderer`)
- [ ] It survives resizing, minimising and moving to another display scale

If a line can't be met, report the measured numbers and what was tried. A known small GPUI flaw
on this Windows version is a missing top window border (zed-industries/gpui issue 145); it is
most visible in light themes and does not block the step.

## Branch tree

**Changed by the owner after trying step 0:** branches and commits are flat and thinner, not
glass. The sidebar, toolbar, menus and hover box stay glass. Where the text below says
otherwise, this wins:

- Branches are thin off-white lines. Commits are smaller points filled with their branch's
  colour, with an off-white ring. This is the mockup's look without WebGL, but thinner. The
  sizes are constants at the top of `crates/glass/src/drawer.rs`.
- Pointing at a branch gives its line the branch's colour and a little more width, and dims the
  others. Pointing at a commit makes it grow a little, with a soft halo.
- A short branch name is centered on the branch's first point. A long one goes in the middle
  between the first two points, or on the first when there is only one.
- The Newton effect needs glass, so it is gone from the tree. The last version with it is
  commit `948ec16`.
- The owner approved these looks on 2026-12-24, and step 1 was started.

The owner approved the design on 2026-12-24: the clickable mockup in `mockups/index.html` is
how the branch view must look and move. Match it. Open it in Chrome or Edge. Where this text
and the mockup differ on looks or motion, the mockup wins, except for the Newton effect below;
its data is made up.

- Branches and commits are clear glass with no tint. Flat colour is used only for the branch
  names, the sidebar dots and the title of a branch's hover box.
- Branches are clear tubes. Commits are flat circles, not spheres: a plain pane with a thin
  bevelled edge, and the branch line stops at that edge. Both bend the background at their
  edges, catch white light and cast a soft dark shadow. At rest there is only the faint
  rainbow fringe the mockup already has. Pointing at one sets off the Newton effect below.
- The mockup works out the shapes once as a distance map and only looks it up per frame,
  which kept it at 60 fps on the owner's PC with 26 commits. The Rust version must not copy
  that method; see "UI framework and glass".
- Moving the mouse towards the left or right side makes the view glide that way, faster
  nearer the side. It stops on a commit, at either end of the history, while dragging and
  when the mouse leaves the tree. It is off with reduced motion.

**The Newton effect**, the app's signature. The name gitnewton ("get Newton") comes from Isaac
Newton, who used a glass prism to show that white light is made of colours. So the glass itself
is never tinted; colour appears only because light passes through it.

- **Pointing at a branch:** white light enters the tube at the point nearest the pointer and
  runs both ways along that branch. Where it passes, the bevelled edges split it into a
  spectrum, red to violet in the right order. The middle of the glass stays clear.
- **Pointing at a commit:** the same split appears around the rim of its disc.
- It takes about 0.4 seconds to spread, then holds still while the pointer stays. When the
  pointer leaves, it fades back to clear in about 0.25 seconds. It can reverse half way.
- Other branches still dim, as in the mockup. The hover box doesn't wait for the light.
- Keep it fine and bright, like light through real glass: thin at the edges, never a rainbow
  fill, and never covering text.
- Draw it in the tree's existing shading pass by bending each colour by a different amount.
  No extra textures, and no redrawing once the light has settled.
- With reduced motion on, the colours fade in place without travelling.

The mockup doesn't show this effect. Here this text wins over the mockup.

**Turning a real repo into the tree.** Git doesn't store which branch a commit was made on, so
the core crate works it out:

- The default branch is the middle row: its tip, followed back through first parents.
- Every other branch is followed back the same way until it meets a commit that already has a
  row. Branches go above and below the middle, and reuse a row once it is free.
- A merged branch that was deleted still gets its row. Its name comes from the merge commit's
  message when that names one; otherwise the row has no name.
- A local branch and its remote copy share one row, with a marker where each one is.
- A commit is always to the right of its parents. Commits on different rows may share a column.
- Colours repeat once they run out, never on neighbouring rows.
- Tags show as small labels. "You are here" marks the current commit, also when no branch is
  checked out. The view opens there.
- It must cope with an empty repo, one commit, several roots, merges of more than two branches
  and shallow clones. Each of these has a test.

**Behaviour:**

- Runs left to right, oldest to newest.
- Each branch has its own row, colour and name.
- Smooth curves where branches split and merge.
- Hovering a commit: a glass box grows out smoothly with the message, author, date and
  number of files changed.
- Hovering a branch line or name: a glass box with its last commit, ahead/behind counts,
  and its pull request if it has one. Local data shows at once; pull request data fills in,
  starting from step 2.
- The circle or line under the pointer lights up with the Newton effect.
- Moving between points moves the box smoothly, without flicker. The box never covers the
  point it describes and stays inside the window.
- Clicking a commit opens its changes.
- Drag to move, scroll to zoom. Dragging a commit pulls it instead: see `newton-motion.md`.
- Long histories load as you move.
- With Windows' reduced-motion setting on, boxes appear without movement.

## Look

Dark. Glass sidebar, toolbar, menus and hover boxes. Diffs and logs sit on a solid surface
so code stays easy to read. Include empty, loading and error states. Fonts are Fira Sans and
Fira Mono as in the mockup, shipped with the app under their open font licence.

The README opens with the story behind the name. The logo, chosen by the owner on 2026-12-24, is
the letter N made of two branches and a merge in the colours of light: `assets/logo.svg`. After
changing it, run `cargo run --release -p gitnewton --example icon` to redraw the app's icon. The
other ideas are in `mockups/logos/`.

The app starts with an opening screen, asked for by the owner on 2026-12-24 and styled after
Reasonix Studio's: light crosses a dark sky, hits the middle, the logo locks together there, and
"gitNewton" unfolds with the logo as its N. It takes 1.7 seconds plus a 0.7 second fade while the
repo loads behind it. A click or key skips it, and reduced motion makes it a short fade. The code
and drawings are our own: `crates/window/src/intro.rs`.

## Done means

- [ ] Under 150 MB in normal use, measured as the process's private working set
- [ ] 60 fps while scrolling a 10,000-line diff
- [ ] 60 fps while moving around a tree with 5,000 commits
- [ ] Hover box starts to appear within 0.1 s and never flickers
- [ ] Opens in under 1 second
- [ ] Almost no CPU use when idle
- [ ] Every Git action has an automated test on a throwaway repo
- [ ] The owner has used it for a full day of normal work

## Risky actions inside the app

Discard changes, delete branch and force push are included. Each one shows exactly what
will be lost and asks before running.

- Delete branch warns when the branch isn't merged.
- Force push uses `--force-with-lease` with the expected commit given explicitly, never
  plain `--force`, so it refuses if someone else has pushed.

## Rules for the build

Do without asking:

- create and change files in this project folder
- add Rust crates that the current step needs, with permissive licenses
- build, run and test the app
- create throwaway repos in a temporary folder, and test every action on them
- read the owner's real repos with commands that change nothing
- run `git init` in this project folder and commit locally

How to test without touching anything real: push, pull and fetch use a local bare repo as the
remote. Pull request, notification and CI actions run against recorded or fake `gh` output.
Trying them on real GitHub is for the owner, or needs their yes.

How to run it: Opus 5.6 leads each session and does the renderer, shaders and reviews. Sonnet
5.6 subagents may build defined pieces and tests. Sessions don't wait for answers: they skip
anything on the list below, carry on with the rest and report it.

Ask the owner first. In an unattended session, skip these and list them in the report:

- create the public GitHub repo, and the first push
- publish a release or a crate
- run anything that changes the owner's real repos, or anything on GitHub
- change the UI library

Never touch the PackGuard project. Commits don't credit Claude.

## Not in v1

Folder and file tree, macOS and Linux, GitLab, rebase and conflict editors, auto-update,
AI features.

## Priorities when goals conflict

1. Safety of the owner's code
2. Speed and memory
3. Looks

## Facts checked on 2026-12-23 and 2026-12-24

- PC: Windows 10 Pro, i3-1315U, Intel UHD Graphics, 1920x1080 at 60 Hz, 8 GB RAM with about
  1.3 GB free. Large parallel builds may run short of memory; limit jobs if they do.
- Installed: Rust 1.99.1 (MSVC), Git, `gh` (signed in), Visual Studio Build Tools 2022.
- `gpui`, `gpui_platform`, `gpui_platform_windows` and `gpui_renderer_d3d11` 0.3.0: published
  2026-12-09, Apache-2.0, from the makers of the Zed editor. The source tag is `v0.3.0` in
  zed-industries/gpui. Release builds compile shaders with `fxc.exe`, which is installed
  (Windows SDK 10.0.26100.0). GPUI tracks the latest stable Rust. Not yet built on this PC.
- Fallback if GPUI fails step 0: `rust-glass` 0.4.0, whose README reports 3 to 6 ms of GPU
  time per frame on an Intel UHD chip (i5-1345U).
- The name `gitnewton` was free on crates.io and GitHub.

## Assumptions

- License: MIT or Apache-2.0, at the user's option.
- The GitHub repo will be public from the start, once the owner approves creating it.
- How repos are opened, how rows and names are worked out for the tree, and the fonts were
  filled in during the spec review. The owner can change any of them.
