//! Pull requests: what is known about them, and what happens when something is pressed.
//!
//! How they look is in `pulls/list`, `pulls/talk`, `pulls/files` and `pulls/ask`. GitHub is
//! asked on background threads only; answers come back here.

mod ask;
mod files;
mod list;
mod talk;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use gitnewton_core::{
    gh::Gh,
    git::{Error, Problem, Result},
    pulls::{
        Choices, Comment, Draft, Event, File, Filter, Home, Merging, New, Page, Pull, Side, Spot,
        State, Summary, Thread, Verdict, Way,
    },
    read::Local,
};
use gpui::{
    AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    FontWeight, IntoElement, ListAlignment, ListState, Render, SharedString, Subscription, Window,
    div, prelude::*, px, rgb,
};

use crate::{
    field::{Field, FieldEvent},
    parts::quiet_button,
    workspace::{Latest, Notice},
};

/// A list or a pull request older than this is read again when the window gets the focus.
const STALE: Duration = Duration::from_secs(45);
/// GitHub needs a moment to work out whether something can be merged.
const ASK_AGAIN: Duration = Duration::from_secs(3);
const MOST_ASKS: u32 = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Talk,
    Commits,
    Checks,
    Files,
}

/// What the small editor is for.
#[derive(Clone, Debug, PartialEq)]
pub enum Writing {
    Line(Spot),
    Reply(String),
    Edit(Comment),
}

/// Something that is picked from a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Labels,
    Assignees,
    Reviewers,
    /// The branch it goes into. Only one can be on.
    Base,
}

/// Which text a question asks for. What was typed is kept under this, with the number of
/// the pull request, until it is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Text {
    Merge(Way),
    Review,
    Edit,
    New,
}

/// A title and a body.
type Words = [String; 2];

/// A question in front of the pull requests.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// `later` waits until GitHub allows it.
    Merge {
        way: Way,
        later: bool,
    },
    Review(Verdict),
    Close,
    DeleteComment(Comment),
    DeleteDrafts,
    DeleteBranch,
    /// The title and the text, and what they were when the user began.
    Edit {
        was: [String; 2],
    },
    New {
        base: String,
        head: String,
        draft: bool,
    },
    Pick(Pick),
}

impl Ask {
    fn text(&self) -> Option<Text> {
        match self {
            Self::Merge { way, .. } => Some(Text::Merge(*way)),
            Self::Review(_) => Some(Text::Review),
            Self::Edit { .. } => Some(Text::Edit),
            Self::New { .. } => Some(Text::New),
            _ => None,
        }
    }
}

/// What the changed files on the screen belong to.
#[derive(Clone, Debug, PartialEq)]
struct Version {
    number: u64,
    /// Empty until GitHub has said it.
    commit: String,
    /// The branch it goes into. Empty for the files of one commit, or when not known yet.
    base: String,
}

/// Comments on lines that are not sent yet, and the commit they were written on.
#[derive(Clone, Debug, Default)]
pub struct Drafts {
    pub commit: String,
    pub list: Vec<Draft>,
}

pub enum FilesState {
    Loading,
    Ready(Arc<Vec<File>>),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
enum TalkRow {
    Body,
    Event(usize),
    Thread(usize),
    End,
}

#[derive(Clone, Debug, PartialEq)]
enum FileRow {
    Head(usize),
    Line(usize, usize),
    Thread(usize),
    Draft(usize),
    Editor,
}

/// Something happened that the branch tree should know about.
pub enum PullsEvent {
    Merged,
    BranchDeleted,
    /// A new pull request usually starts with the current branch, which the workspace knows.
    WantsNew,
    /// A branch has to be on GitHub before a pull request can be made from it.
    WantsPush(String),
}

/// A branch on this PC with something that GitHub doesn't have.
#[derive(Clone, Debug, PartialEq)]
pub struct Unpushed {
    pub branch: String,
    /// How many commits. None when the branch itself is not there yet.
    pub commits: Option<u32>,
}

impl Unpushed {
    pub fn of(branch: &Local) -> Option<Self> {
        // It may follow a branch with another name, such as the one it started from.
        let own = branch.upstream.as_ref().filter(|up| {
            let there = up.full.strip_prefix("refs/remotes/");
            let there = there.and_then(|name| name.split_once('/'));
            !up.gone && there.is_some_and(|(_, name)| name == branch.name)
        });
        let commits = own.map(|up| up.ahead);
        (commits != Some(0)).then(|| Self {
            branch: branch.name.clone(),
            commits,
        })
    }
}

pub struct Pulls {
    gh: Gh,
    pub home: Option<Home>,
    /// Why there is no list.
    pub failed: Option<String>,
    pub filter: Filter,
    /// The user picked the filter, so it stays even when it finds nothing.
    picked_filter: bool,
    pub page: Page,
    /// How many are open, also while another list is shown.
    pub open_count: Option<u32>,
    /// Open ones by their branch, for the tree's hover box.
    by_branch: HashMap<String, (u64, String)>,
    pub listing: bool,
    list_number: Latest,
    listed_at: Option<Instant>,

    pub number: Option<u64>,
    pub pull: Option<Arc<Pull>>,
    /// A version with new commits or another base, while the user is in the middle of
    /// something that belongs to the one on the screen.
    pub newer: Option<Pull>,
    /// How often in a row the files were of another version than the pull request.
    misses: u32,
    pub pull_failed: Option<String>,
    pull_number: Latest,
    pulled_at: Option<Instant>,
    /// How often in a row GitHub was asked whether it can be merged.
    asks: u32,
    pub tab: Tab,

    /// All changes, or the ones of `commit`.
    pub files: FilesState,
    files_number: Latest,
    files_of: Option<Version>,
    /// Only what this commit changed is shown. Lines can't be commented on then.
    pub commit: Option<String>,
    folded: HashSet<String>,
    file_rows: Vec<FileRow>,
    file_list: ListState,
    talk_rows: Vec<TalkRow>,
    talk_list: ListState,

    pub drafts: HashMap<u64, Drafts>,
    pub writing: Option<Writing>,
    pub ask: Option<Ask>,
    pub choices: Option<Arc<Choices>>,
    pub branches: Option<Arc<Vec<String>>>,
    /// The current branch, when a new pull request would miss something of it.
    pub unpushed: Option<Unpushed>,
    pub busy: Option<String>,
    pub notice: Option<Notice>,
    /// Comments that were being written when another pull request was opened.
    unsent: HashMap<u64, String>,
    /// What was typed into questions that were closed without sending it.
    kept: HashMap<(u64, Text), Words>,
    /// What the open question began with.
    began_with: Words,
    /// The words the list on the screen was searched with.
    searched: String,

