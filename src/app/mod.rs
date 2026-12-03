//! The application: its state, messages, `update` and `view`.
//!
//! iced apps follow the Elm architecture. Mapped to React: [`App`] is the
//! state, [`Message`] is an action, `App::update` is the reducer and returns a
//! `Task` (an effect), and `App::view` renders.
//!
//! This module holds the state types and helpers every part shares. Each
//! submodule adds an `impl App` block for one area:
//!
//! | Module | Area |
//! | --- | --- |
//! | `update` | `App::update`, which hands each message to a handler |
//! | `auto_refresh` | Refreshing on window focus and when Git metadata changes |
//! | `projects` | Bookmarks, refreshing worktrees from Git, display names |
//! | `pull_requests` | PR badge lookups (one `gh pr list` per project) |
//! | `sessions` | tmux session activity badges |
//! | `terminal_pane` | The embedded terminal's connection state |
//! | `unavailable` | The list of a project's unavailable worktrees |
//! | `creation` | The New Project / New Worktree form (a nested component) |
//! | `managed` | Managed worktrees: the agent pane and its bridge sessions |
//! | `sidebar` | Sidebar state and view |
//! | `reorderable` | Sidebar drag-and-drop for projects and worktrees |
//! | `view` | The window layout, workspace and worktree header |
//! | `widgets` | Small shared view helpers |
//! | `perf` | Hooks for the keystroke-latency harness (`--features perf` only) |
//!
//! Rust privacy is per module: private fields of `App` are visible here and in
//! every submodule, while items defined *in* a submodule need `pub(super)` to
//! be seen here or in a sibling.

mod auto_refresh;
mod cleanup;
mod creation;
mod managed;
#[cfg(feature = "perf")]
mod perf;
mod projects;
mod pull_requests;
mod reorderable;
mod row_badge;
mod sessions;
mod sidebar;
mod terminal_pane;
mod unavailable;
mod update;
mod view;
mod widgets;

#[cfg(test)]
mod tests;

use crate::{
    actions::DirectoryAction,
    config::{ProjectBookmark, Store},
    create::{self, ProjectChoice},
    git::{Checkout, Worktree},
    pull_request::PullRequest,
    settings,
    style::Corners,
    terminal::Console,
    terminal_config::Preferences,
    theme::{self, Palette},
    tmux::SessionActivity,
    watch::Fingerprint,
};
use iced::{Subscription, Task};
use iced_term::settings::BackendSettings;
use managed::Managed;
pub use managed::ManagedMessage;
use projects::RefreshKind;
pub use reorderable::Slot;
use sessions::Session;
use sidebar::SidebarPreview;
pub use sidebar::SidebarZone;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use terminal_pane::{Connection, ConsoleState};

// Brought into scope for the tests (`use super::*`), which predate the split.
#[cfg(test)]
use {
    crate::{git, pull_request},
    sidebar::WorktreeIcon,
    std::path::Path,
    widgets::{MenuTarget, menu_actions},
};

const WORKTREE_NAME_INPUT: &str = "worktree-name-input";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ProjectId(usize);

#[derive(Clone, Copy, Debug)]
pub enum PickMode {
    Add,
    Replace(ProjectId),
    CreateParent,
}

pub struct App {
    store: Option<Store>,
    projects: Vec<Project>,
    selection: Option<Selection>,
    next_project_id: usize,
    next_refresh_id: usize,
    /// The Git metadata check in flight, if any (see `auto_refresh`).
    watch_request: Option<u64>,
    next_watch_id: u64,
    /// The tmux session poll in flight, if any (see `sessions`).
    session_request: Option<u64>,
    next_session_request: u64,
    /// True while an idle-session cleanup runs, so sweeps never overlap (see `cleanup`).
    sweeping_sessions: bool,
    next_console_id: u64,
    pr_request_id: u64,
    console: ConsoleState,
    /// Hidden terminals of recently viewed worktrees, still attached to their
    /// tmux sessions, least recently viewed first (see `terminal_pane`).
    warm: Vec<Box<Console>>,
    /// The pane size the terminal was last laid out at, for warm terminals.
    terminal_size: Option<iced::Size>,
    /// Whether the launch-time warm-up has run.
    warmed_at_launch: bool,
    terminal_preferences: Preferences,
    window_scale: f32,
    /// Rounding for panels in the window's bottom corners (macOS only).
    window_corners: Corners,
    pending_confirmation: Option<Confirmation>,
    sidebar_visible: bool,
    sidebar_preview: SidebarPreview,
    sidebar_width: f32,
    /// Whether the sidebar edge is being dragged (see `sidebar_drag`).
    sidebar_resizing: bool,
    picking: bool,
    creation: Option<create::Draft>,
    worktree_name_draft: Option<RenameDraft>,
    notice: Option<String>,
    /// The saved theme.
    palette: Palette,
    theme_store: Option<theme::Store>,
    /// The open Settings modal and its unsaved edits.
    settings: Option<settings::Draft>,
    /// The project whose unavailable worktrees are listed in a modal, if any.
    unavailable_list: Option<ProjectId>,
    /// Managed worktrees: the agent bridge, model lists and conversations.
    managed: Managed,
}

