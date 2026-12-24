//! Uses the window with a throwaway repo, the way a user would: open it, look at commits,
//! stage, commit, make and delete branches, push. The window is hidden, and its pictures
//! are saved to `target/images/`.
//!
//! `cargo test --release --test repo`
//!
//! With `GITNEWTON_LOOK=<folder>` it only draws that repo, and changes nothing in it.

use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    process::{Command, exit},
    rc::Rc,
    time::Duration,
};

use anyhow::{Context as _, Result, bail, ensure};
use gitnewton::workspace::{Dialog, DiffState, Options, Source, Workspace};
use gitnewton_core::read::{Change, Kind};
use gpui::{
    AnyWindowHandle, App, AsyncApp, Bounds, Context, Entity, EntityInputHandler as _, QuitMode,
    Window, WindowBounds, WindowOptions, point, prelude::*, px, size,
};

fn main() {
    let folder = std::env::temp_dir().join(format!("gitnewton-window-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let config = folder.join("config");
    fs::write(
        &config,
        "[user]\nname = Tester\nemail = tester@example.com\n[init]\ndefaultBranch = main\n\
         [core]\nautocrlf = false\n",
    )
    .unwrap();
    // SAFETY: nothing else runs yet. Keeps the user's own Git settings out of the test.
    unsafe {
        std::env::set_var("GIT_CONFIG_GLOBAL", &config);
        std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
    }

    let passed = Rc::new(Cell::new(false));
    let result = passed.clone();
    let place = folder.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        cx.set_quit_mode(QuitMode::Explicit);
        gitnewton::init(cx).unwrap();
        cx.spawn(async move |cx| {
            let (name, answer) = match std::env::var_os("GITNEWTON_LOOK") {
                Some(folder) => ("look", look(folder.into(), cx).await),
                None => ("a_day_of_work", a_day_of_work(&place, cx).await),
            };
            match answer {
                Ok(()) => {
                    println!("test {name} ... ok");
                    result.set(true);
                }
                Err(error) => println!("test {name} ... FAILED: {error:#}"),
            }
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    let _ = fs::remove_dir_all(&folder);
    if !passed.get() {
        exit(1);
    }
}

struct User {
    window: AnyWindowHandle,
    view: Entity<Workspace>,
}

impl User {
    fn does(
        &self,
        cx: &mut AsyncApp,
        what: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>),
    ) -> Result<()> {
        let view = self.view.clone();
        cx.update(|cx| {
            self.window.update(cx, |_, window, cx| {
                view.update(cx, |view, cx| what(view, window, cx));
            })
        })
    }

    /// Waits until something is true, and no longer than ten seconds.
    async fn sees(
        &self,
        cx: &mut AsyncApp,
        what: &str,
        is_true: impl Fn(&Workspace) -> bool,
    ) -> Result<()> {
        for _ in 0..500 {
            if cx.update(|cx| is_true(self.view.read(cx))) {
                return Ok(());
            }
            cx.background_executor()
                .timer(Duration::from_millis(20))
                .await;
        }
        let notice = cx.update(|cx| {
            let notice = self.view.read(cx).notice.as_ref();
            notice.map(|notice| notice.text.clone())
        });
        bail!("waited for: {what}. The window says: {notice:?}")
    }

    async fn rests(&self, cx: &mut AsyncApp) -> Result<()> {
        self.sees(cx, "nothing is running", |view| view.busy.is_none())
            .await
    }

    /// Lets animations finish and saves a picture.
    fn picture(&self, name: &str, cx: &mut AsyncApp) -> Result<()> {
        let view = self.view.clone();
        cx.update(|cx| {
            self.window.update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
                view.update(cx, |view, _| {
                    let size = window.viewport_size();
                    let size = [f32::from(size.width) as f64, f32::from(size.height) as f64];
                    for _ in 0..150 {
                        view.tick(1.0 / 60.0, size);
                    }
                });
                window.refresh();
                window.draw(cx).clear(cx);
                let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/images");
                fs::create_dir_all(&folder)?;
                window
                    .render_to_image()?
                    .save(folder.join(format!("repo_{name}.png")))?;
                anyhow::Ok(())
            })
        })?
    }

    fn types(&self, text: &str, message: bool, cx: &mut AsyncApp) -> Result<()> {
        self.does(cx, |view, window, cx| {
            let field = if message { &view.message } else { &view.name };
            let field = field.clone().expect("made with the window");
            field.update(cx, |field, cx| {
                field.replace_text_in_range(None, text, window, cx);
            });
        })
    }
}

fn git(folder: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(folder)
        .output()?;
    let error = String::from_utf8_lossy(&output.stderr);
    ensure!(output.status.success(), "git {args:?}: {error}");
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn commit(folder: &Path, file: &str, text: &str, message: &str) -> Result<()> {
    fs::write(folder.join(file), text)?;
    git(folder, &["add", "--all"])?;
    git(folder, &["commit", "--quiet", "--message", message])?;
    Ok(())
}

/// A small project with branches, a merge, a tag, and a remote.
fn make_repo(place: &Path) -> Result<PathBuf> {
    let repo = place.join("notes-app");
    let remote = place.join("remote.git");
    fs::create_dir_all(&repo)?;
    fs::create_dir_all(&remote)?;
    git(&remote, &["init", "--quiet", "--bare"])?;
    git(&repo, &["init", "--quiet"])?;
    let code = "fn main() {\n    println!(\"hello\");\n}\n";
    commit(&repo, "main.rs", code, "Start the project")?;
    commit(&repo, "list.rs", "one\ntwo\n", "Show a list of notes")?;
    git(&repo, &["switch", "--quiet", "--create", "search"])?;
    commit(&repo, "search.rs", "find\n", "Find notes by title")?;
    commit(&repo, "search.rs", "find\nfilter\n", "Filter by date")?;
    git(&repo, &["switch", "--quiet", "main"])?;
    commit(&repo, "list.rs", "one\ntwo\nthree\n", "Sort notes by date")?;
    git(&repo, &["merge", "--quiet", "--no-edit", "search"])?;
    git(&repo, &["branch", "--quiet", "--delete", "search"])?;
    git(&repo, &["tag", "v0.1"])?;
    let url = remote.display().to_string();
    git(&repo, &["remote", "add", "origin", &url])?;
    git(
        &repo,
        &["push", "--quiet", "--set-upstream", "origin", "main"],
    )?;
    git(&repo, &["switch", "--quiet", "--create", "dark-mode"])?;
    commit(&repo, "theme.rs", "dark\n", "Add a dark theme")?;
    commit(
        &repo,
        "theme.rs",
        "dark\nlight\n",
        "Switch themes with a key",
    )?;
    git(&repo, &["switch", "--quiet", "main"])?;
    commit(
        &repo,
        "main.rs",
        &code.replace("hello", "notes"),
        "Say what it is",
    )?;
    Ok(repo)
}

fn has(view: &Workspace, path: &str, is_right: impl Fn(&Change) -> bool) -> bool {
    view.changes().iter().any(|c| c.path == path && is_right(c))
}

/// Opens a repo in a hidden window and only looks at it.
async fn look(folder: PathBuf, cx: &mut AsyncApp) -> Result<()> {
    let started = std::time::Instant::now();
    let user = open_window(Source::Folder(Some(folder)), None, cx).await?;
    user.picture("look", cx)?;
    user.sees(cx, "the repo", |view| view.open.is_some())
        .await?;
    let read = started.elapsed();
    user.picture("look", cx)?;
    user.does(cx, |view, _, cx| {
        for _ in 0..6 {
            view.motion.zoom_step(1.0 / 1.3);
        }
        cx.notify();
    })?;
    user.picture("look_small", cx)?;
    let text = cx.update(|cx| {
        let tree = &user.view.read(cx).motion.tree;
        let (low, high) = tree.rows();
        format!(
            "{} commits on {} branches in rows {low} to {high}",
            tree.commits.len(),
            tree.branches.len()
        )
    });
    println!("{text}, ready after {read:?}");
    Ok(())
}

async fn open_window(
    source: Source,
    recent_file: Option<PathBuf>,
    cx: &mut AsyncApp,
) -> Result<User> {
    let options = Options {
        source,
        bench: None,
        recent_file,
    };
    let window = cx
        .update(|cx| {
            let bounds = Bounds {
                origin: point(px(0.0), px(0.0)),
                size: size(px(1400.0), px(860.0)),
            };
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: None,
                    focus: false,
                    show: false,
                    ..Default::default()
                },
                |_, cx| cx.new(|_| Workspace::new(options, false)),
            )
        })
        .await?;
    Ok(User {
        window: window.into(),
        view: cx.update(|cx| window.entity(cx))?,
    })
}