    pub search: Entity<Field>,
    pub comment: Entity<Field>,
    pub editor: Entity<Field>,
    pub title: Entity<Field>,
    pub body: Entity<Field>,
    /// How wide the panel is.
    pub(crate) room: f32,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<PullsEvent> for Pulls {}

impl Pulls {
    pub fn new(folder: PathBuf, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| Field::new("Search, or author:me, label:bug", 1, cx));
        let comment = cx.new(|cx| Field::new("Write a comment. Markdown works.", 4, cx));
        let editor = cx.new(|cx| Field::new("Write a comment. Markdown works.", 4, cx));
        let title = cx.new(|cx| Field::new("Title", 1, cx));
        let body = cx.new(|cx| Field::new("Text, may be empty", 8, cx));
        let mut subscriptions = vec![
            cx.subscribe(&search, |this, _, event, cx| {
                if *event == FieldEvent::Submitted {
                    this.search(cx);
                }
            }),
            cx.subscribe(&comment, |this, _, event, cx| match event {
                FieldEvent::Submitted => this.send_comment(cx),
                FieldEvent::Changed => cx.notify(),
            }),
            cx.subscribe(&editor, |this, _, event, cx| match event {
                // With a review begun, the keyboard adds to it. Sending one comment to
                // everybody at once then takes a click.
                FieldEvent::Submitted => this.send_writing(this.my_drafts().is_some(), cx),
                FieldEvent::Changed => cx.notify(),
            }),
        ];
        for field in [&title, &body] {
            subscriptions.push(cx.subscribe(field, |_, _, _, cx| cx.notify()));
        }
        Self {
            gh: Gh::new(folder),
            home: None,
            failed: None,
            filter: Filter::Open,
            picked_filter: false,
            page: Page::default(),
            open_count: None,
            by_branch: HashMap::new(),
            listing: false,
            list_number: Latest::default(),
            listed_at: None,
            number: None,
            pull: None,
            newer: None,
            misses: 0,
            pull_failed: None,
            pull_number: Latest::default(),
            pulled_at: None,
            asks: 0,
            tab: Tab::Talk,
            files: FilesState::Loading,
            files_number: Latest::default(),
            files_of: None,
            commit: None,
            folded: HashSet::new(),
            file_rows: Vec::new(),
            // Its rows are low, so little has to be ready beyond the edges.
            file_list: ListState::new(0, ListAlignment::Top, px(60.0)),
            talk_rows: Vec::new(),
            talk_list: ListState::new(0, ListAlignment::Top, px(600.0)),
            drafts: HashMap::new(),
            writing: None,
            ask: None,
            choices: None,
            branches: None,
            unpushed: None,
            busy: None,
            notice: None,
            unsent: HashMap::new(),
            kept: HashMap::new(),
            began_with: Words::default(),
            searched: String::new(),
            search,
            comment,
            editor,
            title,
            body,
            room: 1000.0,
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        }
    }

    // ---- reading

    /// Reads the first page of the list again.
    pub fn load_list(&mut self, cx: &mut Context<Self>) {
        self.read_list(None, cx);
    }

    /// Reads the list for the words in the search field.
    fn search(&mut self, cx: &mut Context<Self>) {
        self.searched = self.search.read(cx).text().trim().to_owned();
        self.page = Page::default();
        self.load_list(cx);
    }

    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        if !self.listing
            && let Some(next) = self.page.next.clone()
        {
            self.read_list(Some(next), cx);
        }
    }

    pub fn set_filter(&mut self, filter: Filter, cx: &mut Context<Self>) {
        self.picked_filter = true;
        if self.filter != filter {
            self.filter = filter;
            self.search(cx);
        }
    }