struct Project {
    id: ProjectId,
    checkout: Checkout,
    worktree_names: BTreeMap<PathBuf, String>,
    /// Worktrees that show a managed agent instead of a terminal.
    managed: BTreeSet<PathBuf>,
    /// The worktree order the user dragged into, top first (see
    /// `Project::ordered_worktrees`).
    worktree_order: Vec<PathBuf>,
    expanded: bool,
    /// Lists every worktree instead of the first `WORKTREE_LIMIT` (not saved).
    show_all_worktrees: bool,
    refresh_id: Option<usize>,
    /// Why the refresh in flight runs; decides which PRs it looks up again.
    refresh_kind: RefreshKind,
    /// The last Git metadata fingerprint seen, to detect outside changes.
    fingerprint: Option<Fingerprint>,
    /// The last worktree list Git returned successfully. `None` until the
    /// first refresh succeeds (or after the anchor is replaced).
    inventory: Option<Vec<Worktree>>,
    /// Why the latest refresh failed. The last good `inventory` is kept, so a
    /// transient Git error doesn't make the selected worktree look deleted.
    refresh_error: Option<String>,
    pull_requests: crate::pull_request::Badges,
    /// tmux sessions of this project's worktrees, from the latest poll.
    sessions: BTreeMap<PathBuf, Session>,
    open_after_refresh: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    project: ProjectId,
    worktree: Option<PathBuf>,
}

