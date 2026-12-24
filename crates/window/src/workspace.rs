//! The window: what it knows, and what happens when something is pressed.
//!
//! How it looks is in `show`, `panels` and `dialogs`. Git runs on background threads
//! only; results come back here.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use gitnewton_core::{
    act::{DeleteBranch, Destination, Discard, DropStaged, ForcePush, Step, Where, lost_lines},
    diff::Line,
    git::{Cancel, Error, Problem, Result},
    layout::{Listed, layout},
    read::{Change, Kind, Local, Repo, Snapshot},
    recent, sample,
    tree::{FileChange, Tree},
};
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, KeyDownEvent, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PathPromptOptions, ScrollEvent, Subscription,
    UniformListScrollHandle, Window, point, px,
};

use crate::{
    bench::{Bench, Scene},
    field::{Field, FieldEvent},
    intro::Intro,
    motion::{Click, LEFT, Motion, Target},
    parts::DIFF_LINE,
    pulls::{Pulls, PullsEvent, Unpushed},
    sound,
    tree_view::{Names, TreePicture},
};

/// Commits that are loaded at first, and again each time the view nears the oldest one.
const PAGE: usize = 1_500;
const PANEL_WIDTH: f64 = 560.0;

pub enum Source {
    /// Made-up data, for tests and measurements.
    Sample { tree: Tree, diff_lines: usize },
    /// A folder to open, or none to start with the welcome screen.
    Folder(Option<PathBuf>),
}

pub struct Options {
    pub source: Source,
    pub bench: Option<Bench>,
    /// Start with the opening screen.
    pub intro: bool,
    /// Where the recent repos are kept. None keeps nothing.
    pub recent_file: Option<PathBuf>,
    /// Where the choice to have sound is kept. None is silent, without a button for it.
    pub sound_file: Option<PathBuf>,
}

/// A hit on the cradle that waits until the tree shows what Git did.
struct Hit {
    /// The branch that was pushed, or none for a new commit.
    pushed: Option<String>,
    goes_through: bool,
}

/// An open repo and its latest state.
pub struct Open {
    pub repo: Repo,
    pub snapshot: Arc<Snapshot>,
    pub branches: Arc<Vec<Listed>>,
    /// How many commits to load.
    most: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    /// A commit's changes.
    Commit,
    /// The changes that are not committed.
    Changes,
    /// Pull requests on GitHub.
    Pulls,
}

/// What the diff at the bottom of the panel shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    Nothing,
    CommitFile { id: String, file: FileChange },
    Change { change: Change, staged: bool },
}

pub enum DiffState {
    Loading,
    Ready(Arc<Vec<Line>>),
    Failed(String),
}

pub enum Dialog {
    /// Choose a repo.
    Repos,
    /// What can be done with a branch.
    Branch(Listed),
    /// A name for a new branch, which starts at a commit or at the current one.
    NewBranch {
        at: Option<(String, String)>,
    },
    /// With the lines that would be lost.
    Discard(Discard, Arc<Vec<Line>>),
    DropStaged(DropStaged, Arc<Vec<Line>>),
    /// The branch follows one with another name. Which one is meant?
    PushWhere {
        branch: Local,
        own_name: Destination,
        followed: Destination,
    },
    Delete(DeleteBranch),
    ForcePush(ForcePush),
    /// The window should close, but there are comments that are not sent.
    Quit,
}

pub struct Notice {
    pub text: String,
    pub error: bool,
}

/// Something that is running and can be stopped.
pub struct Busy {
    pub what: String,
    pub cancel: Option<Cancel>,
}

/// The number and kind of the last thing that was started, so late answers are ignored.
#[derive(Default)]
pub(crate) struct Latest {
    pub(crate) number: u64,
    cancel: Cancel,
}

impl Latest {
    /// Stops what was running and returns the number and the stop button of the next one.
    pub(crate) fn next(&mut self) -> (u64, Cancel) {
        self.cancel.cancel();
        self.number += 1;
        self.cancel = Cancel::default();
        (self.number, self.cancel.clone())
    }
}

pub struct Workspace {
    pub motion: Motion,
    pub(crate) picture: Arc<TreePicture>,
    /// Where the branch names were in the last frame.
    pub(crate) names: Names,
    pub(crate) text_zoom: f64,
    last_frame: Option<Instant>,
    /// Set while a next frame is on its way.
    animating: bool,

    pub open: Option<Open>,
    /// The first read of a repo is still going on.
    pub loading: bool,
    /// Why the repo could not be opened.
    pub failed: Option<String>,
    pub(crate) recent: Vec<PathBuf>,
    recent_file: Option<PathBuf>,
    reading: Latest,
    /// Older commits are on their way.
    loading_older: bool,
    /// The last read failed, so older commits have to wait for one that works.
    read_failed: bool,

    /// What the side panel shows. Stays set while it slides out.
    pub panel: Option<Panel>,
    pub panel_open: bool,
    /// 0 to 1: how far the panel has slid in.
    pub(crate) slid: f32,
    /// Give the panel most of the window.
    pub wide: bool,
    /// The commit in the panel, by id, because positions change.
    pub commit: Option<String>,
    /// Whole messages of commits, by id.
    pub(crate) messages: HashMap<String, String>,
    pub(crate) files: HashMap<String, Arc<Vec<FileChange>>>,
    counting: Latest,
    counted: Option<String>,
    pub shown: Shown,
    pub diff: DiffState,
    pub(crate) diff_scroll: UniformListScrollHandle,
    diffing: Latest,

