<p align="center">
  <img src="assets/logo.svg" width="120" alt="The gitnewton logo: a letter N made of two branches and a merge">
</p>

# gitnewton

Say it as "get Newton". Isaac Newton held a glass prism in sunlight and showed that white light
is made of colours. gitnewton does something similar for a Git repo: it takes one long history and
splits it into branches you can see, each in its own colour. The logo is an N made of two branches
and a merge.

It is a fast, light Windows app for daily Git and GitHub work, written in Rust and drawn on the
graphics chip. There is no web view in it.

![The branch tree, with a box showing the commit under the pointer](docs/classic-tree/commit_settled.png)

## What it does

- **Branch tree:** the history runs from left to right, with a row and a colour for each branch.
  Point at a commit or branch for its details, drag to move and scroll to zoom.
- **Local Git:** see changed files and diffs, stage, commit, create and switch branches, fetch,
  pull and push.
- **Pull requests:** list, read, comment, review, merge and create them without opening a browser.
- **Care with risky actions:** discarding changes, deleting a branch and force pushing show what
  would be lost and ask first.
- **Newton's cradle:** after a commit or push, a steel ball hits the branch and the last commit
  swings out. Drag a commit and its branch stretches like a spring.

It is an early version. Issues, notifications and GitHub Actions are not in the app yet; see
[TASKS.md](TASKS.md) for progress.

## Install it

Download
[gitnewton-setup.exe](https://github.com/fr9rx/gitnewton/releases/latest/download/gitnewton-setup.exe)
and run it. It installs for your account only, so it doesn't need an administrator. It is not
signed, so Windows may show a warning. Remove the app in Windows Settings, like any other.

## What you need

- 64-bit Windows. It is developed and measured on Windows 10.
- [Git](https://git-scm.com/download/win)
- [GitHub CLI](https://cli.github.com), signed in with `gh auth login`, for pull requests

gitnewton runs the `git` and `gh` you have installed. `gh` handles the sign-in, and the app never
sees your token.

## Build it yourself

You need [Rust](https://rustup.rs) and the Visual Studio Build Tools with the C++ workload and a
Windows SDK. Rustup picks the right Rust version by itself.

Run the app:

```powershell
cargo run --release -p gitnewton --bin gitnewton
```

Look around with a sample project instead of a repo:

```powershell
cargo run --release -p gitnewton --bin gitnewton -- --sample
```

Make the installer, `target\gitnewton-setup.exe`:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1
```

Run the tests:

```powershell
cargo test --release -j 4 -p gitnewton-core -p gitnewton-glass -p gitnewton
```

## Make a new version

Change `version` in [Cargo.toml](Cargo.toml), run `cargo check` so that `Cargo.lock` follows, and
commit both. Then push a tag with the same version, for example:

```powershell
git tag v6.0.2
```

```powershell
git push origin main v6.0.2
```

Only such a tag starts the [installer workflow](.github/workflows/installer.yml). It builds the
installer on GitHub, then installs, opens and uninstalls the app there to check that it works. If
all of that passes, it publishes the installer as a
[release](https://github.com/fr9rx/gitnewton/releases). If the tag and the version in `Cargo.toml`
differ, the run stops and says so.

## Where things are

| Folder | What is in it |
|---|---|
| `crates/core` | Runs `git` and `gh`, reads their output and lays out the tree |
| `crates/window` | The app's window and views |
| `crates/glass` | The glass and the branch tree, drawn with Direct3D 11 |
| `crates/setup` | The installer and uninstaller |
| `vendor` | Our changed copies of two [GPUI](https://github.com/zed-industries/gpui) crates |
| `specs`, `docs` | What is planned, and reports with measurements |

## Licence

MIT or Apache-2.0, whichever you prefer: [LICENSE-MIT](LICENSE-MIT),
[LICENSE-APACHE](LICENSE-APACHE). The GPUI copies in `vendor` are Apache-2.0, and the Fira fonts
are under the SIL Open Font License in [assets/fonts](assets/fonts).