#[derive(Clone)]
struct RenameDraft {
    target: Selection,
    input: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirmation {
    Quit,
    RemoveProject(ProjectId),
    /// Close the tmux session of the terminal on screen, by its console id.
    CloseSession(u64),
}

#[derive(Debug, Clone)]
pub enum Message {
    Pick(PickMode),
    FolderPicked(PickMode, Option<PathBuf>),
    Discovered(PickMode, Result<Checkout, String>),
    ProjectChoice(ProjectChoice),
    NewWorktree(ProjectId),
    /// An edit in the New Project / New Worktree form.
    Creation(create::Message),
    ProjectCreated(Result<Checkout, String>),
    WorktreeCreated(ProjectId, Result<PathBuf, String>),
    /// Branches the New Worktree form can check out, for that project.
    BranchesListed(ProjectId, Result<Vec<crate::git::BranchRef>, String>),
    /// Open pull requests the New Worktree form can check out, for that project.
    OpenPullRequestsListed(ProjectId, Result<Vec<crate::pull_request::Open>, String>),
    Refresh,
    /// The window gained focus: refresh automatically.
    WindowFocused,
    /// Time to check Git metadata for outside changes.
    WatchTick,
    /// Fingerprints from a `WatchTick` check, tagged with its request id.
    Watched(u64, Vec<(ProjectId, Fingerprint)>),
    /// Time to poll tmux for session activity.
    SessionPollTick,
    /// Session activity from a `SessionPollTick` poll, tagged with its request id.
    SessionsPolled(u64, Vec<((ProjectId, PathBuf), SessionActivity)>),
    /// Time to close idle tmux sessions (startup, then hourly; see `cleanup`).
    SweepSessions,
    /// A sweep finished: how many sessions it closed, or why it stopped.
    SessionsSwept(Result<usize, String>),
    ToggleSidebar,
    SidebarHover(SidebarZone, bool),
    SidebarPreviewExpired(u64),
    SidebarResizeStarted,
    /// The cursor x position (window coordinates) while dragging the sidebar edge.
    SidebarResized(f32),
    SidebarResizeEnded,
    SidebarResizeReset,
    Refreshed(usize, Result<Vec<Worktree>, String>),
    ToggleProject(ProjectId),
    /// Lists all of a project's worktrees (`true`) or only the first few.
    ShowAllWorktrees(ProjectId, bool),
    /// Closes the unavailable worktrees modal.
    CloseUnavailableWorktrees,
    ReorderProject {
        source: ProjectId,
        before: Option<ProjectId>,
    },
    /// Moves a worktree next to another one of the same project.
    ReorderWorktree {
        project: ProjectId,
        source: PathBuf,
        slot: Slot<PathBuf>,
    },
    SelectWorktree(ProjectId, PathBuf),
    PullRequestsListed(ProjectId, u64, Option<Vec<PullRequest>>),
    OpenPullRequest,
    PullRequestOpened(Result<(), String>),
    Reconnect,
    Prepared(u64, Result<Connection, String>),
    /// A launch-time warm terminal for this worktree is ready to start.
    Warmed(u64, PathBuf, Result<BackendSettings, String>),
    /// Drops the terminal on screen (or a connection in progress); its tmux
    /// session keeps running.
    Detach,
    /// Asks to close the tmux session of the terminal on screen.
    CloseSession,
    /// A confirmed session close finished.
    SessionClosed(Result<(), String>),
    Terminal(iced_term::Event),
    WindowOpened(iced::window::Id),
    WindowScale(f32),
    FileDropped(PathBuf),
    QuitRequested(iced::window::Id),
    ConfirmationAnswered(Confirmation, bool),
    MenuAction(Selection, MenuAction),
    EditWorktreeName(String),
    SaveWorktreeName,
    CancelWorktreeName,
    ActionFinished(Result<Option<String>, String>),
    DismissNotice,
    OpenSettings,
    Settings(settings::Message),
    /// Something in a managed worktree's agent pane.
    Managed(ManagedMessage),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    Directory(DirectoryAction),
    RenameWorktree,
    /// Show a managed agent in this worktree instead of a terminal.
    UseAgent,
    /// Show the terminal in this managed worktree again.
    UseTerminal,
    NewWorktree,
    ReplaceAnchor,
    RemoveProject,
    /// Lists the project's unavailable worktrees; carries their count for the label.
    UnavailableWorktrees(usize),
}

impl std::fmt::Display for MenuAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Directory(action) => std::fmt::Display::fmt(action, f),
            Self::RenameWorktree => f.write_str("Rename Worktree"),
            Self::UseAgent => f.write_str("Use Managed Agent"),
            Self::UseTerminal => f.write_str("Use Terminal"),
            Self::NewWorktree => f.write_str("New Worktree…"),
            Self::ReplaceAnchor => f.write_str("Replace Anchor…"),
            Self::RemoveProject => f.write_str("Remove Project"),
            Self::UnavailableWorktrees(1) => f.write_str("1 Unavailable Worktree…"),
            Self::UnavailableWorktrees(count) => write!(f, "{count} Unavailable Worktrees…"),
        }
    }
}

impl App {
    pub fn new(
        preferences: Result<Preferences, String>,
        window_radius: f32,
    ) -> (Self, Task<Message>) {
        let (mut app, task) = Self::from_bookmarks(Store::open());
        // Only the real app sweeps at startup; tests build the app with `from_bookmarks`.
        let task = Task::batch([task, Task::done(Message::SweepSessions)]);
        app.window_corners = Corners::window(window_radius);
        match preferences {
            Ok(preferences) => app.terminal_preferences = preferences,
            Err(error) if app.notice.is_none() => app.notice = Some(error),
            Err(_) => {}
        }
        let theme = theme::Store::open().and_then(|store| {
            let palette = store.load();
            // Keep the store even when the file is unreadable, so saving from
            // Settings can replace it.
            app.theme_store = Some(store);
            palette
        });
        match theme {
            Ok(palette) => app.palette = palette,
            Err(error) if app.notice.is_none() => app.notice = Some(error),
            Err(_) => {}
        }
        // Managed worktrees pick up the conversations they had when the app
        // quit. An unreadable file keeps its store unset, so it isn't
        // overwritten with nothing before the user can look at it.
        match crate::conversations::Store::open().and_then(|store| Ok((store.load()?, store))) {
            Ok((saved, store)) => {
                app.restore_chats(saved);
                app.managed.store = Some(store);
            }
            Err(error) if app.notice.is_none() => app.notice = Some(error),
            Err(_) => {}
        }
        #[cfg(feature = "capture")]
        if let Some(target) = crate::capture::target() {
            app.open_after_load(target);
        }
        #[cfg(feature = "capture")]
        let task = match crate::capture::open() {
            // The same draft the gear button opens, from the loaded palette.
            Some(crate::capture::Open::Settings) => {
                app.settings = Some(settings::Draft::new(app.palette));
                task
            }
            // The first project's list; it fills in once its inventory loads.
            Some(crate::capture::Open::Unavailable) => {
                app.unavailable_list = app.projects.first().map(|project| project.id);
                task
            }
            Some(crate::capture::Open::NewWorktree) => {
                Task::batch([task, app.open_new_worktree_for_capture()])
            }
            // Handled once the scripted prompt is sent (`managed.rs`).
            Some(crate::capture::Open::EarlierChats) | None => task,
        };
        (app, task)
    }