    pub dialog: Option<Dialog>,
    /// Counts the questions, so late answers are ignored.
    asked: u64,
    pub notice: Option<Notice>,
    pub busy: Option<Busy>,
    /// The branch that is being pushed.
    pushing: Option<String>,
    hit: Option<Hit>,
    sound_file: Option<PathBuf>,
    pub sound_on: bool,
    pub message: Option<Entity<Field>>,
    pub name: Option<Entity<Field>>,
    /// The pull requests of the open repo. None when it has no remote.
    pub pulls: Option<Entity<Pulls>>,
    /// The ones of every repo that was open, so comments that are not sent yet stay.
    all_pulls: HashMap<PathBuf, (Entity<Pulls>, Subscription)>,

    bench: Option<Bench>,
    /// The opening screen, until it is over.
    pub(crate) intro: Option<Intro>,
    pub(crate) focus: Option<FocusHandle>,
    subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(options: Options, calm: bool) -> Self {
        let (tree, lines, folder) = match options.source {
            Source::Sample { tree, diff_lines } => (tree, sample::diff(diff_lines), None),
            Source::Folder(folder) => (Tree::default(), Vec::new(), Some(folder)),
        };
        let tree = Arc::new(tree);
        let mut motion = Motion::new(tree.clone());
        motion.calm = calm;
        let shows_diff = options
            .bench
            .as_ref()
            .is_some_and(|bench| bench.scene == Scene::Diff);
        let recent = options.recent_file.as_deref().map(recent::load);
        let mut this = Self {
            motion,
            picture: Arc::new(TreePicture::new(&tree)),
            names: Names::default(),
            text_zoom: 1.0,
            last_frame: None,
            animating: false,
            open: None,
            loading: false,
            failed: None,
            recent: recent.unwrap_or_default(),
            recent_file: options.recent_file,
            reading: Latest::default(),
            loading_older: false,
            read_failed: false,
            panel: None,
            panel_open: false,
            slid: 0.0,
            wide: shows_diff,
            commit: None,
            messages: HashMap::new(),
            files: HashMap::new(),
            counting: Latest::default(),
            counted: None,
            shown: Shown::Nothing,
            diff: DiffState::Ready(Arc::new(lines)),
            diff_scroll: UniformListScrollHandle::new(),
            diffing: Latest::default(),
            dialog: None,
            asked: 0,
            notice: None,
            busy: None,
            pushing: None,
            hit: None,
            sound_on: options.sound_file.as_deref().is_some_and(sound::is_on),
            sound_file: options.sound_file,
            message: None,
            name: None,
            pulls: None,
            all_pulls: HashMap::new(),
            bench: options.bench,
            intro: options.intro.then(|| Intro::new(calm)),
            focus: None,
            subscriptions: Vec::new(),
        };
        if let Some(folder) = folder {
            // Opened with the first frame, when there is a window to answer to.
            this.recent.retain(|other| Some(other) != folder.as_ref());
            if let Some(folder) = folder {
                this.recent.insert(0, folder);
                this.loading = true;
            }
        }
        if shows_diff {
            this.open_commit_at(tree.commits.len() - 1);
        }
        this
    }

    /// Whether this is made-up data without a repo behind it.
    pub fn is_sample(&self) -> bool {
        self.open.is_none() && !self.motion.tree.commits.is_empty()
    }

    /// Things that need the window. Runs before the first frame.
    pub(crate) fn set_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.focus = Some(focus);

