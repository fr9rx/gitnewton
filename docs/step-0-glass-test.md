# Step 0: glass test

> This describes the first version, up to commit `948ec16`. After trying it, the owner chose
> flat, thinner branches and commits: see [the new look](classic-tree/rest.png).

Measured on 2026-12-24 on the owner's PC (i3-1315U, Intel UHD, 1920x1080 at 60 Hz, 125%
display scale), in a release build. Recommendation: go ahead with GPUI. No sign that the
`rust-glass` fallback is needed.

## Checklist

| Line in the spec | Result |
|---|---|
| Tree, sidebar and hover box match the mockup | Stills match closely, see below. The motion uses the mockup's numbers and has tests, but only the owner can say whether it feels the same |
| Newton effect on branches and commits | Built. For the owner to judge, pictures below |
| 60 fps while gliding, hovering and in the 10,000-line diff | Met: 60.0 fps |
| 60 fps with 5,000 commits | Met: 60.0 fps, also maximized |
| Diff text as sharp as in Zed | Not compared side by side. It uses GPUI's own text drawing, unchanged, with subpixel smoothing on |
| Memory under 150 MB | Met: 57 MB. A plain GPUI window takes 40 MB |
| Almost no CPU use after 10 seconds without input | No frames are drawn. 12 ms of CPU time per second, about 1% of one core: GPUI on Windows wakes up at every screen refresh |
| Automated image tests | 8 tests, in a hidden window |
| Resizing, minimising, another display scale | Tested at three sizes and at 100%, 125%, 150% and 200% |

## Frame times

Six seconds each. A frame has 16.7 ms.

| Scene | Frames per second | Graphics chip per frame: usual, longest | Frames later than 25 ms |
|---|---|---|---|
| Glide | 60.0 | 2.0 ms, 2.5 ms | 1 of about 360 |
| Hover | 60.0 | 2.2 ms, 3.4 ms | 1 of about 360 |
| Zoom | 60.0 | 1.8 ms, 2.1 ms | 0 |
| 10,000-line diff | 60.0 | 2.4 ms, 2.8 ms | 0 |
| Glide, 5,000 commits | 60.0 | 2.6 ms, 3.4 ms | 0 |
| Hover, 5,000 commits, maximized | 60.0 | 2.7 ms, 3.3 ms | 0 |

The window itself opens after about 0.1 s. The time until its first picture was not measured.

## The Newton effect

At rest:

![At rest](step-0/rest.png)

Half way, with white light running along the branch:

![Half way](step-0/branch_half.png)

Settled:

![Settled](step-0/branch_settled.png)

On a commit:

![Commit](step-0/commit_settled.png)

Enlarged six times:

![Branch, enlarged](step-0/closeup_branch.png)
![Commit, enlarged](step-0/closeup_commit.png)

## Next to the mockup

The same branch picked in the sidebar. The mockup's web fonts were not available when this
picture of it was taken, so its letters differ.

![Mockup](step-0/mockup_safe_push.jpg)
![gitnewton](step-0/picked_safe_push.png)

Differences:

- A lit branch or commit gets less extra white than in the mockup, because the Newton effect
  now does that job.
- The mockup opens with a hover box showing, and has a hint line at the bottom. Both are left out.
- Moving between commits with the keyboard is not built yet.

## Text and long histories

![Diff text, enlarged](step-0/closeup_text.png)
![5,000 commits, zoomed out](step-0/long_history_small.png)

## How it is built

- GPUI 0.3.0 has no hook for custom shaders. Its README mentions an example, but there is none.
  So `vendor/gpui` gets one new scene item, and scaled text for the growing box.
  `vendor/gpui_renderer_d3d11` gets one place to plug in a glass drawer. Everything else is in
  `crates/glass`.
- GPUI 0.3.0 needs Rust 1.100. `rust-toolchain.toml` pins 1.100.1 for this project only.
- Offscreen drawing exists on Windows only as `Window::render_to_image`, in GPUI's
  `test-support` feature. There is no `headless-renderer` feature for Windows.
- Losing the graphics device is handled in the code but not tested.

## Try it

```powershell
cargo run --release -p gitnewton
```

```powershell
cargo run --release -p gitnewton -- --commits 5000 --maximized
```

Tests, and the pictures in `target/images`:

```powershell
cargo test --release
```

For measuring, build the app alone. Building the examples with it adds GPUI's test support.

```powershell
cargo build --release -p gitnewton --bins
```