    fn read_list(&mut self, after: Option<String>, cx: &mut Context<Self>) {
        let (number, cancel) = self.list_number.next();
        self.listing = true;
        self.listed_at = Some(Instant::now());
        cx.notify();
        let (gh, home, filter) = (self.gh.clone(), self.home.clone(), self.filter);
        let search = self.searched.clone();
        let more = after.is_some();
        let plain = search.is_empty();
        let work = cx.background_executor().spawn(async move {
            let home = match home {
                Some(home) => home,
                None => gh.home(&cancel)?,
            };
            let page = gh.list(&home, filter, &search, after.as_deref(), &cancel)?;
            Ok((home, page))
        });
        cx.spawn(async move |this, cx| {
            let answer: Result<_> = work.await;
            this.update(cx, |this, cx| {
                if this.list_number.number != number {
                    return;
                }
                this.listing = false;
                match answer {
                    Ok((home, page)) => {
                        this.failed = None;
                        let open = || page.pulls.iter().filter(|p| p.state == State::Open);
                        // A short list of all of them tells which ones are open, too.
                        let is_whole = filter == Filter::All && !more && page.next.is_none();
                        if plain && (filter == Filter::Open || is_whole) {
                            this.open_count = Some(if is_whole {
                                open().count() as u32
                            } else {
                                page.total
                            });
                            if !more {
                                this.by_branch.clear();
                            }
                            for pull in open() {
                                if pull.head != home.default_branch {
                                    let about = (pull.number, pull.title.clone());
                                    this.by_branch.insert(pull.head.clone(), about);
                                }
                            }
                        }
                        this.home = Some(home);
                        if more {
                            this.page.pulls.extend(page.pulls);
                            this.page.next = page.next;
                            this.page.total = page.total;
                        } else {
                            this.page = page;
                        }
                        // Nothing is open: the old ones are more use than an empty list.
                        if plain
                            && filter == Filter::Open
                            && this.page.pulls.is_empty()
                            && !this.picked_filter
                        {
                            this.filter = Filter::All;
                            this.load_list(cx);
                        }
                    }
                    // What is on the screen stays.
                    Err(error) if this.page.pulls.is_empty() => {
                        this.failed = Some(error.message);
                    }
                    Err(error) => this.show_error(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The open pull request of a branch, in words.
    pub fn of_branch(&self, branch: &str) -> Option<String> {
        let (number, title) = self.by_branch.get(branch)?;
        Some(format!("Pull request #{number}: {title}"))
    }

    pub fn open_pull(&mut self, number: u64, cx: &mut Context<Self>) {
        if self.is_writing(cx) {
            self.finish_first(cx);
            return;
        }
        self.leave_pull(cx);
        self.number = Some(number);
        let text = self.unsent.remove(&number).unwrap_or_default();
        self.comment
            .update(cx, |field, cx| field.set_text(text, cx));
        self.load_pull(cx);
        // At the same time, so they are here when the user wants them.
        self.load_files(cx);
    }

    fn leave_pull(&mut self, cx: &mut Context<Self>) {
        self.show_ask(None, cx);
        if let Some(old) = self.number.take() {
            let text = self.comment.read(cx).text().to_owned();
            if !text.trim().is_empty() {
                self.unsent.insert(old, text);
            }
        }
        self.pull = None;
        self.newer = None;
        self.misses = 0;
        self.pull_failed = None;
        self.pull_number.next();
        self.tab = Tab::Talk;
        self.files = FilesState::Loading;
        self.files_number.next();
        self.files_of = None;
        self.commit = None;
        self.folded.clear();
        self.writing = None;
        self.asks = 0;
        self.update_rows();
    }

    pub fn back_to_list(&mut self, cx: &mut Context<Self>) {
        if self.is_writing(cx) {
            self.finish_first(cx);
            return;
        }
        self.leave_pull(cx);
        self.load_list(cx);
    }

    /// Reads the open pull request again.
    pub fn load_pull(&mut self, cx: &mut Context<Self>) {
        let Some(wanted) = self.number else { return };
        let (number, cancel) = self.pull_number.next();
        self.pulled_at = Some(Instant::now());
        cx.notify();
        let (gh, home) = (self.gh.clone(), self.home.clone());
        let work = cx.background_executor().spawn(async move {
            let home = match home {
                Some(home) => home,
                None => gh.home(&cancel)?,
            };
            let pull = gh.pull(&home, wanted, &cancel)?;
            Ok((home, pull))
        });
        cx.spawn(async move |this, cx| {
            let answer: Result<_> = work.await;
            this.update(cx, |this, cx| {
                if this.pull_number.number != number {
                    return;
                }
                match answer {
                    Ok((home, pull)) => {
                        this.home = Some(home);
                        this.pull_failed = None;
                        this.take_pull(pull, cx);
                    }
                    Err(error) if this.pull.is_none() => this.pull_failed = Some(error.message),
                    Err(error) => this.show_error(error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn take_pull(&mut self, pull: Pull, cx: &mut Context<Self>) {
        let summary = &pull.summary;
        let mut listed = self.page.pulls.iter_mut();
        if let Some(listed) = listed.find(|listed| listed.number == summary.number) {
            *listed = summary.clone();
        }
        let is_other = self.pull.as_ref().is_some_and(|old| {
            old.head_commit != pull.head_commit || old.summary.base != summary.base
        });
        if is_other && self.is_in_the_middle(cx) {
            // Line numbers and opinions belong to what the user sees, so that stays until
            // they ask for the new version.
            self.newer = Some(pull);
            return;
        }
        self.show_version(pull, is_other, cx);
    }

    /// The user is doing something that belongs to the version on the screen.
    fn is_in_the_middle(&self, cx: &gpui::App) -> bool {
        let on_line = matches!(self.writing, Some(Writing::Line(_))) && self.is_writing(cx);
        let asks = matches!(self.ask, Some(Ask::Merge { .. } | Ask::Review(_)));
        on_line || asks || self.my_drafts().is_some()
    }

    /// Shows the version that arrived while the user was in the middle of something.
    pub fn show_newer(&mut self, cx: &mut Context<Self>) {
        if self.is_writing(cx) {
            self.finish_first(cx);
            return;
        }
        if let Some(pull) = self.newer.take() {
            self.show_ask(None, cx);
            self.show_version(pull, true, cx);
        }
        cx.notify();
    }

    fn show_version(&mut self, pull: Pull, is_other: bool, cx: &mut Context<Self>) {
        self.newer = None;
        if is_other {
            // It has no text, and its line may be another one now.
            if matches!(self.writing, Some(Writing::Line(_))) {
                self.stop_writing(cx);
            }
            self.show_info(
                "This is a new version: there are new commits, or it goes into another branch.",
            );
        }
        let is_waiting = pull.summary.state == State::Open && pull.merging == Merging::Unknown;
        // The files that were asked for at the same time are for this base.
        if self.commit.is_none()
            && let Some(version) = &mut self.files_of
            && version.base.is_empty()
        {
            version.base = pull.summary.base.clone();
        }
        self.pull = Some(Arc::new(pull));
        self.rescue_writing(cx);
        if self.commit.is_none() {
            self.load_files(cx);
        }
        self.update_rows();
        if is_waiting && self.asks < MOST_ASKS {
            self.asks += 1;
            let number = self.pull_number.number;
            let timer = cx.background_executor().timer(ASK_AGAIN);
            cx.spawn(async move |this, cx| {
                timer.await;
                this.update(cx, |this, cx| {
                    if this.pull_number.number == number {
                        this.load_pull(cx);
                    }
                })
                .ok();
            })
            .detach();
        } else if !is_waiting {
            self.asks = 0;
        }
    }

    /// Somebody may have deleted what is being answered or changed. The text then goes to the
    /// comment below the conversation, where it can be seen.
    fn rescue_writing(&mut self, cx: &mut Context<Self>) {
        let (Some(pull), Some(writing)) = (&self.pull, &self.writing) else {
            return;
        };
        let is_there = match writing {
            Writing::Line(_) => true,
            Writing::Reply(id) => pull.threads.iter().any(|thread| thread.id == *id),
            Writing::Edit(edited) => {
                let plain = pull.events.iter().filter_map(|event| match event {
                    Event::Comment(comment) => Some(comment),
                    _ => None,
                });
                let on_lines = pull.threads.iter().flat_map(|thread| &thread.comments);
                plain.chain(on_lines).any(|comment| comment.id == edited.id)
            }
        };
        if !is_there {
            let old = self.comment.read(cx).text().to_owned();
            let text = format!("{old}\n{}", self.editor.read(cx).text());
            self.comment
                .update(cx, |field, cx| field.set_text(text.trim(), cx));
            self.stop_writing(cx);
        }
    }

    /// Reads the changed files, unless they are here already.
    fn load_files(&mut self, cx: &mut Context<Self>) {
        let (Some(home), Some(wanted)) = (self.home.clone(), self.number) else {
            return;
        };
        let commit = self.commit.clone();
        let version = match (&commit, &self.pull) {
            (Some(commit), _) => [commit.clone(), String::new()],
            (None, Some(pull)) => [pull.head_commit.clone(), pull.summary.base.clone()],
            // The pull request itself is not here yet.
            (None, None) => Default::default(),
        };
        let is_here = self.files_of.as_ref().is_some_and(|files| {
            let is_same = files.commit == version[0]
                || version[0].is_empty()
                // Still on its way. It says its commit when it arrives.
                || (commit.is_none() && files.commit.is_empty());
            files.number == wanted && files.base == version[1] && is_same
        });
        if is_here && !matches!(self.files, FilesState::Failed(_)) {
            return;
        }
        self.files_of = Some(Version {
            number: wanted,
            commit: commit.clone().unwrap_or_default(),
            base: version[1].clone(),
        });
        let (number, cancel) = self.files_number.next();
        self.files = FilesState::Loading;
        let gh = self.gh.clone();
        let work = cx.background_executor().spawn(async move {
            match commit {
                Some(commit) => {
                    let files = gh.commit_files(&home, &commit, &cancel)?;
                    Ok((commit, files))
                }
                None => gh.pull_files(&home, wanted, &cancel),
            }
        });
        cx.spawn(async move |this, cx| {
            let answer = work.await;
            this.update(cx, |this, cx| {
                if this.files_number.number != number {
                    return;
                }
                match answer {
                    Ok((commit, files)) => this.take_files(commit, files, cx),
                    Err(error) => this.files = FilesState::Failed(error.message),
                }
                this.update_rows();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Shows the files, if they are of the same version as the pull request. A comment on
    /// another version's line would end up on the wrong code.
    fn take_files(&mut self, commit: String, files: Vec<File>, cx: &mut Context<Self>) {
        let head = self.pull.as_ref().map(|pull| pull.head_commit.as_str());
        let head = head.filter(|_| self.commit.is_none() && !files.is_empty());
        if head.is_some_and(|head| head != commit) {
            self.files = FilesState::Failed(
                "Somebody has pushed, so these files are of a newer version. Press F5 to read them again.".into(),
            );
            self.misses += 1;
            if self.misses <= 2 {
                self.load_pull(cx);
            }
            return;
        }
        self.misses = 0;
        if let Some(version) = &mut self.files_of {
            // Without files nothing is said, and nothing can be wrong.
            version.commit = match (files.is_empty(), &self.pull) {
                (true, Some(pull)) if self.commit.is_none() => pull.head_commit.clone(),
                _ => commit,
            };
        }
        self.files = FilesState::Ready(Arc::new(files));
    }

    /// Shows only what one commit changed, or with None everything again.
    pub fn show_commit(&mut self, commit: Option<String>, cx: &mut Context<Self>) {
        if self.is_writing(cx) {
            self.finish_first(cx);
            return;
        }
        self.writing = None;
        self.commit = commit;
        self.tab = Tab::Files;
        self.load_files(cx);
        self.update_rows();
        self.file_list.scroll_to(Default::default());
        cx.notify();
    }

    pub fn show_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        self.tab = tab;
        if tab == Tab::Files {
            // Tries again after a failure.
            self.load_files(cx);
        }
        cx.notify();
    }

    /// The window got the focus, or the user asked for it.
    pub fn refresh(&mut self, only_stale: bool, cx: &mut Context<Self>) {
        let old = |at: Option<Instant>| at.is_none_or(|at| at.elapsed() > STALE);
        if self.number.is_some() && (!only_stale || old(self.pulled_at)) {
            self.asks = 0;
            self.misses = 0;
            self.load_pull(cx);
        }
        // Not while several pages are open: the list would jump back to the first.
        let one_page = self.page.pulls.len() <= 40;
        if !only_stale || (one_page && old(self.listed_at)) {
            self.load_list(cx);
        }
    }

    // ---- rows

    fn threads_by_spot(&self) -> HashMap<&Spot, Vec<usize>> {
        let mut found: HashMap<&Spot, Vec<usize>> = HashMap::new();
        for (index, thread) in self
            .pull
            .iter()
            .flat_map(|pull| pull.threads.iter().enumerate())
        {
            if let Some(spot) = &thread.spot {
                found.entry(spot).or_default().push(index);
            }
        }
        found
    }

    /// Works out what the two long lists show. Call it when anything in them changes.
    fn update_rows(&mut self) {
        let talk = self.talk_rows_now();
        update_list(&self.talk_list, self.talk_rows.len(), talk.len());
        self.talk_rows = talk;
        let files = self.file_rows_now();
        update_list(&self.file_list, self.file_rows.len(), files.len());
        self.file_rows = files;
    }

    fn talk_rows_now(&self) -> Vec<TalkRow> {
        let Some(pull) = &self.pull else {
            return Vec::new();
        };
        let mut rows = vec![TalkRow::Body];
        let mut shown = HashSet::new();
        for (index, event) in pull.events.iter().enumerate() {
            rows.push(TalkRow::Event(index));
            if let Event::Review { id, .. } = event {
                for (index, thread) in pull.threads.iter().enumerate() {
                    if thread.review == *id && shown.insert(index) {
                        rows.push(TalkRow::Thread(index));
                    }
                }
            }
        }
        let rest = (0..pull.threads.len()).filter(|index| !shown.contains(index));
        rows.extend(rest.map(TalkRow::Thread));
        rows.push(TalkRow::End);
        rows
    }

    fn file_rows_now(&self) -> Vec<FileRow> {
        let FilesState::Ready(files) = &self.files else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        let whole = self.commit.is_none();
        let threads = if whole {
            self.threads_by_spot()
        } else {
            HashMap::new()
        };
        let drafts = self.my_drafts().filter(|_| whole);
        // Line numbers mean nothing in another version.
        let is_old = drafts.is_some_and(|drafts| {
            let head = self.pull.as_ref().map(|pull| &pull.head_commit);
            head != Some(&drafts.commit)
        });
        let mut placed = HashSet::new();
        let written = match &self.writing {
            Some(Writing::Line(spot)) if whole => Some(spot),
            _ => None,
        };
        for (index, file) in files.iter().enumerate() {
            rows.push(FileRow::Head(index));
            if self.folded.contains(&file.path) {
                continue;
            }
            for (at, line) in file.lines.iter().enumerate() {
                rows.push(FileRow::Line(index, at));
                let Some(spot) = Spot::of(&file.path, line) else {
                    continue;
                };
                let here = threads.get(&spot).into_iter().flatten();
                rows.extend(here.map(|thread| FileRow::Thread(*thread)));
                for (index, draft) in drafts
                    .iter()
                    .flat_map(|drafts| drafts.list.iter().enumerate())
                {
                    if draft.spot == spot && !is_old {
                        placed.insert(index);
                        rows.push(FileRow::Draft(index));
                    }
                }
                if written == Some(&spot) {
                    rows.push(FileRow::Editor);
                }
            }
        }
        // They are sent with the review, so they have to be seen.
        let waiting = drafts.iter().flat_map(|drafts| drafts.list.iter());
        let lost = waiting.enumerate().filter(|(index, draft)| {
            !placed.contains(index) && (is_old || !self.folded.contains(&draft.spot.path))
        });
        let lost: Vec<FileRow> = lost.map(|(index, _)| FileRow::Draft(index)).collect();
        rows.splice(0..0, lost);
        if written.is_some() && !rows.contains(&FileRow::Editor) {
            rows.insert(0, FileRow::Editor);
        }
        rows
    }

    pub fn fold(&mut self, path: &str, cx: &mut Context<Self>) {
        let writes_here = matches!(&self.writing, Some(Writing::Line(spot)) if spot.path == path);
        if writes_here && self.is_writing(cx) {
            self.finish_first(cx);
            return;
        }
        if !self.folded.remove(path) {
            self.folded.insert(path.to_owned());
        }
        self.update_rows();
        cx.notify();
    }

    pub fn go_to_file(&mut self, file: usize, cx: &mut Context<Self>) {
        let mut rows = self.file_rows.iter();
        if let Some(row) = rows.position(|row| *row == FileRow::Head(file)) {
            self.file_list.scroll_to(gpui::ListOffset {
                item_ix: row,
                offset_in_item: px(0.0),
            });
        }
        cx.notify();
    }

    /// Shows these files in place of the real ones. For measuring.
    pub fn show_files(&mut self, files: Arc<Vec<File>>, cx: &mut Context<Self>) {
        self.files_number.next();
        self.files = FilesState::Ready(files);
        self.update_rows();
        cx.notify();
    }

    /// Scrolls the changes to a row.
    pub fn go_to_row(&mut self, row: usize, cx: &mut Context<Self>) {
        self.file_list.scroll_to(gpui::ListOffset {
            item_ix: row,
            offset_in_item: px(0.0),
        });
        cx.notify();
    }

    /// Shows a thread at its line in the changes.
    pub fn go_to_thread(&mut self, thread: usize, cx: &mut Context<Self>) {
        let spot = self.pull.as_ref().and_then(|pull| {
            let thread = pull.threads.get(thread)?;
            thread.spot.clone()
        });
        let Some(spot) = spot else { return };
        if self.commit.is_some() {
            self.show_commit(None, cx);
        }
        self.show_tab(Tab::Files, cx);
        if self.folded.remove(&spot.path) {
            self.update_rows();
        }
        let mut rows = self.file_rows.iter();
        if let Some(row) = rows.position(|row| *row == FileRow::Thread(thread)) {
            self.file_list.scroll_to(gpui::ListOffset {
                // With the line and a bit of code above it.
                item_ix: row.saturating_sub(6),
                offset_in_item: px(0.0),
            });
        }
    }

    // ---- writing

    pub fn my_drafts(&self) -> Option<&Drafts> {
        self.drafts
            .get(&self.number?)
            .filter(|drafts| !drafts.list.is_empty())
    }

    /// There is text in the small editor.
    fn is_writing(&self, cx: &gpui::App) -> bool {
        self.writing.is_some() && !self.editor.read(cx).text().trim().is_empty()
    }

    fn finish_first(&mut self, cx: &mut Context<Self>) {
        self.show_info("Send or cancel the comment you are writing first.");
        cx.notify();
    }

    pub fn write(&mut self, writing: Writing, window: &mut Window, cx: &mut Context<Self>) {
        if self.writing.as_ref() != Some(&writing) {
            if self.is_writing(cx) && !self.is_unchanged_edit(cx) {
                self.finish_first(cx);
                return;
            }
            let text = match &writing {
                Writing::Edit(comment) => comment.body.clone(),
                _ => String::new(),
            };
            self.editor.update(cx, |field, cx| field.set_text(text, cx));
            self.writing = Some(writing);
            self.update_rows();
        }
        self.editor.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn is_unchanged_edit(&self, cx: &gpui::App) -> bool {
        matches!(&self.writing, Some(Writing::Edit(comment))
            if comment.body == self.editor.read(cx).text())
    }

    pub fn stop_writing(&mut self, cx: &mut Context<Self>) {
        self.writing = None;
        self.editor.update(cx, |field, cx| field.clear(cx));
        self.update_rows();
        cx.notify();
    }

    /// Sends what is in the small editor. `wait` keeps a comment on a line for the review.
    pub fn send_writing(&mut self, wait: bool, cx: &mut Context<Self>) {
        let body = self.editor.read(cx).text().trim().to_owned();
        let (Some(writing), Some(pull)) = (self.writing.clone(), self.pull.clone()) else {
            return;
        };
        if body.is_empty() {
            return;
        }
        let (sent, sent_text) = (writing.clone(), body.clone());
        let done = move |this: &mut Self, cx: &mut Context<Self>| {
            // The user may be writing something else by now, or have gone on typing.
            if this.writing.as_ref() == Some(&sent) {
                let rest = this.editor.read(cx).text().trim().to_owned();
                if rest == sent_text {
                    this.stop_writing(cx);
                } else if let Some(rest) = rest.strip_prefix(&sent_text) {
                    let rest = rest.trim_start().to_owned();
                    this.editor.update(cx, |field, cx| field.set_text(rest, cx));
                }
            }
        };
        match writing {
            // One comment more for a review that has begun, unless it is sent on its own.
            Writing::Line(spot) if wait => self.add_draft(Draft { spot, body }, cx),
            Writing::Line(spot) => {
                let draft = Draft { spot, body };
                self.act(
                    "Sending the comment",
                    move |gh, home| gh.comment_line(home, &pull, &draft),
                    move |this, (), cx| done(this, cx),
                    cx,
                );
            }
            Writing::Reply(thread) => self.act(
                "Sending the answer",
                move |gh, _| gh.reply(&thread, &body),
                move |this, is_seen, cx| {
                    done(this, cx);
                    if !is_seen {
                        this.show_info("Only you can see this answer for now: GitHub put it into the review that you began on the website. Send that review there.");
                    }
                },
                cx,
            ),
            Writing::Edit(comment) => self.act(
                "Changing the comment",
                move |gh, _| gh.edit_comment(&comment, &body),
                move |this, (), cx| done(this, cx),
                cx,
            ),
        }
    }

    fn add_draft(&mut self, draft: Draft, cx: &mut Context<Self>) {
        let (Some(number), Some(pull)) = (self.number, &self.pull) else {
            return;
        };
        let commit = pull.head_commit.clone();
        let drafts = self.drafts.entry(number).or_default();
        if drafts.list.is_empty() {
            drafts.commit = commit;
        } else if drafts.commit != commit {
            self.show_info(
                "There are new commits since you began this review. Send or drop it, then begin a new one.",
            );
            cx.notify();
            return;
        }
        drafts.list.push(draft);
        self.stop_writing(cx);
    }

    pub fn drop_draft(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(drafts) = self.number.and_then(|number| self.drafts.get_mut(&number))
            && index < drafts.list.len()
        {
            drafts.list.remove(index);
        }
        self.update_rows();
        cx.notify();
    }

    pub fn send_comment(&mut self, cx: &mut Context<Self>) {
        let body = self.comment.read(cx).text().trim().to_owned();
        let Some(number) = self.number.filter(|_| !body.is_empty()) else {
            return;
        };
        let sent = body.clone();
        self.act(
            "Sending the comment",
            move |gh, home| gh.comment(home, number, &body),
            move |this, (), cx| {
                // Only what was sent goes: the user may have gone on typing.
                let rest = |text: &str| {
                    let rest = text.trim().strip_prefix(&sent);
                    rest.map(|rest| rest.trim_start().to_owned())
                };
                if this.number == Some(number) {
                    if let Some(rest) = rest(this.comment.read(cx).text()) {
                        this.comment
                            .update(cx, |field, cx| field.set_text(rest, cx));
                    }
                } else if let Some(rest) = this.unsent.get(&number).and_then(|text| rest(text)) {
                    this.unsent.remove(&number);
                    if !rest.is_empty() {
                        this.unsent.insert(number, rest);
                    }
                }
            },
            cx,
        );
    }

    // ---- doing something

    /// Changes one thing on GitHub, then reads the pull request and the list again.
    fn act<T: Send + 'static>(
        &mut self,
        what: &str,
        work: impl FnOnce(&Gh, &Home) -> Result<T> + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if let Some(busy) = &self.busy {
            let text = format!("One thing at a time: {busy}…");
            self.show_info(text);
            cx.notify();
            return;
        }
        let Some(home) = self.home.clone() else {
            return;
        };
        self.notice = None;
        self.busy = Some(what.to_owned());
        cx.notify();
        let gh = self.gh.clone();
        let work = cx
            .background_executor()
            .spawn(async move { work(&gh, &home) });
        cx.spawn(async move |this, cx| {
            let answer = work.await;
            this.update(cx, |this, cx| {
                this.busy = None;
                match answer {
                    Ok(answer) => then(this, answer, cx),
                    Err(error) => this.show_error(error),
                }
                // Also after a failure: usually something had changed.
                this.asks = 0;
                this.load_pull(cx);
                this.load_list(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn show_error(&mut self, error: Error) {
        if error.problem != Problem::Cancelled {
            self.notice = Some(Notice {
                text: error.message,
                error: true,
            });
        }
    }

    fn show_info(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice {
            text: text.into(),
            error: false,
        });
    }

    pub fn resolve(&mut self, thread: &Thread, cx: &mut Context<Self>) {
        let (id, resolved) = (thread.id.clone(), !thread.resolved);
        self.act(
            if resolved {
                "Resolving"
            } else {
                "Opening the thread again"
            },
            move |gh, _| gh.resolve(&id, resolved),
            |_, (), _| {},
            cx,
        );
    }

    pub fn set_draft(&mut self, draft: bool, cx: &mut Context<Self>) {
        let Some(pull) = self.pull.clone() else {
            return;
        };
        self.act(
            if draft {
                "Making it a draft"
            } else {
                "Marking it as ready"
            },
            move |gh, _| gh.set_draft(&pull, draft),
            |_, (), _| {},
            cx,
        );
    }

    pub fn reopen(&mut self, cx: &mut Context<Self>) {
        let Some(number) = self.number else { return };
        self.act(
            "Opening it again",
            move |gh, home| gh.set_open(home, number, true),
            |_, (), _| {},
            cx,
        );
    }

    pub fn update_head(&mut self, cx: &mut Context<Self>) {
        let Some(pull) = self.pull.clone() else {
            return;
        };
        self.act(
            "Updating the branch",
            move |gh, home| gh.update_head(home, &pull),
            |_, (), _| {},
            cx,
        );
    }

    pub fn stop_auto_merge(&mut self, cx: &mut Context<Self>) {
        let Some(pull) = self.pull.clone() else {
            return;
        };
        self.act(
            "Turning auto-merge off",
            move |gh, _| gh.stop_merge_later(&pull),
            |_, (), _| {},
            cx,
        );
    }

    /// Puts one label or person on the pull request, or takes it off.
    pub fn toggle(&mut self, pick: Pick, name: String, on: bool, cx: &mut Context<Self>) {
        let Some(number) = self.number else { return };
        self.act(
            "Changing it",
            move |gh, home| match pick {
                Pick::Labels => gh.set_label(home, number, &name, on),
                Pick::Assignees => gh.set_assignee(home, number, &name, on),
                Pick::Reviewers => gh.set_asked(home, number, &name, on),
                Pick::Base if on => gh.set_base(home, number, &name),
                Pick::Base => Ok(()),
            },
            |_, (), _| {},
            cx,
        );
    }

    // ---- questions

    /// The usual way to merge here.
    pub fn usual_way(&self) -> Option<Way> {
        self.home.as_ref()?.ways.first().copied()
    }

    pub fn ask_merge(&mut self, way: Way, later: bool, cx: &mut Context<Self>) {
        if self.pull.is_some() {
            self.show_ask(Some(Ask::Merge { way, later }), cx);
        }
    }

    pub fn ask_review(&mut self, verdict: Verdict, cx: &mut Context<Self>) {
        if self.is_writing(cx) {
            self.finish_first(cx);
            return;
        }
        self.show_ask(Some(Ask::Review(verdict)), cx);
    }

    pub fn ask_edit(&mut self, cx: &mut Context<Self>) {
        let Some(pull) = self.pull.clone() else {
            return;
        };
        let body = pull.body.replace("\r\n", "\n");
        let was = [pull.summary.title.clone(), body];
        self.show_ask(Some(Ask::Edit { was }), cx);
    }

    /// Asks what a new pull request should say. `head` is the branch that is checked out.
    pub fn ask_new(&mut self, head: Option<String>, cx: &mut Context<Self>) {
        let Some(home) = &self.home else { return };
        // It was about something else.
        self.notice = None;
        let base = home.default_branch.clone();
        let head = head.filter(|head| *head != base).unwrap_or_default();
        let new = Ask::New {
            base,
            head,
            draft: false,
        };
        self.show_ask(Some(new), cx);
        self.read_for_ask(
            |ask| matches!(ask, Ask::New { .. }),
            |gh, home, cancel| gh.branches(home, cancel),
            |this, branches| {
                // A branch that is not pushed yet can't be used.
                if let Some(Ask::New { head, .. }) = &mut this.ask
                    && !branches.contains(head)
                {
                    head.clear();
                }
                this.branches = Some(Arc::new(branches));
            },
            cx,
        );
    }

    /// What the current branch still has to send before a new pull request has all of it.
    pub fn to_push(&self) -> Option<&Unpushed> {
        let Some(Ask::New { base, head, .. }) = &self.ask else {
            return None;
        };
        let branches = self.branches.as_ref()?;
        self.unpushed.as_ref().filter(|unpushed| {
            let name = &unpushed.branch;
            let is_there = branches.contains(name);
            let is_meant = head.is_empty() || head == name;
            name != base && is_meant && (unpushed.commits.is_some() || !is_there)
        })
    }

    /// The branch was pushed, as `there`, so a new pull request can be made from it.
    pub fn pushed(&mut self, branch: &str, there: String, cx: &mut Context<Self>) {
        if self.unpushed.as_ref().is_none_or(|u| u.branch != branch) {
            return;
        }
        self.unpushed = None;
        if let Some(branches) = &mut self.branches
            && !branches.contains(&there)
        {
            Arc::make_mut(branches).push(there.clone());
        }
        if let Some(Ask::New { head, .. }) = &mut self.ask
            && head.is_empty()
        {
            *head = there;
        }
        cx.notify();
    }

    pub fn ask_pick(&mut self, pick: Pick, cx: &mut Context<Self>) {
        self.show_ask(Some(Ask::Pick(pick)), cx);
        if pick == Pick::Base {
            self.read_for_ask(
                |ask| matches!(ask, Ask::Pick(Pick::Base)),
                |gh, home, cancel| gh.branches(home, cancel),
                |this, branches| this.branches = Some(Arc::new(branches)),
                cx,
            );
            return;
        }
        self.read_for_ask(
            |ask| matches!(ask, Ask::Pick(_)),
            |gh, home, cancel| gh.choices(home, cancel),
            |this, choices| this.choices = Some(Arc::new(choices)),
            cx,
        );
    }

    /// Reads what a question has to choose from. `is_for` tells which question that is.
    fn read_for_ask<T: Send + 'static>(
        &mut self,
        is_for: fn(&Ask) -> bool,
        work: impl FnOnce(&Gh, &Home, &gitnewton_core::git::Cancel) -> Result<T> + Send + 'static,
        then: impl FnOnce(&mut Self, T) + 'static,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        let Some(home) = self.home.clone() else {
            return;
        };
        let gh = self.gh.clone();
        let work = cx
            .background_executor()
            .spawn(async move { work(&gh, &home, &Default::default()) });
        cx.spawn(async move |this, cx| {
            let answer = work.await;
            this.update(cx, |this, cx| {
                match answer {
                    Ok(answer) => then(this, answer),
                    Err(error) => {
                        // Another question may be open by now.
                        if this.ask.as_ref().is_some_and(is_for) {
                            this.show_ask(None, cx);
                        }
                        this.show_error(error);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Opens a question, or closes the open one. What was typed into that is kept for when it
    /// is asked again.
    pub fn show_ask(&mut self, ask: Option<Ask>, cx: &mut Context<Self>) {
        if let Some(key) = self.text_key() {
            let typed = self.typed(cx);
            if typed == self.began_with {
                self.kept.remove(&key);
            } else {
                self.kept.insert(key, typed);
            }
        }
        self.ask = ask;
        if let Some(key) = self.text_key() {
            self.began_with = self.first_words();
            let kept = self.kept.get(&key).cloned();
            let [title, body] = kept.unwrap_or_else(|| self.began_with.clone());
            self.title.update(cx, |field, cx| field.set_text(title, cx));
            self.body.update(cx, |field, cx| field.set_text(body, cx));
        }
        cx.notify();
    }

    /// Where the text of the open question is kept, if it asks for one.
    fn text_key(&self) -> Option<(u64, Text)> {
        let text = self.ask.as_ref()?.text()?;
        let number = if text == Text::New { 0 } else { self.number? };
        Some((number, text))
    }

    fn typed(&self, cx: &gpui::App) -> Words {
        [&self.title, &self.body].map(|field| field.read(cx).text().to_owned())
    }

    /// What the open question suggests.
    fn first_words(&self) -> Words {
        match (&self.ask, &self.pull) {
            (Some(Ask::Merge { way, .. }), Some(pull)) => merge_message(pull, *way),
            (Some(Ask::Edit { was }), _) => was.clone(),
            (Some(Ask::New { head, .. }), _) => [title_from(head), String::new()],
            _ => Words::default(),
        }
    }

    /// GitHub has done what a question was about: it closes, unless it is another one by now.
    fn answered(&mut self, number: u64, ask: &Ask, sent: &Words, cx: &mut Context<Self>) {
        let is_new = matches!(ask, Ask::New { .. });
        let key = ask
            .text()
            .map(|text| (if is_new { 0 } else { number }, text));
        let is_open = match key {
            Some(_) => self.text_key() == key,
            None => self.number == Some(number) && self.ask.as_ref() == Some(ask),
        };
        if is_open {
            let went_on = key.is_some() && self.typed(cx) != *sent;
            if !went_on {
                self.began_with = sent.clone();
            }
            self.show_ask(None, cx);
        } else if let Some(key) = key
            && self.kept.get(&key) == Some(sent)
        {
            self.kept.remove(&key);
        }
    }

    /// There is text here that nobody has got yet.
    pub fn has_unsent(&self, cx: &gpui::App) -> bool {
        let typed_now = self.text_key().is_some() && self.typed(cx) != self.began_with;
        typed_now
            || !self.kept.is_empty()
            || !self.unsent.is_empty()
            || self.drafts.values().any(|drafts| !drafts.list.is_empty())
            || !self.comment.read(cx).text().trim().is_empty()
            || (self.is_writing(cx) && !self.is_unchanged_edit(cx))
    }

    /// Why the answer to the question can't be yes right now.
    pub fn cannot_confirm(&self, cx: &gpui::App) -> Option<&'static str> {
        let title = self.title.read(cx).text().trim().is_empty();
        let body = self.body.read(cx).text().trim().is_empty();
        let drafts = self.my_drafts().is_some();
        match self.ask.as_ref()? {
            _ if self.busy.is_some() => Some("Something else is still running"),
            // Nobody should agree to a version they have not seen.
            Ask::Merge { .. } | Ask::Review(Verdict::Approve) if self.newer.is_some() => {
                Some("There is a new version. Close this and look at it first.")
            }
            Ask::Merge { way, .. } if *way != Way::Rebase && title => Some("It needs a title"),
            Ask::Edit { .. } if title => Some("It needs a title"),
            Ask::Review(Verdict::ChangesWanted) if body => Some("Say what should change"),
            Ask::Review(Verdict::Comment) if body && !drafts => {
                Some("Write something, or comment on lines first")
            }
            Ask::New { head, .. } if head.is_empty() => {
                Some("Pick the branch with your changes. It has to be pushed.")
            }
            Ask::New { head, base, .. } if head == base => Some("Pick two different branches"),
            Ask::New { .. } if title => Some("It needs a title"),
            _ => None,
        }
    }

    /// The user has read the question and said yes.
    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.cannot_confirm(cx).is_some() {
            return;
        }
        let Some(ask) = self.ask.clone() else { return };
        let sent = self.typed(cx);
        let title = sent[0].trim().to_owned();
        let body = sent[1].trim().to_owned();
        let asked = ask.clone();
        if let Ask::New { base, head, draft } = ask {
            let new = New {
                base,
                head,
                title,
                body,
                draft,
            };
            self.act(
                "Making the pull request",
                move |gh, home| gh.create(home, &new),
                move |this, number, cx| {
                    let waits = matches!(this.ask, Some(Ask::New { .. }));
                    this.answered(0, &asked, &sent, cx);
                    if waits {
                        this.open_pull(number, cx);
                    } else {
                        this.show_info(format!("Made #{number}"));
                    }
                },
                cx,
            );
            return;
        }
        let (Some(pull), Some(number)) = (self.pull.clone(), self.number) else {
            return;
        };
        // The question stays open until GitHub said yes, so no text is lost.
        let close = move |this: &mut Self, cx: &mut Context<Self>| {
            this.answered(number, &asked, &sent, cx);
        };
        match ask {
            Ask::Merge { way, later: false } => self.act(
                "Merging",
                move |gh, home| gh.merge(home, &pull, way, &title, &body),
                move |this, (), cx| {
                    close(this, cx);
                    this.show_info(format!("Merged #{number}"));
                    cx.emit(PullsEvent::Merged);
                },
                cx,
            ),
            Ask::Merge { way, later: true } => self.act(
                "Turning auto-merge on",
                move |gh, _| gh.merge_later(&pull, way, &title, &body),
                move |this, (), cx| close(this, cx),
                cx,
            ),
            Ask::Review(verdict) => {
                let drafts = self.my_drafts().cloned().unwrap_or(Drafts {
                    commit: pull.head_commit.clone(),
                    list: Vec::new(),
                });
                self.act(
                    "Sending the review",
                    move |gh, home| {
                        let Drafts { commit, list } = &drafts;
                        gh.review(home, number, commit, verdict, &body, list)
                    },
                    move |this, (), cx| {
                        close(this, cx);
                        this.drafts.remove(&number);
                        this.update_rows();
                    },
                    cx,
                );
            }
            Ask::Close => self.act(
                "Closing it",
                move |gh, home| gh.set_open(home, number, false),
                move |this, (), cx| close(this, cx),
                cx,
            ),
            Ask::DeleteComment(comment) => self.act(
                "Deleting the comment",
                move |gh, _| gh.delete_comment(&comment),
                move |this, (), cx| close(this, cx),
                cx,
            ),
            Ask::DeleteDrafts => {
                self.drafts.remove(&number);
                self.update_rows();
                self.show_ask(None, cx);
            }
            Ask::DeleteBranch => self.act(
                "Deleting the branch",
                move |gh, _| gh.delete_head(&pull),
                move |this, (), cx| {
                    close(this, cx);
                    cx.emit(PullsEvent::BranchDeleted);
                },
                cx,
            ),
            Ask::Edit { was } => self.act(
                "Changing it",
                move |gh, home| {
                    let was = [was[0].as_str(), was[1].as_str()];
                    gh.edit(home, number, was, [&title, &body])
                },
                move |this, (), cx| close(this, cx),
                cx,
            ),
            Ask::Pick(_) | Ask::New { .. } => {}
        }
    }

    /// Escape: closes the front-most thing. Returns whether there was one.
    pub fn step_back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.ask.is_some() {
            self.show_ask(None, cx);
        } else if self.notice.take().is_some() {
        } else if self.writing.is_some() {
            if self.is_writing(cx) && !self.is_unchanged_edit(cx) {
                self.finish_first(cx);
            } else {
                self.stop_writing(cx);
            }
        } else if self.number.is_some() {
            self.back_to_list(cx);
        } else {
            return false;
        }
        cx.notify();
        true
    }
}

/// Tells a long list that its rows changed, and keeps its place.
fn update_list(list: &ListState, before: usize, now: usize) {
    let place = list.logical_scroll_top();
    list.splice(0..before, now);
    list.scroll_to(place);
}

/// What GitHub would write for the commit.
fn merge_message(pull: &Pull, way: Way) -> Words {
    let Summary { number, title, .. } = &pull.summary;
    match way {
        Way::Merge => {
            let owner = pull.head_repo.split('/').next().unwrap_or("");
            let from = format!("{owner}/{}", pull.summary.head);
            let from = from.trim_start_matches('/');
            [
                format!("Merge pull request #{number} from {from}"),
                title.clone(),
            ]
        }
        Way::Squash => {
            let messages = pull.commits.iter().map(|commit| &commit.message);
            let body = match pull.commits.len() {
                0 | 1 => String::new(),
                _ => messages
                    .map(|message| format!("* {}", message.trim()))
                    .collect::<Vec<_>>()
                    .join("\n\n"),
            };
            [format!("{title} (#{number})"), body.replace("\r\n", "\n")]
        }
        Way::Rebase => Default::default(),
    }
}

/// `add-dark-mode` is a fair first guess for a title.
fn title_from(branch: &str) -> String {
    let words = branch.rsplit('/').next().unwrap_or("");
    let words = words.replace(['-', '_'], " ");
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + letters.as_str()
    })
}

pub(crate) fn short_path(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

pub(crate) fn side_word(side: Side) -> &'static str {
    match side {
        Side::Old => "old line",
        Side::New => "line",
    }
}

impl Render for Pulls {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A field that is not shown any more must not keep the keyboard, or keys such as
        // Escape would go nowhere.
        let talks = self.number.is_some() && self.tab == Tab::Talk;
        let hidden = [
            (&self.editor, self.writing.is_none()),
            (&self.title, self.ask.is_none()),
            (&self.body, self.ask.is_none()),
            (&self.comment, !talks),
            (&self.search, self.number.is_some()),
        ];
        let lost = hidden
            .into_iter()
            .any(|(field, hidden)| hidden && field.focus_handle(cx).is_focused(window));
        if lost {
            self.focus.focus(window, cx);
        }
        div()
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .child(if self.number.is_some() {
                self.pull_view(cx).into_any_element()
            } else {
                self.list_view(cx).into_any_element()
            })
            .children(self.question(cx))
            .children(self.pulls_notice(cx))
    }
}

impl Pulls {
    /// Whether the keyboard is somewhere in here.
    pub(crate) fn has_keyboard(&self, window: &Window, cx: &gpui::App) -> bool {
        let fields = [
            &self.editor,
            &self.title,
            &self.body,
            &self.comment,
            &self.search,
        ];
        self.focus.is_focused(window)
            || fields
                .into_iter()
                .any(|field| field.focus_handle(cx).is_focused(window))
    }

    fn pulls_notice(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (text, error) = match (&self.notice, &self.busy) {
            (Some(notice), _) => (notice.text.clone(), notice.error),
            (None, Some(busy)) => (format!("{busy}…"), false),
            _ => return None,
        };
        let row = div()
            .occlude()
            .max_w(px(620.0))
            .pl(px(18.0))
            .pr(px(10.0))
            .py(px(8.0))
            .flex()
            .items_center()
            .gap(px(12.0))
            .rounded(px(18.0))
            .shadow(crate::parts::shadow())
            .bg(if error { rgb(0x4a2421) } else { rgb(0x343943) })
            .child(
                div()
                    .id("pulls notice")
                    .flex_1()
                    .min_w_0()
                    .max_h(px(220.0))
                    .overflow_y_scroll()
                    .font_weight(FontWeight::MEDIUM)
                    .child(SharedString::from(text)),
            )
            .when(self.notice.is_some(), |row| {
                row.child(quiet_button(
                    "pulls ok",
                    "OK",
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.notice = None;
                        cx.notify();
                    }),
                ))
            });
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(8.0))
                .flex()
                .justify_center()
                .child(row),
        )
    }
}