async fn a_day_of_work(place: &Path, cx: &mut AsyncApp) -> Result<()> {
    let repo = make_repo(place)?;
    let recent_file = place.join("recent.txt");
    let user = open_window(Source::Folder(None), Some(recent_file.clone()), cx).await?;
    user.picture("0_welcome", cx)?;

    // A folder without a repo says why.
    let nothing = place.join("nothing");
    fs::create_dir_all(&nothing)?;
    user.does(cx, |view, _, cx| view.open_folder(nothing, cx))?;
    user.sees(cx, "an error", |view| view.failed.is_some())
        .await?;
    user.picture("1_no_repo", cx)?;

    let folder = repo.clone();
    user.does(cx, |view, _, cx| view.open_folder(folder, cx))?;
    user.sees(cx, "the repo", |view| view.open.is_some())
        .await?;
    ensure!(fs::read_to_string(&recent_file)?.contains("notes-app"));
    user.picture("2_tree", cx)?;
    cx.update(|cx| {
        let tree = &user.view.read(cx).motion.tree;
        ensure!(tree.commits.len() == 9, "{} commits", tree.commits.len());
        let names: Vec<&str> = tree.branches.iter().map(|b| b.name.as_str()).collect();
        ensure!(names[0] == "main", "main is in the middle: {names:?}");
        ensure!(
            names.contains(&"search"),
            "a deleted branch keeps its name: {names:?}"
        );
        ensure!(names.contains(&"dark-mode"), "{names:?}");
        Ok(())
    })?;

    // Point at a commit: its files are counted.
    user.does(cx, |view, _, _| view.motion.show_commit(3))?;
    user.picture("3_hover", cx)?;
    user.sees(cx, "the files of a commit", |view| {
        view.files_of(3).is_some()
    })
    .await?;
    user.picture("3_hover_counted", cx)?;

    // Open one.
    user.does(cx, |view, _, cx| {
        let tree = view.motion.tree.clone();
        let index = tree
            .commits
            .iter()
            .position(|c| c.message == "Filter by date");
        view.open_commit(index.expect("made above"), cx);
    })?;
    user.sees(
        cx,
        "a diff",
        |view| matches!(&view.diff, DiffState::Ready(lines) if lines.len() > 1),
    )
    .await?;
    user.picture("4_commit", cx)?;

    // Change files, stage one of them, commit it.
    fs::write(repo.join("list.rs"), "one\n2\nthree\n")?;
    fs::write(repo.join("ideas.txt"), "sync\nshare\n")?;
    fs::remove_file(repo.join("search.rs"))?;
    user.does(cx, |view, _, cx| {
        view.refresh(cx);
        view.open_changes(cx);
    })?;
    user.sees(cx, "three changes", |view| view.changes().len() == 3)
        .await?;
    user.sees(
        cx,
        "the first diff",
        |view| matches!(&view.diff, DiffState::Ready(lines) if !lines.is_empty()),
    )
    .await?;
    user.picture("5_changes", cx)?;
    user.does(cx, |view, _, cx| {
        let change = view.changes().iter().find(|c| c.path == "list.rs");
        let change = change.cloned().expect("changed above");
        view.stage(vec![change], cx);
    })?;
    user.sees(cx, "a staged file", |view| {
        has(view, "list.rs", |c| c.staged == Some(Kind::Modified))
    })
    .await?;
    user.types("Count with a digit\n\nIt is shorter.", true, cx)?;
    user.picture("6_ready_to_commit", cx)?;
    user.does(cx, |view, _, cx| view.commit_staged(cx))?;
    user.sees(cx, "the new commit", |view| {
        view.motion.tree.commits.len() == 10
    })
    .await?;
    ensure!(git(&repo, &["log", "-1", "--format=%s"])? == "Count with a digit");
    ensure!(git(&repo, &["log", "-1", "--format=%b"])? == "It is shorter.");
    let empty = cx.update(|cx| {
        let field = user.view.read(cx).message.clone();
        field.is_some_and(|field| field.read(cx).text().is_empty())
    });
    ensure!(empty, "the message is cleared after committing");
    ensure!(repo.join("ideas.txt").exists(), "what is not staged stays");
    user.picture("7_committed", cx)?;

    // Discard asks first, and shows what goes.
    user.does(cx, |view, _, cx| {
        view.ask_discard(view.changes().to_vec(), cx)
    })?;
    user.sees(cx, "a question", |view| {
        matches!(&view.dialog, Some(Dialog::Discard(plan, lines))
            if plan.files.len() == 2 && lines.len() > 3)
    })
    .await?;
    user.picture("8_discard", cx)?;
    ensure!(repo.join("ideas.txt").exists(), "asking changes nothing");
    user.does(cx, |view, _, cx| view.confirm(cx))?;
    user.sees(cx, "no changes", |view| view.changes().is_empty())
        .await?;
    ensure!(repo.join("search.rs").exists() && !repo.join("ideas.txt").exists());

    // Push, then make a branch.
    user.rests(cx).await?;
    user.does(cx, |view, _, cx| {
        let main = view.current().cloned().expect("on main");
        view.push(main, cx);
    })?;
    user.sees(cx, "nothing left to push", |view| {
        let up = view.current().and_then(|branch| branch.upstream.clone());
        up.is_some_and(|up| up.ahead == 0)
    })
    .await?;
    let remote = place.join("remote.git");
    ensure!(git(&remote, &["rev-parse", "main"])? == git(&repo, &["rev-parse", "main"])?);
    user.rests(cx).await?;
    user.does(cx, |view, window, cx| view.ask_name(None, window, cx))?;
    user.types("export", false, cx)?;
    user.picture("9_new_branch", cx)?;
    user.does(cx, |view, _, cx| view.create_branch(cx))?;
    user.sees(cx, "the new branch", |view| {
        view.current().is_some_and(|branch| branch.name == "export")
    })
    .await?;
    user.sees(cx, "the dialog closes", |view| view.dialog.is_none())
        .await?;
    user.rests(cx).await?;

    // The menu of another branch, and deleting it.
    user.does(cx, |view, _, cx| {
        let open = view.open.as_ref().expect("opened above");
        let branch = open.branches.iter().find(|b| b.name == "dark-mode");
        view.dialog = Some(Dialog::Branch(branch.cloned().expect("made above")));
        cx.notify();
    })?;
    user.picture("10_branch_menu", cx)?;
    user.does(cx, |view, _, cx| view.ask_delete("dark-mode".into(), cx))?;
    user.sees(
        cx,
        "a question",
        |view| matches!(&view.dialog, Some(Dialog::Delete(plan)) if plan.lost.len() == 2),
    )
    .await?;
    user.picture("11_delete", cx)?;
    user.does(cx, |view, _, cx| view.confirm(cx))?;
    user.sees(cx, "one branch less", |view| {
        let open = view.open.as_ref().expect("opened above");
        !open.branches.iter().any(|b| b.name == "dark-mode")
    })
    .await?;
    user.rests(cx).await?;

    // An error is Git's own text, and a question never outlives its repo.
    user.does(cx, |view, _, cx| view.pull(cx))?;
    user.sees(cx, "Git's error", |view| {
        view.notice.as_ref().is_some_and(|notice| notice.error)
    })
    .await?;
    user.picture("12_error", cx)?;
    user.rests(cx).await?;
    fs::write(repo.join("list.rs"), "changed\n")?;
    let other = place.join("other");
    fs::create_dir_all(&other)?;
    git(&other, &["init", "--quiet"])?;
    fs::write(other.join("list.rs"), "keep me\n")?;
    user.does(cx, |view, _, cx| view.refresh(cx))?;
    user.sees(cx, "a change", |view| view.changes().len() == 1)
        .await?;
    let folder = other.clone();
    user.does(cx, |view, _, cx| {
        view.ask_discard(view.changes().to_vec(), cx);
        view.open_folder(folder, cx);
    })?;
    user.sees(cx, "the other repo", |view| {
        view.open
            .as_ref()
            .is_some_and(|open| open.repo.name() == "other")
    })
    .await?;
    cx.background_executor()
        .timer(Duration::from_millis(300))
        .await;
    let asks = cx.update(|cx| user.view.read(cx).dialog.is_some());
    ensure!(!asks, "the question about the first repo is gone");
    user.does(cx, |view, _, cx| view.confirm(cx))?;
    user.picture("13_no_commits", cx)?;
    ensure!(fs::read_to_string(other.join("list.rs"))? == "keep me\n");
    ensure!(fs::read_to_string(repo.join("list.rs"))? == "changed\n");

    cx.update(|cx| {
        user.window
            .update(cx, |_, window, _| window.remove_window())
            .context("closing the window")
    })
}