    /// Screenshot builds only: the first project's New Worktree form, listing
    /// existing branches. Unlike the menu item, it doesn't wait for the
    /// project's inventory to load.
    #[cfg(feature = "capture")]
    fn open_new_worktree_for_capture(&mut self) -> Task<Message> {
        let Some(project) = self.projects.first() else {
            return Task::none();
        };
        let kind = create::Kind::Worktree {
            project: project.id,
            anchor: project.checkout.clone(),
            source: project.checkout.root.clone(),
        };
        let parent = project
            .checkout
            .root
            .parent()
            .map(std::path::Path::to_path_buf);
        self.creation = Some(create::Draft::new(kind, parent.unwrap_or_default()));
        let list = create::Message::Source(create::Source::Branch);
        self.update(Message::Creation(list))
    }

    /// Screenshot builds only: open a worktree as soon as its project loads.
    /// This reuses the path a newly created worktree takes, so the refresh
    /// handler selects the worktree and connects its terminal.
    #[cfg(feature = "capture")]
    fn open_after_load(&mut self, target: crate::capture::Target) {
        if let Some(project) = self.projects.get_mut(target.project) {
            project.expanded = true;
            project.open_after_refresh = Some(target.worktree);
        }
    }

    fn from_bookmarks(
        bookmarks: Result<(Store, Vec<ProjectBookmark>), String>,
    ) -> (Self, Task<Message>) {
        let (store, projects, notice) = match bookmarks {
            Ok((store, checkouts)) => (Some(store), checkouts, None),
            Err(error) => (None, Vec::new(), Some(error)),
        };
        let mut app = Self {
            store,
            projects: Vec::new(),
            selection: None,
            next_project_id: 0,
            next_refresh_id: 0,
            watch_request: None,
            next_watch_id: 0,
            session_request: None,
            next_session_request: 0,
            sweeping_sessions: false,
            next_console_id: 0,
            pr_request_id: 0,
            console: ConsoleState::default(),
            warm: Vec::new(),
            terminal_size: None,
            warmed_at_launch: false,
            terminal_preferences: Preferences::default(),
            window_scale: 1.0,
            window_corners: Corners::NONE,
            pending_confirmation: None,
            sidebar_visible: true,
            sidebar_preview: SidebarPreview::default(),
            sidebar_width: sidebar::SIDEBAR_DEFAULT_WIDTH,
            sidebar_resizing: false,
            picking: false,
            creation: None,
            worktree_name_draft: None,
            notice,
            palette: Palette::default(),
            theme_store: None,
            settings: None,
            unavailable_list: None,
            managed: Managed::default(),
        };
        for project in projects {
            app.insert_project(project);
        }
        if let Some(project) = app.projects.first_mut() {
            project.expanded = true;
            app.selection = Some(Selection {
                project: project.id,
                worktree: None,
            });
        }
        let refresh = app.refresh_all();
        (app, refresh)
    }

    fn select(&mut self, id: ProjectId, worktree: Option<PathBuf>) {
        if self.projects.iter().any(|project| project.id == id) {
            let selection = Selection {
                project: id,
                worktree,
            };
            if self.selection.as_ref() != Some(&selection) {
                self.leave_session();
                self.selection = Some(selection);
                self.on_selection_changed();
            }
        }
    }