        let view = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            let may_close = view.update(cx, |this, cx| this.may_close(cx));
            may_close.unwrap_or(true)
        });

        let message = cx.new(|cx| Field::new("What did you change?", 3, cx));
        let name = cx.new(|cx| Field::new("Name of the branch", 1, cx));
        self.subscriptions = vec![
            cx.subscribe(&message, |this, _, event, cx| {
                match event {
                    FieldEvent::Submitted => this.commit_staged(cx),
                    FieldEvent::Changed => cx.notify(),
                };
            }),
            cx.subscribe(&name, |this, _, event, cx| {
                match event {
                    FieldEvent::Submitted => this.create_branch(cx),
                    FieldEvent::Changed => cx.notify(),
                };
            }),
            // Files may have changed while the user was in another program.
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() && !this.loading {
                    this.refresh(cx);
                    this.refresh_pulls(true, cx);
                }
            }),
        ];
        self.message = Some(message);
        self.name = Some(name);
        if self.loading
            && let Some(folder) = self.recent.first().cloned()
        {
            self.open_folder(folder, cx);
        }
    }

    // ---- opening and reading

    pub fn open_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            self.say_busy(cx);
            return;
        }
        self.show_dialog(None);
        self.notice = None;
        self.failed = None;
        self.loading = true;
        // The other repo opens on the tab the user is on.
        self.close_panel();
        let (number, cancel) = self.reading.next();
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            let repo = Repo::open(&folder)?;
            let state = read(&repo, PAGE, &cancel)?;
            Ok((repo, state))
        });
        cx.spawn(async move |this, cx| {
            let answer: Result<_> = work.await;
            this.update(cx, |this, cx| {
                if this.reading.number != number {
                    return;
                }
                this.loading = false;
                this.loading_older = false;
                match answer {
                    Ok((repo, state)) => {
                        this.remember(repo.folder());
                        // A question that is still open is about the other repo.
                        this.show_dialog(None);
                        this.read_failed = false;
                        this.shown = Shown::Nothing;
                        this.commit = None;
                        this.panel = this.panel.filter(|_| this.shows_pulls());
                        this.messages.clear();
                        this.files.clear();
                        this.hit = None;
                        this.open = Some(Open {
                            repo,
                            snapshot: state.snapshot,
                            branches: state.branches,
                            most: PAGE,
                        });
                        this.set_tree(state.tree, state.picture, false);
                        if let Some(message) = this.message.clone() {
                            message.update(cx, |field, cx| field.clear(cx));
                        }
                        this.connect_pulls(cx);
                    }
                    Err(error) => {
                        this.failed = Some(error.message.clone());
                        // The welcome screen shows that. With a repo open there is none.
                        if this.open.is_some() {
                            this.show_error(error, cx);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Whether the window can close now. Asks first when comments would be lost.
    pub fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        let mut all = self.all_pulls.values();
        let loses = all.any(|(pulls, _)| pulls.read(cx).has_unsent(cx));
        if loses {
            self.show_dialog(Some(Dialog::Quit));
            cx.notify();
        }
        !loses
    }

    // ---- pull requests

    /// Finds the pull requests of the repo that was just opened.
    fn connect_pulls(&mut self, cx: &mut Context<Self>) {
        self.pulls = None;
        let Some(open) = &self.open else { return };
        if open.snapshot.remotes.is_empty() {
            return;
        }
        let folder = open.repo.folder().to_owned();
        let (pulls, _) = self.all_pulls.entry(folder.clone()).or_insert_with(|| {
            let pulls = cx.new(|cx| Pulls::new(folder, cx));
            let listens = cx.subscribe(&pulls, |this, pulls, event, cx| {
                // The user may have opened another repo in the meantime.
                if this.pulls.as_ref() != Some(&pulls) {
                    return;
                }
                match event {
                    // So the tree shows it, too.
                    PullsEvent::Merged | PullsEvent::BranchDeleted if this.busy.is_none() => {
                        this.fetch(cx);
                    }
                    PullsEvent::Merged | PullsEvent::BranchDeleted => {}
                    PullsEvent::WantsNew => {
                        let head = this.current().map(|branch| branch.name.clone());
                        let unpushed = this.current().and_then(Unpushed::of);
                        pulls.update(cx, |pulls, cx| {
                            pulls.unpushed = unpushed;
                            pulls.ask_new(head, cx);
                        });
                    }
                    PullsEvent::WantsPush(name) => {
                        let refs = this.open.as_ref().map(|open| &open.snapshot.refs);
                        let mut locals = refs.into_iter().flat_map(|refs| &refs.locals);
                        if let Some(branch) = locals.find(|branch| branch.name == *name).cloned() {
                            this.push(branch, cx);
                        }
                    }
                }
            });
            (pulls, listens)
        });
        let pulls = pulls.clone();
        pulls.update(cx, |pulls, cx| pulls.refresh(false, cx));
        self.pulls = Some(pulls);
    }

    fn refresh_pulls(&mut self, only_stale: bool, cx: &mut Context<Self>) {
        if self.pulls.is_none() {
            // A remote may have been added since.
            self.connect_pulls(cx);
        } else if let Some(pulls) = &self.pulls {
            pulls.update(cx, |pulls, cx| pulls.refresh(only_stale, cx));
        }
    }

    /// Goes to the tab with the pull requests. It says why when there can't be any.
    pub fn open_pulls(&mut self, cx: &mut Context<Self>) {
        if self.pulls.is_none() {
            self.connect_pulls(cx);
        }
        self.panel = Some(Panel::Pulls);
        self.panel_open = true;
        cx.notify();
    }

    /// Whether the user is on the tab with the pull requests.
    pub fn shows_pulls(&self) -> bool {
        self.panel_open && self.panel == Some(Panel::Pulls)
    }

    /// Goes to the tab with the tree.
    pub fn show_tree(&mut self) {
        if self.shows_pulls() {
            self.panel_open = false;
        }
    }

    fn remember(&mut self, folder: &Path) {
        if let Some(file) = &self.recent_file {
            // Not being able to remember is no reason to stop working.
            if let Err(error) = recent::remember(file, folder) {
                eprintln!("could not write {}: {error}", file.display());
            }
            self.recent = recent::load(file);
        }
    }

    pub fn pick_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(folders))) = answer.await
                && let Some(folder) = folders.into_iter().next()
            {
                this.update(cx, |this, cx| this.open_folder(folder, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Reads the repo again and shows what is new.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = &self.open {
            self.read_again(open.most, cx);
        }
    }

    fn read_again(&mut self, most: usize, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        let Some(open) = &self.open else { return };
        let repo = open.repo.clone();
        let (number, cancel) = self.reading.next();
        let work = cx
            .background_executor()
            .spawn(async move { read(&repo, most, &cancel) });
        cx.spawn(async move |this, cx| {
            let answer = work.await;
            this.update(cx, |this, cx| {
                if this.reading.number != number {
                    return;
                }
                this.loading_older = false;
                this.read_failed = answer.is_err();
                match answer {
                    Ok(state) => {
                        if let Some(open) = &mut this.open {
                            open.most = most;
                        }
                        this.apply(state, cx);
                    }
                    Err(error) => {
                        this.hit = None;
                        this.show_error(error, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    fn apply(&mut self, state: State, cx: &mut Context<Self>) {
        let Some(open) = &mut self.open else { return };
        let old = open.snapshot.clone();
        let new = &state.snapshot;
        let same_history = old.log.len() == new.log.len()
            && old.log == new.log
            && open.branches == state.branches
            && old.status.commit == new.status.commit
            && old.status.branch == new.status.branch
            && old.refs.tags == new.refs.tags
            && old.refs.remotes == new.refs.remotes;
        open.snapshot = state.snapshot;
        open.branches = state.branches;
        if !same_history {
            let old_tree = self.motion.tree.clone();
            let old_picture = self.picture.clone();
            self.set_tree(state.tree, state.picture, true);
            // Freeing many small pieces takes a while, too.
            cx.background_executor()
                .spawn(async move { drop((old, old_tree, old_picture)) })
                .detach();
        }
        self.play_hit();
        self.update_shown_change(cx);
        cx.notify();
    }

    /// Plays the cradle for what Git just did, now that the tree shows it.
    fn play_hit(&mut self) {
        let (Some(hit), Some(open)) = (self.hit.take(), &self.open) else {
            return;
        };
        let commit = match &hit.pushed {
            None => self.motion.tree.here(),
            Some(name) => {
                let mut branches = open.branches.iter();
                let branch = branches.find(|branch| !branch.remote && branch.name == *name);
                branch.and_then(|branch| branch.commit)
            }
        };
        if let Some(commit) = commit {
            self.motion.hit(commit, hit.goes_through);
        }
    }

    fn set_tree(&mut self, tree: Arc<Tree>, picture: Arc<TreePicture>, keep_place: bool) {
        let old = self.motion.tree.clone();
        let same = if keep_place {
            self.motion.middle_commit().and_then(|commit| {
                let id = &old.commits[commit].id;
                let now = tree.commits.iter().position(|c| c.id == *id)?;
                Some([old.position(commit), tree.position(now)])
            })
        } else {
            None
        };
        self.picture = picture;
        self.motion.replace_tree(tree, same);
        // Known again after the next frame.
        self.names.borrow_mut().clear();
        self.motion.names.clear();
    }

    fn load_older(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = &self.open
            && open.snapshot.more
            && !self.loading_older
            && !self.loading
            && !self.read_failed
            && self.motion.nears_the_start()
        {
            self.loading_older = true;
            self.read_again(open.most + PAGE.max(open.most / 2), cx);
        }
    }

    // ---- doing something

    /// Runs one action in the background, then reads the repo again.
    fn act(
        &mut self,
        what: impl Into<String>,
        cancel: Option<Cancel>,
        work: impl FnOnce(&Repo) -> Result<()> + Send + 'static,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            self.say_busy(cx);
            return;
        }
        let Some(open) = &self.open else { return };
        let repo = open.repo.clone();
        let folder = repo.folder().to_owned();
        self.notice = None;
        self.busy = Some(Busy {
            what: what.into(),
            cancel,
        });
        cx.notify();
        let work = cx.background_executor().spawn(async move { work(&repo) });
        cx.spawn(async move |this, cx| {
            let answer = work.await;
            this.update(cx, |this, cx| {
                this.busy = None;
                let cancelled =
                    matches!(&answer, Err(error) if error.problem == Problem::Cancelled);
                if let Some(pushed) = this.pushing.take()
                    && !cancelled
                {
                    this.hit = Some(Hit {
                        pushed: Some(pushed),
                        goes_through: answer.is_ok(),
                    });
                }
                match answer {
                    Ok(()) => then(this, cx),
                    Err(error) => this.show_error(error, cx),
                }
                // The cradle is for the repo it happened in, and only right away.
                let open = this.open.as_ref();
                if this.loading || open.is_none_or(|open| open.repo.folder() != folder) {
                    this.hit = None;
                }
                // Also after a failure: it may have done a part.
                this.refresh(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Looks something up in the background, then goes on with the answer, unless the user
    /// has moved on: to another question, or to another repo.
    fn look<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&Repo) -> Result<T> + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = &self.open else { return };
        let repo = open.repo.clone();
        self.asked += 1;
        let number = self.asked;
        self.notice = None;
        let work = cx.background_executor().spawn(async move { work(&repo) });
        cx.spawn(async move |this, cx| {
            let answer = work.await;
            this.update(cx, |this, cx| {
                if this.asked != number {
                    return;
                }
                match answer {
                    Ok(answer) => then(this, answer, cx),
                    Err(error) => this.show_error(error, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn say_busy(&mut self, cx: &mut Context<Self>) {
        let what = self.busy.as_ref().map_or("", |busy| busy.what.as_str());
        self.notice = Some(Notice {
            text: format!("One thing at a time: {what}…"),
            error: false,
        });
        cx.notify();
    }

    fn show_error(&mut self, error: Error, cx: &mut Context<Self>) {
        if error.problem != Problem::Cancelled {
            self.notice = Some(Notice {
                text: error.message,
                error: true,
            });
        }
        cx.notify();
    }

    fn show_done(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        self.notice = Some(Notice {
            text: text.clone(),
            error: false,
        });
        cx.notify();
        let timer = cx.background_executor().timer(Duration::from_secs(4));
        cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| {
                if this
                    .notice
                    .as_ref()
                    .is_some_and(|n| !n.error && n.text == text)
                {
                    this.notice = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn changes(&self) -> &[Change] {
        let open = self.open.as_ref();
        open.map_or(&[], |open| &open.snapshot.status.changes)
    }

    /// The current branch.
    pub fn current(&self) -> Option<&Local> {
        let snapshot = &self.open.as_ref()?.snapshot;
        let name = snapshot.status.branch.as_ref()?;
        snapshot
            .refs
            .locals
            .iter()
            .find(|branch| branch.name == *name)
    }

    /// Asks before a staged version goes that exists nowhere else.
    fn asks_about_staged(
        &mut self,
        changes: &[Change],
        step: Step,
        cx: &mut Context<Self>,
    ) -> bool {
        let asks = changes.iter().any(|change| step.loses_staged(change));
        if asks {
            let changes = changes.to_vec();
            self.look(
                move |repo| {
                    let plan = repo.plan_drop_staged(&changes, step)?;
                    let lines = lost_lines(&plan.files);
                    Ok((plan, lines))
                },
                |this, (plan, lines), _| {
                    this.show_dialog(Some(Dialog::DropStaged(plan, Arc::new(lines))));
                },
                cx,
            );
        }
        asks
    }

    pub fn stage(&mut self, changes: Vec<Change>, cx: &mut Context<Self>) {
        if self.asks_about_staged(&changes, Step::Stage, cx) {
            return;
        }
        self.act(
            "Staging",
            None,
            move |repo| repo.stage(&changes),
            |_, _| {},
            cx,
        );
    }

    pub fn unstage(&mut self, changes: Vec<Change>, cx: &mut Context<Self>) {
        if self.asks_about_staged(&changes, Step::Unstage, cx) {
            return;
        }
        self.act(
            "Unstaging",
            None,
            move |repo| repo.unstage(&changes),
            |_, _| {},
            cx,
        );
    }

    /// Why committing is not possible right now.
    pub fn cannot_commit(&self, cx: &gpui::App) -> Option<&'static str> {
        let changes = self.changes();
        let message = self.message.as_ref().map(|field| field.read(cx).text());
        let merging = self
            .open
            .as_ref()
            .is_some_and(|open| open.snapshot.status.merging);
        if changes.iter().any(|c| c.unstaged == Some(Kind::Conflict)) {
            Some("Solve the conflicts in your editor, then stage those files")
        } else if !merging && changes.iter().all(|change| change.staged.is_none()) {
            Some("Stage a file to commit it")
        } else if message.is_none_or(|text| text.trim().is_empty()) {
            Some("Write a message first")
        } else {
            None
        }
    }

    pub fn commit_staged(&mut self, cx: &mut Context<Self>) {
        if self.cannot_commit(cx).is_some() {
            return;
        }
        let Some(field) = self.message.clone() else {
            return;
        };
        let message = field.read(cx).text().to_owned();
        // A hook may take long, or never end.
        let cancel = Cancel::default();
        let stop = cancel.clone();
        self.act(
            "Committing",
            Some(cancel),
            move |repo| repo.commit(&message, &stop),
            move |this, cx| {
                field.update(cx, |field, cx| field.clear(cx));
                this.hit = Some(Hit {
                    pushed: None,
                    goes_through: true,
                });
                this.show_done("Committed", cx);
            },
            cx,
        );
    }

    pub fn fetch(&mut self, cx: &mut Context<Self>) {
        let cancel = Cancel::default();
        let stop = cancel.clone();
        self.act(
            "Fetching",
            Some(cancel),
            move |repo| repo.fetch(&stop),
            |this, cx| this.show_done("Fetched", cx),
            cx,
        );
    }

    pub fn pull(&mut self, cx: &mut Context<Self>) {
        let cancel = Cancel::default();
        let stop = cancel.clone();
        self.act(
            "Pulling",
            Some(cancel),
            move |repo| repo.pull(&stop),
            |this, cx| this.show_done("Pulled", cx),
            cx,
        );
    }

    pub fn push(&mut self, branch: Local, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            self.say_busy(cx);
            return;
        }
        self.show_dialog(None);
        let wanted = branch.clone();
        self.look(
            move |repo| repo.destination(&wanted),
            |this, to, cx| match to {
                Where::Clear(to) => this.push_to(branch, to, cx),
                Where::Ask { own_name, followed } => {
                    this.show_dialog(Some(Dialog::PushWhere {
                        branch,
                        own_name,
                        followed,
                    }));
                }
            },
            cx,
        );
    }

    pub(crate) fn push_to(&mut self, branch: Local, to: Destination, cx: &mut Context<Self>) {
        self.show_dialog(None);
        if self.busy.is_some() {
            self.say_busy(cx);
            return;
        }
        let pushed = branch.name.clone();
        let cancel = Cancel::default();
        let stop = cancel.clone();
        let what = if to.branch == branch.name {
            format!("{} to {}", branch.name, to.remote)
        } else {
            format!("{} to {} on {}", branch.name, to.branch, to.remote)
        };
        let done = format!("Pushed {what}");
        let (from, there) = (branch.name.clone(), to.branch.clone());
        // Another repo may be open by the time it is done.
        let pulls = self.pulls.clone();
        self.act(
            format!("Pushing {what}"),
            Some(cancel),
            move |repo| repo.push(&branch, &to, &stop),
            move |this, cx| {
                if let Some(pulls) = pulls {
                    pulls.update(cx, |pulls, cx| pulls.pushed(&from, there, cx));
                }
                this.show_done(done, cx);
            },
            cx,
        );
        self.pushing = self.busy.is_some().then_some(pushed);
    }

    pub fn switch(&mut self, branch: &Listed, cx: &mut Context<Self>) {
        self.show_dialog(None);
        let (name, remote) = (branch.name.clone(), branch.remote);
        self.act(
            format!("Switching to {name}"),
            None,
            move |repo| {
                if remote {
                    repo.switch_to_remote(&name)
                } else {
                    repo.switch(&name)
                }
            },
            |_, _| {},
            cx,
        );
    }

    /// Asks for the name of a new branch. `at` is a commit's id and its message.
    pub fn ask_name(
        &mut self,
        at: Option<(String, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_dialog(Some(Dialog::NewBranch { at }));
        if let Some(field) = self.name.clone() {
            field.update(cx, |field, cx| field.clear(cx));
            field.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    pub fn create_branch(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::NewBranch { at }) = &self.dialog else {
            return;
        };
        let at = at.as_ref().map(|(id, _)| id.clone());
        let Some(field) = &self.name else { return };
        let name = field.read(cx).text().trim().to_owned();
        if name.is_empty() {
            return;
        }
        let done = format!("You are on {name} now");
        self.act(
            format!("Creating {name}"),
            None,
            move |repo| repo.create_branch(&name, at.as_deref()),
            |this, cx| {
                if matches!(this.dialog, Some(Dialog::NewBranch { .. })) {
                    this.show_dialog(None);
                }
                this.show_done(done, cx);
            },
            cx,
        );
    }

    // ---- risky actions: first look, then ask, then do

    pub fn ask_discard(&mut self, changes: Vec<Change>, cx: &mut Context<Self>) {
        self.look(
            move |repo| {
                let plan = repo.plan_discard(&changes)?;
                let lines = lost_lines(&plan.files);
                Ok((plan, lines))
            },
            |this, (plan, lines), _| {
                this.show_dialog(Some(Dialog::Discard(plan, Arc::new(lines))));
            },
            cx,
        );
    }

    pub fn ask_delete(&mut self, name: String, cx: &mut Context<Self>) {
        let main = self.open.as_ref().and_then(|o| o.snapshot.main.clone());
        self.look(
            move |repo| repo.plan_delete_branch(&name, main.as_deref()),
            |this, plan, _| this.show_dialog(Some(Dialog::Delete(plan))),
            cx,
        );
    }

    pub fn ask_force_push(&mut self, branch: Local, cx: &mut Context<Self>) {
        self.look(
            move |repo| repo.plan_force_push(&branch),
            |this, plan, _| this.show_dialog(Some(Dialog::ForcePush(plan))),
            cx,
        );
    }

    /// The user has read what will be lost and said yes.
    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            self.say_busy(cx);
            return;
        }
        match self.dialog.take() {
            Some(Dialog::Discard(plan, _)) => self.act(
                "Discarding",
                None,
                move |repo| repo.discard(&plan),
                |this, cx| this.show_done("Discarded", cx),
                cx,
            ),
            Some(Dialog::DropStaged(plan, _)) => self.act(
                "Changing what is staged",
                None,
                move |repo| repo.drop_staged(&plan),
                |_, _| {},
                cx,
            ),
            Some(Dialog::Delete(plan)) => {
                let done = format!("Deleted {}", plan.name);
                self.act(
                    format!("Deleting {}", plan.name),
                    None,
                    move |repo| repo.delete_branch(&plan),
                    |this, cx| this.show_done(done, cx),
                    cx,
                );
            }
            Some(Dialog::ForcePush(plan)) => {
                let cancel = Cancel::default();
                let stop = cancel.clone();
                let pushed = plan.branch.clone();
                let done = format!("Pushed {}", plan.branch);
                self.act(
                    format!("Pushing {}", plan.branch),
                    Some(cancel),
                    move |repo| repo.force_push(&plan, &stop),
                    |this, cx| this.show_done(done, cx),
                    cx,
                );
                self.pushing = self.busy.is_some().then_some(pushed);
            }
            other => self.dialog = other,
        }
    }

    // ---- the side panel

    pub fn open_commit_at(&mut self, commit: usize) {
        let id = self.motion.tree.commits[commit].id.clone();
        self.commit = Some(id);
        self.panel = Some(Panel::Commit);
        self.panel_open = true;
    }

    pub fn open_commit(&mut self, commit: usize, cx: &mut Context<Self>) {
        self.open_commit_at(commit);
        let Some(open) = &self.open else { return };
        let Some(id) = self.commit.clone() else {
            return;
        };
        self.shown = Shown::Nothing;
        self.diff = DiffState::Loading;
        let repo = open.repo.clone();
        let known = self.files.get(&id).cloned();
        let (number, cancel) = self.diffing.next();
        let wanted = id.clone();
        let work = cx.background_executor().spawn(async move {
            let message = repo.commit_message(&id, &cancel)?;
            let files = match known {
                Some(files) => files,
                None => Arc::new(repo.commit_files(&id, &cancel)?),
            };
            Ok((message, files))
        });
        cx.spawn(async move |this, cx| {
            let answer: Result<_> = work.await;
            this.update(cx, |this, cx| {
                if this.diffing.number != number {
                    return;
                }
                match answer {
                    Ok((message, files)) => {
                        this.messages.insert(wanted.clone(), message);
                        this.files.insert(wanted.clone(), files.clone());
                        match files.first() {
                            Some(file) => this.show_commit_file(wanted, file.clone(), cx),
                            None => this.diff = DiffState::Ready(Arc::default()),
                        }
                    }
                    Err(error) => this.diff = DiffState::Failed(error.message),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn show_commit_file(&mut self, id: String, file: FileChange, cx: &mut Context<Self>) {
        self.shown = Shown::CommitFile {
            id: id.clone(),
            file: file.clone(),
        };
        self.load_diff(
            true,
            move |repo, cancel| repo.commit_diff(&id, &file, cancel),
            cx,
        );
    }

    pub fn open_changes(&mut self, cx: &mut Context<Self>) {
        self.panel = Some(Panel::Changes);
        self.panel_open = true;
        self.shown = Shown::Nothing;
        self.diff = DiffState::Ready(Arc::default());
        self.update_shown_change(cx);
        cx.notify();
    }

    pub fn show_change(&mut self, change: Change, staged: bool, cx: &mut Context<Self>) {
        let same_file = matches!(
            &self.shown,
            Shown::Change { change: old, staged: was } if old.path == change.path && *was == staged
        );
        self.shown = Shown::Change {
            change: change.clone(),
            staged,
        };
        self.load_diff(
            !same_file,
            move |repo, cancel| repo.change_diff(&change, staged, cancel),
            cx,
        );
    }

    /// After reading the repo again: follow the file in the panel, or pick another one.
    fn update_shown_change(&mut self, cx: &mut Context<Self>) {
        if self.panel != Some(Panel::Changes) {
            return;
        }
        let changes = self.changes();
        let has = |change: &Change, staged: bool| {
            if staged {
                change.staged.is_some()
            } else {
                change.unstaged.is_some()
            }
        };
        let followed = match &self.shown {
            Shown::Change { change, staged } => {
                let now = changes.iter().find(|now| now.path == change.path);
                now.map(|now| {
                    (
                        now.clone(),
                        if has(now, *staged) { *staged } else { !*staged },
                    )
                })
            }
            _ => None,
        };
        let first = || {
            let unstaged = changes.iter().find(|change| change.unstaged.is_some());
            let any = unstaged.or(changes.first())?;
            Some((any.clone(), any.unstaged.is_none()))
        };
        match followed.or_else(first) {
            Some((change, staged)) => self.show_change(change, staged, cx),
            None => {
                self.shown = Shown::Nothing;
                self.diff = DiffState::Ready(Arc::default());
            }
        }
    }

    fn load_diff(
        &mut self,
        from_the_top: bool,
        work: impl FnOnce(&Repo, &Cancel) -> Result<Vec<Line>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = &self.open else { return };
        let repo = open.repo.clone();
        let (number, cancel) = self.diffing.next();
        if from_the_top {
            self.diff = DiffState::Loading;
            self.scroll_diff_to(0.0);
        }
        cx.notify();
        let work = cx
            .background_executor()
            .spawn(async move { work(&repo, &cancel) });
        cx.spawn(async move |this, cx| {
            let answer = work.await;
            this.update(cx, |this, cx| {
                if this.diffing.number == number {
                    this.diff = match answer {
                        Ok(lines) => DiffState::Ready(Arc::new(lines)),
                        Err(error) => DiffState::Failed(error.message),
                    };
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn scroll_diff_to(&self, offset: f32) {
        let scroll = self.diff_scroll.0.borrow().base_handle.clone();
        scroll.set_offset(point(px(0.0), px(-offset)));
    }

    /// Closes the panel over the tree. The pull requests are a tab of their own and stay.
    pub fn close_panel(&mut self) {
        if !self.shows_pulls() {
            self.panel_open = false;
        }
    }

    /// The files of a commit, if they are known.
    pub fn files_of(&self, commit: usize) -> Option<&[FileChange]> {
        let commit = &self.motion.tree.commits[commit];
        commit
            .files
            .as_deref()
            .or_else(|| self.files.get(&commit.id).map(|files| files.as_slice()))
    }

    /// Reads the files of the commit under the pointer, for its hover box.
    fn count_files(&mut self, cx: &mut Context<Self>) {
        let Some(Target::Commit(commit)) = self.motion.target() else {
            self.counted = None;
            return;
        };
        if self.files_of(commit).is_some() {
            return;
        }
        let Some(open) = &self.open else { return };
        let id = self.motion.tree.commits[commit].id.clone();
        if self.counted.as_ref() == Some(&id) {
            return;
        }
        self.counted = Some(id.clone());
        let repo = open.repo.clone();
        let (number, cancel) = self.counting.next();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            // Not for every commit that the pointer only passes.
            executor.timer(Duration::from_millis(90)).await;
            if cancel.is_cancelled() {
                return;
            }
            let wanted = id.clone();
            let work = executor.spawn(async move { repo.commit_files(&id, &cancel) });
            let answer = work.await;
            this.update(cx, |this, cx| {
                if this.counting.number == number
                    && let Ok(files) = answer
                {
                    this.files.insert(wanted, Arc::new(files));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    // ---- time

    pub(crate) fn panel_width(&self, window_width: f64) -> f64 {
        let most = window_width - LEFT - 28.0;
        if self.wide || self.panel == Some(Panel::Pulls) {
            most
        } else {
            PANEL_WIDTH.min(most.max(400.0)).min(window_width - 28.0)
        }
    }

    /// Moves everything on by `dt` seconds. Returns whether another frame is needed.
    pub fn tick(&mut self, dt: f32, size: [f64; 2]) -> bool {
        let goal = if self.panel_open { 1.0 } else { 0.0 };
        let slides = self.slid != goal;
        let mut busy = slides || self.intro.is_some();
        if let Some(intro) = &mut self.intro
            && intro.tick(dt, self.loading)
        {
            self.intro = None;
        }
        if slides {
            let step = if self.motion.calm { 1.0 } else { dt / 0.34 };
            self.slid = if goal > self.slid {
                (self.slid + step).min(1.0)
            } else {
                (self.slid - step).max(0.0)
            };
        }
        self.motion.covered = if self.panel_open {
            self.panel_width(size[0]) + 14.0
        } else {
            0.0
        };
        busy |= self.motion.tick(dt);
        if self.motion.view().zoom == self.motion.goal_zoom() {
            self.text_zoom = self.motion.goal_zoom();
        }
        busy
    }

    pub(crate) fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let size = window.viewport_size();
        let size = [f32::from(size.width) as f64, f32::from(size.height) as f64];
        let now = Instant::now();
        // After a rest, the first frame counts as one ordinary frame.
        let dt = match self.last_frame.replace(now) {
            Some(last) if self.animating => (now - last).as_secs_f32(),
            _ => 1.0 / 60.0,
        };
        self.animating = false;

        let mut busy = false;
        if let Some(mut bench) = self.bench.take() {
            if let Some(time) = bench.frame() {
                bench.play(time, &mut self.motion, size);
                if bench.scene == Scene::Diff
                    && let DiffState::Ready(lines) = &self.diff
                {
                    let height = lines.len() as f32 * DIFF_LINE - 600.0;
                    self.scroll_diff_to(bench.diff_offset(time, height));
                }
                self.bench = Some(bench);
                busy = true;
            } else {
                cx.quit();
            }
        }
        self.motion.names.clone_from(&self.names.borrow());
        busy |= self.tick(dt, size);
        for loud in self.motion.newton.take_hits() {
            if self.sound_on {
                cx.background_executor()
                    .spawn(async move { sound::play(loud) })
                    .detach();
            }
        }
        self.load_older(cx);
        self.count_files(cx);
        if busy {
            self.animating = true;
            window.request_animation_frame();
        }
    }

    pub(crate) fn has_sound(&self) -> bool {
        self.sound_file.is_some()
    }

    pub fn toggle_sound(&mut self, cx: &mut Context<Self>) {
        let Some(file) = &self.sound_file else { return };
        self.sound_on = !self.sound_on;
        // It still works for now if it can't be remembered.
        if let Err(error) = sound::remember(file, self.sound_on) {
            eprintln!("could not write {}: {error}", file.display());
        }
        self.show_done(
            if self.sound_on {
                "Sound is on"
            } else {
                "Sound is off"
            },
            cx,
        );
    }

    // ---- input

    fn benching(&self) -> bool {
        self.bench.is_some()
    }

    pub(crate) fn on_move(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.benching() {
            self.motion.pointer_moved(window_point(event.position));
            cx.notify();
        }
    }

    pub(crate) fn on_hover(&mut self, hovered: &bool, _: &mut Window, cx: &mut Context<Self>) {
        if !hovered && !self.benching() {
            self.motion.pointer_left();
            cx.notify();
        }
    }

    pub(crate) fn on_press(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.benching() {
            if let Some(focus) = self.focus.clone() {
                focus.focus(window, cx);
            }
            self.motion.pressed(window_point(event.position));
            cx.notify();
        }
    }

    pub(crate) fn on_release(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        match self.motion.released() {
            Click::Open(commit) => self.open_commit(commit, cx),
            Click::Close => self.close_panel(),
            Click::Nothing => {}
        }
        cx.notify();
    }

    pub(crate) fn on_scroll(
        &mut self,
        event: &ScrollEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.benching() {
            // Browsers scroll 100 pixels for a wheel step of 3 lines.
            let delta = event.delta.pixel_delta(px(100.0 / 3.0));
            self.motion
                .wheel(window_point(event.position), -f32::from(delta.y) as f64);
            cx.notify();
        }
    }

    pub(crate) fn on_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.skip_intro() {
            cx.notify();
            return;
        }
        let control = event.keystroke.modifiers.control;
        match event.keystroke.key.as_str() {
            "escape" => {
                if self.dialog.is_some() {
                    self.close_dialog(window, cx);
                } else if self.notice.take().is_none() {
                    let pulls = self.pulls.clone().filter(|_| self.shows_pulls());
                    let stepped =
                        pulls.is_some_and(|pulls| pulls.update(cx, |p, cx| p.step_back(cx)));
                    if !stepped {
                        self.close_panel();
                    } else if let Some(focus) = self.focus.clone() {
                        // The field that had the keyboard may be gone.
                        focus.focus(window, cx);
                    }
                }
                cx.notify();
            }
            "f5" => {
                self.refresh(cx);
                self.refresh_pulls(false, cx);
            }
            "o" if control => self.pick_folder(window, cx),
            _ => {}
        }
    }

    /// Lets the opening screen fade at once. Returns whether it was in front.
    pub fn skip_intro(&mut self) -> bool {
        let intro = self.intro.as_mut().filter(|intro| intro.is_in_front());
        intro.map(Intro::skip).is_some()
    }

    pub fn shows_intro(&self) -> bool {
        self.intro.is_some()
    }

    /// Opens or closes a dialog. A question that is still being looked up will not come any
    /// more, or it could appear right under the mouse in place of this one.
    pub(crate) fn show_dialog(&mut self, dialog: Option<Dialog>) {
        self.asked += 1;
        self.dialog = dialog;
    }

    pub fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_dialog(None);
        if let Some(focus) = self.focus.clone() {
            focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Shows a branch in the tree, from the sidebar.
    pub fn go_to_listed(&mut self, branch: &Listed, cx: &mut Context<Self>) {
        let Some(commit) = branch.commit else {
            self.show_done(
                format!("{} is older than the commits that are loaded", branch.name),
                cx,
            );
            return;
        };
        self.show_tree();
        let tree = &self.motion.tree;
        let lane = tree.commits[commit].branch;
        if tree.branches[lane].name == branch.name && tree.commits_of(lane).count() < 9 {
            self.motion.go_to(lane);
        } else {
            self.motion.go_to_commit(commit);
        }
        cx.notify();
    }
}

/// A repo at one moment, ready to show.
struct State {
    snapshot: Arc<Snapshot>,
    branches: Arc<Vec<Listed>>,
    tree: Arc<Tree>,
    picture: Arc<TreePicture>,
}

fn read(repo: &Repo, most: usize, cancel: &Cancel) -> Result<State> {
    let snapshot = repo.snapshot(most, cancel)?;
    let layout = layout(&snapshot);
    Ok(State {
        picture: Arc::new(TreePicture::new(&layout.tree)),
        snapshot: Arc::new(snapshot),
        branches: Arc::new(layout.branches),
        tree: Arc::new(layout.tree),
    })
}

fn window_point(at: gpui::Point<gpui::Pixels>) -> [f64; 2] {
    [f32::from(at.x) as f64, f32::from(at.y) as f64]
}
