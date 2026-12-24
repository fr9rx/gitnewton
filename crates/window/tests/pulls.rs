//! Uses pull requests in the window the way a user would: find one, read it, comment, review,
//! merge. This program plays `gh` itself, so nothing here talks to GitHub. Pictures are saved
//! to `target/images/`.
//!
//! `cargo test --release --test pulls`
//!
//! With `GITNEWTON_LOOK=<folder>` and `GITNEWTON_PULL=<number>` it only draws a real pull
//! request of that repo, and changes nothing.

#[path = "../../core/tests/fake_gh/mod.rs"]
mod fake_gh;

use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    process::{Command, exit},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Result, bail, ensure};
use gitnewton::{
    field::Field,
    pulls::{Ask, FilesState, Pick, Pulls, PullsEvent, Tab, Writing},
    workspace::{Options, Source, Workspace},
};
use gitnewton_core::{
    diff::{Line, LineKind},
    pulls::{Event, File, Filter, Side, Spot, State, Verdict, Way},
};
use gpui::{
    AnyWindowHandle, App, AsyncApp, Bounds, Context, Entity, EntityInputHandler as _, Keystroke,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, QuitMode, Window,
    WindowBounds, WindowOptions, point, prelude::*, px, size,
};

fn main() {
    fake_gh::answer_if_asked();
    let folder = std::env::temp_dir().join(format!("gitnewton-pulls-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let real = std::env::var_os("GITNEWTON_LOOK");
    if real.is_none() {
        let config = folder.join("config");
        fs::write(
            &config,
            "[user]\nname = Tester\nemail = tester@example.com\n[init]\ndefaultBranch = main\n",
        )
        .unwrap();
        // SAFETY: nothing else runs yet. Keeps the user's own Git settings out of the test.
        unsafe {
            std::env::set_var("GIT_CONFIG_GLOBAL", &config);
            std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
        }
        let github = folder.join("github");
        fs::create_dir_all(&github).unwrap();
        fake_gh::start(&github);
    }

    let passed = Rc::new(Cell::new(false));
    let result = passed.clone();
    let place = folder.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        cx.set_quit_mode(QuitMode::Explicit);
        gitnewton::init(cx).unwrap();
        cx.spawn(async move |cx| {
            let (name, answer) = match real {
                Some(folder) => ("look", look(folder.into(), cx).await),
                None => ("pull_requests", pull_requests(&place, cx).await),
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
    async fn opens(folder: PathBuf, cx: &mut AsyncApp) -> Result<Self> {
        let options = Options {
            source: Source::Folder(Some(folder)),
            bench: None,
            intro: false,
            recent_file: None,
            sound_file: None,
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
        let user = Self {
            window: window.into(),
            view: cx.update(|cx| window.entity(cx))?,
        };
        user.picture("start", cx)?;
        for _ in 0..500 {
            if cx.update(|cx| user.view.read(cx).open.is_some()) {
                return Ok(user);
            }
            wait(20, cx).await;
        }
        bail!("the repo did not open")
    }

    fn pulls(&self, cx: &mut AsyncApp) -> Entity<Pulls> {
        cx.update(|cx| self.view.read(cx).pulls.clone())
            .expect("the repo has a remote")
    }

    fn does(
        &self,
        cx: &mut AsyncApp,
        what: impl FnOnce(&mut Pulls, &mut Window, &mut Context<Pulls>),
    ) -> Result<()> {
        let pulls = self.pulls(cx);
        cx.update(|cx| {
            self.window.update(cx, |_, window, cx| {
                pulls.update(cx, |pulls, cx| what(pulls, window, cx));
            })
        })
    }

    /// Waits until something is true and nothing runs, and no longer than ten seconds.
    async fn sees(
        &self,
        cx: &mut AsyncApp,
        what: &str,
        is_true: impl Fn(&Pulls) -> bool,
    ) -> Result<()> {
        let pulls = self.pulls(cx);
        for _ in 0..500 {
            if cx.update(|cx| {
                let pulls = pulls.read(cx);
                pulls.busy.is_none() && is_true(pulls)
            }) {
                return Ok(());
            }
            wait(20, cx).await;
        }
        let says = cx.update(|cx| {
            let pulls = pulls.read(cx);
            let notice = pulls.notice.as_ref().map(|notice| notice.text.clone());
            (notice, pulls.failed.clone(), pulls.pull_failed.clone())
        });
        bail!("waited for: {what}. The window says: {says:?}")
    }

    fn types(
        &self,
        text: &str,
        field: impl Fn(&Pulls) -> &Entity<Field>,
        cx: &mut AsyncApp,
    ) -> Result<()> {
        self.does(cx, |pulls, window, cx| {
            let field = field(pulls).clone();
            field.update(cx, |field, cx| {
                field.replace_text_in_range(None, text, window, cx);
            });
        })
    }

    fn presses(&self, key: &'static str, cx: &mut AsyncApp) -> Result<()> {
        let key = Keystroke::parse(key)?;
        cx.update(|cx| {
            self.window.update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
                window.dispatch_keystroke(key, cx);
            })
        })
    }

    fn clicks(&self, x: f32, y: f32, cx: &mut AsyncApp) -> Result<()> {
        cx.update(|cx| {
            self.window.update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
                let position = point(px(x), px(y));
                let button = MouseButton::Left;
                let moved = MouseMoveEvent {
                    position,
                    ..Default::default()
                };
                window.dispatch_event(PlatformInput::MouseMove(moved), cx);
                window.draw(cx).clear(cx);
                let press = MouseDownEvent {
                    button,
                    position,
                    click_count: 1,
                    ..Default::default()
                };
                window.dispatch_event(PlatformInput::MouseDown(press), cx);
                let release = MouseUpEvent {
                    button,
                    position,
                    click_count: 1,
                    ..Default::default()
                };
                window.dispatch_event(PlatformInput::MouseUp(release), cx);
            })
        })
    }

    /// Lets animations finish and saves a picture.
    fn picture(&self, name: &str, cx: &mut AsyncApp) -> Result<()> {
        let view = self.view.clone();
        cx.update(|cx| {
            self.window.update(cx, |_, window, cx| {
                window.draw(cx).clear(cx);
                view.update(cx, |view, _| {
                    for _ in 0..150 {
                        view.tick(1.0 / 60.0, [1400.0, 860.0]);
                    }
                });
                window.refresh();
                window.draw(cx).clear(cx);
                let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/images");
                fs::create_dir_all(&folder)?;
                window
                    .render_to_image()?
                    .save(folder.join(format!("pulls_{name}.png")))?;
                anyhow::Ok(())
            })
        })?
    }
}

async fn wait(milliseconds: u64, cx: &mut AsyncApp) {
    cx.background_executor()
        .timer(Duration::from_millis(milliseconds))
        .await;
}

fn git(folder: &Path, args: &[&str]) -> Result<()> {
    let output = Command::new("git")
        .args(args)
        .current_dir(folder)
        .output()?;
    let error = String::from_utf8_lossy(&output.stderr);
    ensure!(output.status.success(), "git {args:?}: {error}");
    Ok(())
}

/// Only looks at a real repo.
async fn look(folder: PathBuf, cx: &mut AsyncApp) -> Result<()> {
    let user = User::opens(folder, cx).await?;
    let started = Instant::now();
    cx.update(|cx| user.view.update(cx, |view, cx| view.open_pulls(cx)));
    user.sees(cx, "the list", |pulls| !pulls.page.pulls.is_empty())
        .await?;
    println!("the list took {:?}", started.elapsed());
    user.picture("look_list", cx)?;
    let number = std::env::var("GITNEWTON_PULL")?.parse()?;
    let started = Instant::now();
    user.does(cx, |pulls, _, cx| pulls.open_pull(number, cx))?;
    user.sees(cx, "it", |pulls| pulls.pull.is_some()).await?;
    println!("the pull request took {:?}", started.elapsed());
    user.picture("look_talk", cx)?;
    user.sees(cx, "its files", |pulls| {
        matches!(pulls.files, FilesState::Ready(_))
    })
    .await?;
    println!("with its files {:?}", started.elapsed());
    for (tab, name) in [
        (Tab::Files, "look_files"),
        (Tab::Commits, "look_commits"),
        (Tab::Checks, "look_checks"),
    ] {
        user.does(cx, |pulls, _, cx| pulls.show_tab(tab, cx))?;
        user.picture(name, cx)?;
    }
    Ok(())
}

async fn pull_requests(place: &Path, cx: &mut AsyncApp) -> Result<()> {
    let repo = place.join("notes-app");
    fs::create_dir_all(&repo)?;
    git(&repo, &["init", "--quiet"])?;
    fs::write(repo.join("main.rs"), "fn main() {}\n")?;
    git(&repo, &["add", "--all"])?;
    git(&repo, &["commit", "--quiet", "--message", "Start"])?;

    // Without a remote the tab is there, and says why it is empty.
    let user = User::opens(repo.clone(), cx).await?;
    user.clicks(160.0, 52.0, cx)?;
    let shown = cx.update(|cx| {
        let view = user.view.read(cx);
        view.shows_pulls() && view.pulls.is_none()
    });
    ensure!(shown, "the tab opens without a remote");
    user.picture("0_no_remote", cx)?;
    cx.update(|cx| {
        user.window
            .update(cx, |_, window, _| window.remove_window())
    })?;

    let remote = place.join("remote.git");
    fs::create_dir_all(&remote)?;
    git(&remote, &["init", "--quiet", "--bare"])?;
    let url = remote.display().to_string();
    git(&repo, &["remote", "add", "origin", &url])?;

    let user = User::opens(repo.clone(), cx).await?;
    user.sees(cx, "the number of open ones", |pulls| {
        pulls.open_count == Some(3)
    })
    .await?;
    let named = cx.update(|cx| {
        let pulls = user.view.read(cx).pulls.clone();
        pulls.and_then(|pulls| pulls.read(cx).of_branch("export"))
    });
    ensure!(
        named.as_deref() == Some("Pull request #5: Export notes as PDF"),
        "the hover box names it: {named:?}"
    );

    // The tab opens the list, and only the other tab leaves it.
    let shows = |cx: &mut AsyncApp| cx.update(|cx| user.view.read(cx).shows_pulls());
    ensure!(!shows(cx), "the tree comes first");
    user.clicks(160.0, 52.0, cx)?;
    ensure!(shows(cx), "a click on the tab");
    user.presses("escape", cx)?;
    ensure!(shows(cx), "escape stays on the tab");
    user.clicks(50.0, 52.0, cx)?;
    ensure!(!shows(cx), "a click on the tree's tab");
    user.clicks(160.0, 52.0, cx)?;
    user.picture("1_list", cx)?;

    // Merged, closed and all.
    for (filter, count) in [(Filter::Merged, 1), (Filter::Closed, 1), (Filter::All, 5)] {
        user.does(cx, |pulls, _, cx| pulls.set_filter(filter, cx))?;
        user.sees(cx, "another list", |pulls| {
            !pulls.listing && pulls.page.pulls.len() == count
        })
        .await?;
    }
    user.picture("2_all", cx)?;
    user.does(cx, |pulls, _, cx| pulls.set_filter(Filter::Open, cx))?;
    user.sees(cx, "the open ones", |pulls| pulls.page.pulls.len() == 3)
        .await?;

    // Read one.
    user.does(cx, |pulls, _, cx| pulls.open_pull(5, cx))?;
    user.sees(cx, "the pull request and its files", |pulls| {
        pulls.pull.is_some() && matches!(pulls.files, FilesState::Ready(_))
    })
    .await?;
    user.picture("3_talk", cx)?;

    // Comment, change the comment, delete it.
    user.types("Looks *good* to me", |pulls| &pulls.comment, cx)?;
    user.does(cx, |pulls, _, cx| pulls.send_comment(cx))?;
    let is_there = |pulls: &Pulls, text: &str| {
        pulls.pull.as_ref().is_some_and(|pull| {
            let mut events = pull.events.iter();
            events.any(|event| matches!(event, Event::Comment(c) if c.body == text))
        })
    };
    user.sees(cx, "the comment", |pulls| {
        is_there(pulls, "Looks *good* to me")
    })
    .await?;
    let cleared = |pulls: &Pulls, cx: &App| pulls.comment.read(cx).text().is_empty();
    let pulls = user.pulls(cx);
    ensure!(cx.update(|cx| cleared(pulls.read(cx), cx)), "it is sent");
    user.does(cx, |pulls, window, cx| {
        let pull = pulls.pull.clone().expect("opened above");
        let mine = pull.events.iter().find_map(|event| match event {
            Event::Comment(c) if c.body.starts_with("Looks") => Some(c.clone()),
            _ => None,
        });
        pulls.write(Writing::Edit(mine.expect("sent above")), window, cx);
    })?;
    user.types("!", |pulls| &pulls.editor, cx)?;
    user.does(cx, |pulls, _, cx| pulls.send_writing(false, cx))?;
    user.sees(cx, "the change", |pulls| {
        is_there(pulls, "Looks *good* to me!") && pulls.writing.is_none()
    })
    .await?;

    // Comment on a line, now and with a review.
    user.does(cx, |pulls, _, cx| pulls.show_tab(Tab::Files, cx))?;
    user.picture("4_files", cx)?;
    let spots = cx.update(|cx| {
        let FilesState::Ready(files) = &pulls.read(cx).files else {
            return Vec::new();
        };
        let file = &files[0];
        let lines = file
            .lines
            .iter()
            .filter(|line| line.kind == LineKind::Added);
        lines
            .filter_map(|line| Spot::of(&file.path, line))
            .take(2)
            .collect()
    });
    ensure!(spots.len() == 2 && spots.iter().all(|spot| spot.side == Side::New));
    let (now, later) = (spots[0].clone(), spots[1].clone());
    let threads = cx.update(|cx| pulls.read(cx).pull.as_ref().map_or(0, |p| p.threads.len()));
    user.does(cx, |pulls, window, cx| {
        pulls.write(Writing::Line(now), window, cx);
    })?;
    user.presses("o", cx)?;
    user.presses("k", cx)?;
    let typed = cx.update(|cx| pulls.read(cx).editor.read(cx).text().to_owned());
    ensure!(typed == "ok", "the keyboard goes to the editor: {typed:?}");
    user.picture("5_line_comment", cx)?;
    // Text is not thrown away by going somewhere else.
    user.does(cx, |pulls, _, cx| pulls.back_to_list(cx))?;
    ensure!(cx.update(|cx| pulls.read(cx).number == Some(5)));
    user.does(cx, |pulls, _, cx| pulls.send_writing(false, cx))?;
    user.sees(cx, "one more thread", |pulls| {
        let pull = pulls.pull.as_ref();
        pull.is_some_and(|pull| pull.threads.len() == threads + 1)
    })
    .await?;
    user.does(cx, |pulls, window, cx| {
        pulls.write(Writing::Line(later), window, cx);
    })?;
    user.types("Why two?", |pulls| &pulls.editor, cx)?;
    user.does(cx, |pulls, _, cx| pulls.send_writing(true, cx))?;
    ensure!(cx.update(|cx| {
        pulls
            .read(cx)
            .my_drafts()
            .is_some_and(|d| d.list.len() == 1)
    }));
    user.picture("6_waiting_comment", cx)?;

    // Going away and back keeps what is not sent.
    user.types("half a thought", |pulls| &pulls.comment, cx)?;
    user.does(cx, |pulls, _, cx| pulls.open_pull(3, cx))?;
    user.sees(cx, "the one with conflicts", |pulls| pulls.pull.is_some())
        .await?;
    ensure!(cx.update(|cx| cleared(pulls.read(cx), cx)));
    user.picture("7_conflicts", cx)?;
    user.does(cx, |pulls, _, cx| pulls.open_pull(5, cx))?;
    user.sees(cx, "the first one", |pulls| pulls.pull.is_some())
        .await?;
    let kept = cx.update(|cx| pulls.read(cx).comment.read(cx).text().to_owned());
    ensure!(kept == "half a thought", "{kept:?}");
    user.does(cx, |pulls, _, cx| {
        pulls.comment.update(cx, |field, cx| field.clear(cx));
        pulls.ask_review(Verdict::Approve, cx);
    })?;
    user.types("Nice work", |pulls| &pulls.body, cx)?;
    user.picture("8_review", cx)?;
    user.does(cx, |pulls, _, cx| pulls.confirm(cx))?;
    user.sees(cx, "the approval", |pulls| {
        pulls.ask.is_none()
            && pulls.my_drafts().is_none()
            && pulls.pull.as_ref().is_some_and(|pull| {
                pull.threads.len() == threads + 2
                    && pull.events.iter().any(|event| {
                        matches!(event, Event::Review { verdict: Verdict::Approve, body, .. }
                            if body == "Nice work")
                    })
            })
    })
    .await?;

    // Somebody pushes while a comment on a line is being written. What the user sees stays,
    // and the comment goes to that version.
    let seen = cx.update(|cx| pulls.read(cx).pull.as_ref().map(|p| p.head_commit.clone()));
    let github = place.join("github");
    user.does(cx, |pulls, window, cx| {
        let spot = Spot {
            path: "src/export.rs".into(),
            side: Side::New,
            line: 10,
        };
        pulls.show_tab(Tab::Files, cx);
        pulls.write(Writing::Line(spot), window, cx);
    })?;
    user.types("On line 10", |pulls| &pulls.editor, cx)?;
    ensure!(
        !cx.update(|cx| user.view.update(cx, |view, cx| view.may_close(cx))),
        "closing the window asks first"
    );
    user.picture("8b_quit", cx)?;
    cx.update(|cx| {
        user.window.update(cx, |_, window, cx| {
            user.view
                .update(cx, |view, cx| view.close_dialog(window, cx));
        })
    })?;
    fake_gh::push_to(&github, 5);
    user.does(cx, |pulls, _, cx| pulls.refresh(false, cx))?;
    user.sees(cx, "a new version is told", |pulls| pulls.newer.is_some())
        .await?;
    let shown = cx.update(|cx| pulls.read(cx).pull.as_ref().map(|p| p.head_commit.clone()));
    ensure!(shown == seen, "the old one stays while writing");
    user.picture("8c_new_version", cx)?;
    user.does(cx, |pulls, _, cx| {
        pulls.show_newer(cx);
        assert!(pulls.newer.is_some(), "text comes first");
        pulls.send_writing(true, cx);
    })?;
    user.does(cx, |pulls, _, cx| pulls.show_newer(cx))?;
    user.sees(cx, "the new files", |pulls| {
        pulls.newer.is_none()
            && matches!(&pulls.files, FilesState::Ready(files) if files[0].lines.len() == 61)
    })
    .await?;
    user.does(cx, |pulls, _, cx| pulls.go_to_row(0, cx))?;
    user.picture("8d_old_draft", cx)?;
    user.does(cx, |pulls, _, cx| {
        pulls.ask_review(Verdict::Comment, cx);
        pulls.body.update(cx, |f, cx| f.set_text("One more", cx));
        // Escape closes the question, and keeps what was typed.
        assert!(pulls.step_back(cx) && pulls.ask.is_none());
        pulls.ask_review(Verdict::Comment, cx);
        assert_eq!(pulls.body.read(cx).text(), "One more");
        pulls.confirm(cx);
    })?;
    user.sees(cx, "the review", |pulls| {
        pulls.ask.is_none() && pulls.my_drafts().is_none()
    })
    .await?;
    let calls = fake_gh::calls(&github);
    let last = calls.iter().rfind(|call| call.contains("/reviews"));
    ensure!(
        last.is_some_and(|call| call.contains(seen.as_deref().unwrap_or("?"))),
        "it names the version it was written on: {last:?}"
    );
    ensure!(
        cx.update(|cx| user.view.update(cx, |view, cx| view.may_close(cx))),
        "nothing is unsent"
    );

    // Answer a thread and resolve it.
    user.does(cx, |pulls, window, cx| {
        let thread = pulls.pull.as_ref().expect("open").threads[0].id.clone();
        pulls.write(Writing::Reply(thread), window, cx);
    })?;
    user.types("Done", |pulls| &pulls.editor, cx)?;
    user.does(cx, |pulls, _, cx| pulls.send_writing(false, cx))?;
    user.sees(cx, "the answer", |pulls| {
        let pull = pulls.pull.as_ref().expect("open");
        let last = pull.threads[0].comments.last();
        last.is_some_and(|comment| comment.body == "Done")
    })
    .await?;
    user.does(cx, |pulls, _, cx| {
        let thread = pulls.pull.as_ref().expect("open").threads[0].clone();
        pulls.resolve(&thread, cx);
    })?;
    user.sees(cx, "it is resolved", |pulls| {
        pulls.pull.as_ref().expect("open").threads[0].resolved
    })
    .await?;

    // Labels, the title, closing and opening again.
    user.does(cx, |pulls, _, cx| pulls.ask_pick(Pick::Labels, cx))?;
    user.sees(cx, "the labels", |pulls| pulls.choices.is_some())
        .await?;
    user.picture("9_labels", cx)?;
    let label = |pulls: &Pulls| pulls.pull.as_ref().expect("open").summary.labels.len();
    let before = cx.update(|cx| label(pulls.read(cx)));
    user.does(cx, |pulls, _, cx| {
        let name = pulls.pull.as_ref().expect("open").summary.labels[0]
            .name
            .clone();
        pulls.toggle(Pick::Labels, name, false, cx);
    })?;
    user.sees(cx, "one label less", |pulls| label(pulls) == before - 1)
        .await?;
    user.presses("escape", cx)?;
    ensure!(cx.update(|cx| pulls.read(cx).ask.is_none()), "escape");
    user.does(cx, |pulls, _, cx| {
        pulls.ask_edit(cx);
        let title = pulls.title.clone();
        title.update(cx, |field, cx| field.set_text("Export as PDF", cx));
        pulls.confirm(cx);
    })?;
    user.sees(cx, "the new title", |pulls| {
        pulls.pull.as_ref().expect("open").summary.title == "Export as PDF"
    })
    .await?;
    let state = |pulls: &Pulls| pulls.pull.as_ref().expect("open").summary.state;
    user.does(cx, |pulls, _, cx| {
        pulls.show_ask(Some(Ask::Close), cx);
        pulls.confirm(cx);
    })?;
    user.sees(cx, "it is closed", |pulls| state(pulls) == State::Closed)
        .await?;
    user.does(cx, |pulls, _, cx| pulls.reopen(cx))?;
    user.sees(cx, "it is open", |pulls| state(pulls) == State::Open)
        .await?;

    // Merge it. Asking alone changes nothing.
    user.does(cx, |pulls, _, cx| pulls.ask_merge(Way::Squash, false, cx))?;
    let title = cx.update(|cx| pulls.read(cx).title.read(cx).text().to_owned());
    ensure!(title == "Export as PDF (#5)", "{title:?}");
    user.picture("10_merge", cx)?;
    ensure!(cx.update(|cx| state(pulls.read(cx)) == State::Open));
    user.does(cx, |pulls, _, cx| pulls.confirm(cx))?;
    user.sees(cx, "it is merged", |pulls| {
        state(pulls) == State::Merged && pulls.ask.is_none()
    })
    .await?;
    user.does(cx, |pulls, _, cx| pulls.show_tab(Tab::Talk, cx))?;
    user.picture("11_merged", cx)?;
    user.does(cx, |pulls, _, cx| {
        pulls.show_ask(Some(Ask::DeleteBranch), cx);
        pulls.confirm(cx);
    })?;
    user.sees(cx, "the branch is gone", |pulls| {
        !pulls.pull.as_ref().expect("open").head_exists
    })
    .await?;

    // GitHub's no is shown, and the question stays with its text.
    user.does(cx, |pulls, _, cx| pulls.open_pull(3, cx))?;
    user.sees(cx, "the one with conflicts", |pulls| pulls.pull.is_some())
        .await?;
    user.does(cx, |pulls, _, cx| {
        pulls.ask_merge(Way::Merge, false, cx);
        pulls.confirm(cx);
    })?;
    user.sees(cx, "GitHub's error", |pulls| {
        pulls.ask.is_some() && pulls.notice.as_ref().is_some_and(|notice| notice.error)
    })
    .await?;
    user.picture("12_refused", cx)?;
    user.does(cx, |pulls, _, cx| pulls.show_ask(None, cx))?;

    // A new one, from a branch that is only on this PC: it is pushed from the question.
    git(&repo, &["switch", "--quiet", "--create", "sync-notes"])?;
    git(
        &repo,
        &["commit", "--quiet", "--allow-empty", "--message", "Sync"],
    )?;
    let is_on_it = |view: &Workspace| {
        let current = view.current();
        view.busy.is_none() && current.is_some_and(|branch| branch.name == "sync-notes")
    };
    cx.update(|cx| user.view.update(cx, |view, cx| view.refresh(cx)));
    for _ in 0..500 {
        if cx.update(|cx| is_on_it(user.view.read(cx))) {
            break;
        }
        wait(20, cx).await;
    }
    ensure!(cx.update(|cx| is_on_it(user.view.read(cx))), "the branch");
    user.does(cx, |_, _, cx| cx.emit(PullsEvent::WantsNew))?;
    user.sees(cx, "the offer to push", |pulls| pulls.to_push().is_some())
        .await?;
    ensure!(cx.update(|cx| pulls.read(cx).cannot_confirm(cx).is_some()));
    user.picture("13_push_first", cx)?;
    user.does(cx, |_, _, cx| {
        cx.emit(PullsEvent::WantsPush("sync-notes".into()));
    })?;
    user.sees(cx, "the pushed branch is picked", |pulls| {
        matches!(&pulls.ask, Some(Ask::New { head, .. }) if head == "sync-notes")
            && pulls.to_push().is_none()
    })
    .await?;
    git(&remote, &["rev-parse", "--verify", "sync-notes"])?;
    fake_gh::add_branch(&github, "sync-notes");
    user.picture("13_new", cx)?;
    user.does(cx, |pulls, _, cx| {
        assert_eq!(pulls.cannot_confirm(cx), None);
        pulls.confirm(cx);
    })?;
    user.sees(cx, "the new one", |pulls| {
        let pull = pulls.pull.as_ref();
        pull.is_some_and(|pull| pull.summary.title == "Sync notes")
    })
    .await?;

    scrolls_fast(&user, cx)?;

    // With nothing open, the old ones show at once. One of them still has its changes.
    fake_gh::close_all(&github);
    let user = User::opens(repo, cx).await?;
    user.sees(cx, "the old ones", |pulls| {
        pulls.filter == Filter::All && !pulls.listing && pulls.page.pulls.len() == 6
    })
    .await?;
    user.clicks(160.0, 52.0, cx)?;
    user.picture("15_old_ones", cx)?;
    user.does(cx, |pulls, _, cx| pulls.open_pull(5, cx))?;
    user.sees(cx, "the files of a merged one", |pulls| {
        let pull = pulls.pull.as_ref();
        pull.is_some_and(|pull| pull.summary.state == State::Merged)
            && matches!(&pulls.files, FilesState::Ready(files) if !files.is_empty())
    })
    .await?;
    user.does(cx, |pulls, _, cx| pulls.show_tab(Tab::Files, cx))?;
    user.picture("16_old_files", cx)
}

/// A diff of 10,000 lines must not take longer to draw than a frame lasts.
fn scrolls_fast(user: &User, cx: &mut AsyncApp) -> Result<()> {
    let lines = |file: usize| {
        (1..=1000).map(move |number| Line {
            number,
            kind: if number % 7 == 0 {
                LineKind::Added
            } else {
                LineKind::Same
            },
            text: format!("    let value_{number} = read(file_{file}, {number})?;").into(),
        })
    };
    let files = (0..10).map(|file| File {
        path: format!("src/file_{file}.rs"),
        old_path: None,
        added: 142,
        removed: 0,
        lines: lines(file).collect(),
    });
    let files = Arc::new(files.collect::<Vec<_>>());
    user.does(cx, |pulls, _, cx| {
        pulls.show_files(files, cx);
        pulls.show_tab(Tab::Files, cx);
    })?;
    user.picture("14_long", cx)?;
    let mut times = Vec::new();
    for step in 0..240 {
        user.does(cx, |pulls, _, cx| pulls.go_to_row(step * 41, cx))?;
        let started = Instant::now();
        cx.update(|cx| self::draw(user, cx))?;
        times.push(started.elapsed());
    }
    times.sort();
    let (middle, slow) = (times[times.len() / 2], times[times.len() * 95 / 100]);
    println!("a frame of a 10,000-line pull request: {middle:?}, 95% under {slow:?}");
    ensure!(slow < Duration::from_millis(16), "too slow for 60 fps");
    Ok(())
}

fn draw(user: &User, cx: &mut App) -> Result<()> {
    user.window.update(cx, |_, window, cx| {
        window.refresh();
        window.draw(cx).clear(cx);
    })
}