    /// Resets what belongs to the previous selection: the terminal moves to
    /// the warm pool (still attached to its tmux session), and an open rename
    /// draft is dropped.
    /// The header's PR badge needs no reset, because it is read from the
    /// selected worktree each time (`selected_pull_request`).
    fn on_selection_changed(&mut self) {
        self.park_terminal();
        self.worktree_name_draft = None;
    }

    fn selected(&self) -> Option<(&Project, &Selection)> {
        let selection = self.selection.as_ref()?;
        let project = self.projects.iter().find(|p| p.id == selection.project)?;
        Some((project, selection))
    }

    pub fn subscription(&self) -> Subscription<Message> {
        // Warm terminals keep reading their output too. Each subscription is
        // identified by its terminal's id, so moving a terminal in or out of
        // the pool doesn't restart it.
        let terminal = Subscription::batch(
            self.consoles()
                .map(|console| console.subscription().map(Message::Terminal)),
        );
        let settings = if self.settings.is_some() {
            iced::event::listen_with(settings_keys)
        } else if self.unavailable_list.is_some() {
            iced::event::listen_with(unavailable::modal_keys)
        } else {
            Subscription::none()
        };
        // While dragging, follow the cursor across the whole window, not just the
        // thin handle: the pointer leaves the handle as soon as it moves quickly.
        let resize = if self.sidebar_resizing {
            iced::event::listen_with(sidebar_drag)
        } else {
            Subscription::none()
        };
        Subscription::batch([
            terminal,
            settings,
            resize,
            self.watch_subscription(),
            self.session_subscription(),
            self.sweep_subscription(),
            iced::event::listen_with(window_events),
        ])
    }

    /// The palette to draw with: the unsaved draft while Settings is open
    /// (live preview), otherwise the saved theme.
    pub fn palette(&self) -> Palette {
        self.settings
            .as_ref()
            .map_or(self.palette, settings::Draft::palette)
    }

    pub fn theme(&self) -> iced::Theme {
        self.palette().iced_theme()
    }
}

/// Turns the window events the app cares about into messages. `listen_with`
/// needs a plain `fn` (no captured state), so this lives outside `App`.
fn window_events(
    event: iced::Event,
    status: iced::event::Status,
    id: iced::window::Id,
) -> Option<Message> {
    match event {
        iced::Event::Window(iced::window::Event::Opened { .. }) => Some(Message::WindowOpened(id)),
        iced::Event::Window(iced::window::Event::CloseRequested) => {
            Some(Message::QuitRequested(id))
        }
        iced::Event::Window(iced::window::Event::Rescaled(scale)) => {
            Some(Message::WindowScale(scale))
        }
        iced::Event::Window(iced::window::Event::Focused) => Some(Message::WindowFocused),
        iced::Event::Window(iced::window::Event::FileDropped(path))
            if status == iced::event::Status::Ignored =>
        {
            Some(Message::FileDropped(path))
        }
        _ => None,
    }
}

/// Mouse events while the sidebar edge is dragged (subscribed only then).
fn sidebar_drag(
    event: iced::Event,
    _: iced::event::Status,
    _: iced::window::Id,
) -> Option<Message> {
    use iced::mouse::{Button, Event};
    match event {
        iced::Event::Mouse(Event::CursorMoved { position }) => {
            Some(Message::SidebarResized(position.x))
        }
        iced::Event::Mouse(Event::ButtonReleased(Button::Left) | Event::CursorLeft) => {
            Some(Message::SidebarResizeEnded)
        }
        _ => None,
    }
}

/// Escape cancels the Settings modal (subscribed only while it is open).
fn settings_keys(
    event: iced::Event,
    _: iced::event::Status,
    _: iced::window::Id,
) -> Option<Message> {
    match event {
        iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
            key: iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape),
            ..
        }) => Some(Message::Settings(settings::Message::Cancel)),
        _ => None,
    }
}

/// Runs blocking `work` (git, tmux, `open`) on Tokio's blocking thread pool,
/// so the UI thread never waits, and turns its result into a message.
fn background<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
    done: impl Fn(Result<T, String>) -> Message + Send + 'static,
) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(work)
                .await
                .map_err(|err| format!("Background task failed: {err}"))?
        },
        done,
    )
}
