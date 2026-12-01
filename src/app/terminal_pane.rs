//! The embedded terminal: connecting it to a worktree's tmux session, keeping
//! recently viewed worktrees' terminals warm, and its status in the worktree
//! header.
//!
//! Leaving a worktree doesn't close its terminal: it moves, still attached to
//! its tmux session, into a small pool of hidden terminals (TRM-16). Coming
//! back shows it at once, with no new tmux client and no redraw. At launch the
//! pool is filled with the sessions tmux says were attached most recently, so
//! the worktrees from the last run are warm too (TRM-27).

use super::view::placeholder;
use super::{App, Confirmation, Message, Project, background};
use crate::git::Worktree;
use crate::session_cleanup;
use crate::style::{self, Button, Corners, Panel};
use crate::terminal::Console;
use crate::tmux;
use crate::{confirmation, icons};
use iced::widget::{button, column, container, keyed_column, row, text, tooltip};
use iced::{Center, Element, Fill, Task, window};
use iced_term::settings::BackendSettings;
use std::path::{Path, PathBuf};

/// How many hidden terminals stay attached besides the one on screen. Each is
/// a tmux client in its own PTY; the least recently viewed is closed first
/// (its session keeps running).
pub(super) const WARM_TERMINALS: usize = 6;

/// The terminal pane's connection. `Connecting` carries the attempt's id: a
/// `Prepared` result for any other id is stale and ignored.
#[derive(Default)]
pub(super) enum ConsoleState {
    #[default]
    Detached,
    Connecting(u64),
    Attached(Box<Console>),
    Failed(String),
}

/// A terminal that is ready to open, plus a notice if the worktree's previous
/// session had been closed by the idle cleanup (TRM-25).
#[derive(Debug, Clone)]
pub struct Connection {
    backend: BackendSettings,
    closed_notice: Option<String>,
}

/// Lets tests and the perf harness hand in bare settings as a finished
/// `prepare` would, with no notice.
impl From<BackendSettings> for Connection {
    fn from(backend: BackendSettings) -> Self {
        Self {
            backend,
            closed_notice: None,
        }
    }
}

#[cfg(test)]
impl Connection {
    /// A finished `prepare` whose worktree's previous session had been
    /// closed by the idle cleanup.
    pub(super) fn with_notice(backend: BackendSettings, notice: &str) -> Self {
        Self {
            backend,
            closed_notice: Some(notice.to_owned()),
        }
    }
}

/// Clears the worktree's entries from the closed-session log and returns the
/// notice to show, if any. Blocking (file I/O): call it off the UI thread.
fn closed_notice(log: Option<PathBuf>, opened: &tmux::Opened) -> Option<String> {
    let log = log?;
    let now = session_cleanup::unix_now();
    session_cleanup::acknowledge(&log, &opened.names, opened.resumed, now)
}

impl ConsoleState {
    /// The terminal on screen, if any.
    pub(super) fn console(&self) -> Option<&Console> {
        match self {
            Self::Attached(console) => Some(console),
            _ => None,
        }
    }
}

impl App {
    /// The selected worktree, if it is one that can have a terminal: its
    /// folder exists and it isn't managed (those show an agent pane instead).
    fn selected_worktree(&self) -> Option<(&Project, &Worktree)> {
        let (project, selection) = self.selected()?;
        let tree = project.worktree(selection.worktree.as_deref()?)?;
        (tree.unavailable_reason().is_none() && !project.is_managed(&tree.path))
            .then_some((project, tree))
    }

    /// Called when the selection changes: the terminal on screen moves to the
    /// warm pool, still attached, and a connection in progress is dropped.
    /// `connect` brings the terminal back if the selection is its worktree.
    pub(super) fn park_terminal(&mut self) {
        // `mem::take` moves the state out (leaving `Detached`), so the boxed
        // terminal can be moved into the pool without cloning it.
        if let ConsoleState::Attached(console) = std::mem::take(&mut self.console) {
            self.keep_warm(console);
        }
    }

    /// Adds `console` to the warm pool as the most recently viewed. The pool
    /// may briefly hold one too many: `connect` trims it once it has taken
    /// out the terminal it shows, so a full pool never drops that one.
    fn keep_warm(&mut self, console: Box<Console>) {
        if !console.is_open() {
            return;
        }
        self.warm
            .retain(|warm| warm.worktree() != console.worktree());
        self.warm.push(console);
    }

    /// Drops the least recently viewed warm terminals past `WARM_TERMINALS`.
    /// Dropping one ends its tmux client, never the session.
    fn trim_warm(&mut self) {
        let excess = self.warm.len().saturating_sub(WARM_TERMINALS);
        self.warm.drain(..excess);
    }

    /// Takes `worktree`'s terminal out of the warm pool, sized for the pane.
    fn take_warm(&mut self, worktree: &Path) -> Option<Box<Console>> {
        let index = self.warm.iter().position(|c| c.worktree() == worktree)?;
        let mut console = self.warm.remove(index);
        if !console.is_open() {
            return None;
        }
        if let Some(size) = self.terminal_size {
            console.resize_to(size);
        }
        Some(console)
    }

    /// Drops warm terminals whose worktree is no longer an available worktree
    /// of a bookmarked project (removed, deleted or moved away).
    pub(super) fn prune_warm_terminals(&mut self) {
        let projects = &self.projects;
        self.warm.retain(|console| {
            projects.iter().any(|project| {
                project
                    .worktree(console.worktree())
                    .is_some_and(|tree| tree.unavailable_reason().is_none())
            })
        });
    }

    /// Connects the terminal to the selected worktree's tmux session: shows
    /// its warm terminal if there is one, or starts a new one. Focuses a
    /// terminal that is already showing it. Does nothing while connecting, or
    /// for a project overview or an unavailable worktree. A managed worktree
    /// opens its agent pane instead.
    pub(super) fn connect(&mut self) -> Task<Message> {
        if self.selected_managed().is_some() {
            return self.open_managed();
        }
        if matches!(self.console, ConsoleState::Connecting(_)) {
            return Task::none();
        }
        let Some((project_id, common_dir, worktree)) =
            self.selected_worktree().map(|(project, tree)| {
                (
                    project.id,
                    project.checkout.common_dir.clone(),
                    tree.path.clone(),
                )
            })
        else {
            return Task::none();
        };
        if let ConsoleState::Attached(console) = &self.console
            && console.is_open()
            && console.worktree() == worktree
        {
            return console.focus().map(Message::Terminal);
        }
        // Another worktree's terminal (or one whose client exited, which
        // `keep_warm` drops): out of the way.
        self.park_terminal();
        let warm = self.take_warm(&worktree);
        self.trim_warm();
        if let Some(console) = warm {
            self.console = ConsoleState::Attached(console);
            self.mark_session_seen(project_id, &worktree);
            return self.focus_terminal();
        }
        self.next_console_id += 1;
        let id = self.next_console_id;
        self.console = ConsoleState::Connecting(id);
        let closed_log = self.closed_sessions_log();
        background(
            move || {
                let (backend, opened) = tmux::prepare(&common_dir, &worktree)?;
                Ok(Connection {
                    backend,
                    closed_notice: closed_notice(closed_log, &opened),
                })
            },
            move |result| Message::Prepared(id, result),
        )
    }

    /// Where closed sessions are logged, or `None` without a bookmark store.
    fn closed_sessions_log(&self) -> Option<PathBuf> {
        self.store
            .as_ref()
            .map(crate::config::Store::closed_sessions_path)
    }

    pub(super) fn prepared(
        &mut self,
        id: u64,
        result: Result<Connection, String>,
    ) -> Task<Message> {
        if !matches!(self.console, ConsoleState::Connecting(current) if current == id) {
            return Task::none();
        }
        let Some((project_id, worktree)) = self
            .selection
            .as_ref()
            .and_then(|s| Some((s.project, s.worktree.clone()?)))
        else {
            self.console = ConsoleState::Detached;
            return Task::none();
        };
        match result.and_then(|connection| {
            let console = self.open_console(id, worktree.clone(), connection.backend)?;
            Ok((console, connection.closed_notice))
        }) {
            Ok((console, closed_notice)) => {
                if closed_notice.is_some() {
                    self.notice = closed_notice;
                }
                self.console = ConsoleState::Attached(console);
                self.mark_session_seen(project_id, &worktree);
                self.focus_terminal()
            }
            Err(error) => {
                self.console = ConsoleState::Failed(error);
                Task::none()
            }
        }
    }

    /// Starts a terminal running `backend`, at the pane's size if a terminal
    /// was already laid out, so its tmux client starts at the size it will be
    /// shown at.
    fn open_console(
        &self,
        id: u64,
        worktree: PathBuf,
        backend: BackendSettings,
    ) -> Result<Box<Console>, String> {
        let mut console = Console::open(
            id,
            worktree,
            backend,
            &self.terminal_preferences,
            self.window_scale,
        )?;
        if let Some(size) = self.terminal_size {
            console.resize_to(size);
        }
        Ok(Box::new(console))
    }

    /// Once per launch, after the first session poll that has every project's
    /// worktrees and once the terminal pane has a size: starts hidden
    /// terminals for the sessions tmux says were attached most recently, so
    /// the worktrees used in the last run open at once (TRM-27). Only
    /// sessions that are already running; it never creates one.
    pub(super) fn warm_recent_terminals(&mut self) -> Task<Message> {
        let loaded = self
            .projects
            .iter()
            .all(|p| p.inventory.is_some() || p.refresh_error.is_some());
        if self.warmed_at_launch || self.terminal_size.is_none() || !loaded {
            return Task::none();
        }
        self.warmed_at_launch = true;
        let tasks: Vec<_> = self
            .launch_warm_candidates()
            .into_iter()
            .map(|(common_dir, worktree)| {
                self.next_console_id += 1;
                let id = self.next_console_id;
                let path = worktree.clone();
                background(
                    move || {
                        let (backend, opened) = tmux::prepare(&common_dir, &worktree)?;
                        // Gone since the poll: leave it to a real connection,
                        // which also explains why (TRM-25).
                        if opened.resumed {
                            Ok(backend)
                        } else {
                            Err("The session has ended.".to_owned())
                        }
                    },
                    move |result| Message::Warmed(id, path.clone(), result),
                )
            })
            .collect();
        Task::batch(tasks)
    }

    /// The worktrees to warm at launch, as `(common_dir, worktree)`: those
    /// whose running session a client attached to most recently, newest
    /// first, as many as the pool has room for. Skips the selected worktree
    /// (it connects as usual), warm ones, and any that can't have a terminal.
    pub(super) fn launch_warm_candidates(&self) -> Vec<(PathBuf, PathBuf)> {
        let selected = self.selection.as_ref().and_then(|s| s.worktree.as_deref());
        let mut recent: Vec<_> = self
            .projects
            .iter()
            .flat_map(|project| {
                project
                    .worktrees()
                    .iter()
                    .filter(|tree| {
                        tree.unavailable_reason().is_none() && !project.is_managed(&tree.path)
                    })
                    .filter_map(move |tree| {
                        let attached = project.last_attached(&tree.path)?;
                        let common_dir = project.checkout.common_dir.clone();
                        Some((attached, common_dir, tree.path.clone()))
                    })
            })
            .filter(|(_, _, path)| {
                Some(path.as_path()) != selected && !self.warm.iter().any(|c| c.worktree() == path)
            })
            .collect();
        // `Reverse` sorts the newest attach first.
        recent.sort_by_key(|(attached, ..)| std::cmp::Reverse(*attached));
        recent.truncate(WARM_TERMINALS.saturating_sub(self.warm.len()));
        recent
            .into_iter()
            .map(|(_, common_dir, worktree)| (common_dir, worktree))
            .collect()
    }

    /// A launch-time warm terminal is ready. It joins the pool as the least
    /// recently viewed, unless its worktree was opened or warmed meanwhile, or
    /// can no longer have a terminal. Failures are quiet: the worktree just
    /// connects as usual when the user opens it.
    pub(super) fn warmed(
        &mut self,
        id: u64,
        worktree: PathBuf,
        result: Result<BackendSettings, String>,
    ) {
        let selected = self.selection.as_ref().and_then(|s| s.worktree.as_deref());
        let wanted = selected != Some(worktree.as_path())
            && self.warm.len() < WARM_TERMINALS
            && !self.warm.iter().any(|c| c.worktree() == worktree)
            && self.projects.iter().any(|project| {
                project.worktree(&worktree).is_some_and(|tree| {
                    tree.unavailable_reason().is_none() && !project.is_managed(&tree.path)
                })
            });
        let Ok(backend) = result else {
            return;
        };
        if wanted && let Ok(console) = self.open_console(id, worktree, backend) {
            self.warm.insert(0, console);
        }
    }

    /// Drops the terminal on screen. Its tmux session (and shell) keeps
    /// running; warm terminals of other worktrees stay.
    pub(super) fn detach(&mut self) {
        self.leave_session();
        self.console = ConsoleState::Detached;
    }

    /// Asks before closing the tmux session of the terminal on screen. The
    /// confirmation carries the terminal's id, so an answer that arrives
    /// after the user moved to another terminal closes nothing.
    pub(super) fn request_session_close(&mut self) -> Task<Message> {
        if self.pending_confirmation.is_some() || self.picking {
            return Task::none();
        }
        let ConsoleState::Attached(console) = &self.console else {
            return Task::none();
        };
        if !console.is_open() {
            return Task::none();
        }
        let Some((project, tree)) = self.selected_worktree() else {
            return Task::none();
        };
        let action = Confirmation::CloseSession(console.id());
        // Built before `pending_confirmation` changes: `project` and `tree`
        // borrow `self`, and Rust won't let `self` change while they're in use.
        let detail = format!(
            "This ends the shell for “{}” and everything running in it, such as an agent or a dev server. The worktree and its files are left unchanged.",
            project.worktree_name(tree)
        );
        self.pending_confirmation = Some(action);
        window::latest()
            .then(move |id| match id {
                Some(id) => {
                    confirmation::show(id, "Close tmux Session?", detail.clone(), "Close Session")
                }
                None => Task::done(false),
            })
            .map(move |confirmed| Message::ConfirmationAnswered(action, confirmed))
    }

    /// The user confirmed closing the session of terminal `console_id`: the
    /// terminal closes at once, its badge clears, and tmux ends the session
    /// in the background (TRM-28).
    pub(super) fn close_session(&mut self, console_id: u64) -> Task<Message> {
        let worktree = match &self.console {
            ConsoleState::Attached(console) if console.id() == console_id => {
                console.worktree().to_owned()
            }
            _ => return Task::none(),
        };
        let Some(common_dir) = self
            .projects
            .iter()
            .find(|project| project.worktree(&worktree).is_some())
            .map(|project| project.checkout.common_dir.clone())
        else {
            return Task::none();
        };
        self.detach();
        // Don't wait for the next poll to drop the badge.
        for project in &mut self.projects {
            project.sessions.remove(&worktree);
        }
        background(
            move || tmux::close_session(tmux::app_server()?, &common_dir, &worktree),
            Message::SessionClosed,
        )
    }

    /// A session close finished. A poll that started before it may still
    /// list the session, so its answer is dropped and a fresh poll runs.
    pub(super) fn session_closed(&mut self, result: Result<(), String>) -> Task<Message> {
        if let Err(error) = result {
            self.notice = Some(error);
        }
        self.session_request = None;
        self.poll_sessions()
    }

    /// Every live terminal: the one on screen, then the warm ones.
    pub(super) fn consoles(&self) -> impl Iterator<Item = &Console> {
        self.console
            .console()
            .into_iter()
            .chain(self.warm.iter().map(|console| &**console))
    }

    pub(super) fn window_rescaled(&mut self, scale: f32) {
        if self.window_scale != scale {
            self.window_scale = scale;
            if let ConsoleState::Attached(console) = &mut self.console {
                console.rescale(&self.terminal_preferences, scale);
            }
            for console in &mut self.warm {
                console.rescale(&self.terminal_preferences, scale);
            }
        }
    }

    pub(super) fn paste_dropped_path(&mut self, path: &Path) {
        // File drops arrive as window events. Send only to the terminal on
        // screen, and only when no dialog or editor has the keyboard.
        if !self.picking
            && self.pending_confirmation.is_none()
            && self.settings.is_none()
            && self.creation.is_none()
            && self.worktree_name_draft.is_none()
            && let ConsoleState::Attached(console) = &mut self.console
        {
            console.paste_path(path);
        }
    }

    /// Routes a terminal event to its terminal, on screen or warm. A bell in
    /// a warm terminal marks its worktree's session in the sidebar; a warm
    /// terminal whose client exited leaves the pool.
    pub(super) fn terminal_event(&mut self, event: iced_term::Event) {
        // `Event` has a single variant, so this pattern always matches.
        let iced_term::Event::BackendCall(id, _) = &event;
        let id = *id;
        if let ConsoleState::Attached(console) = &mut self.console
            && console.id() == id
        {
            console.update(event);
            // The user is looking at it: not news.
            console.take_bell();
            if let Some(size) = console.layout_size() {
                self.terminal_size = Some(size);
            }
            return;
        }
        let Some(index) = self.warm.iter().position(|c| c.id() == id) else {
            return;
        };
        let console = &mut self.warm[index];
        console.update(event);
        if console.take_bell() {
            let worktree = console.worktree().to_owned();
            self.ring_bell(&worktree);
        }
        if !self.warm[index].is_open() {
            self.warm.remove(index);
        }
    }

    /// Gives keyboard focus back to the terminal, unless a text field (rename
    /// or the creation form) should keep it.
    pub(super) fn focus_terminal(&self) -> Task<Message> {
        match &self.console {
            ConsoleState::Attached(console)
                if console.is_open()
                    && self.worktree_name_draft.is_none()
                    && self.creation.is_none()
                    && self.unavailable_list.is_none() =>
            {
                console.focus().map(Message::Terminal)
            }
            _ => Task::none(),
        }
    }

    /// The terminal's status control for the worktree header, and the pane
    /// below it (the terminal itself, or a placeholder explaining its state).
    pub(super) fn terminal_pane<'a>(
        &'a self,
        tree: &'a Worktree,
        corners: Corners,
    ) -> (Element<'a, Message>, Element<'a, Message>) {
        let p = self.palette();
        let (badge, badge_color, action, body) = if let Some(reason) = tree.unavailable_reason() {
            let detail = tree
                .prunable
                .as_ref()
                .filter(|detail| !detail.is_empty())
                .map(String::as_str);
            ("Unavailable", p.red, None, placeholder(reason, detail, p))
        } else {
            match &self.console {
                ConsoleState::Attached(console) => {
                    let failure = console.failure();
                    let open = console.is_open();
                    // The terminal takes the pane's rounded corners unless an
                    // error line sits below it, in the pane's bottom corners.
                    let corners = if failure.is_some() {
                        Corners::NONE
                    } else {
                        corners
                    };
                    // Keyed by terminal: iced keeps widget state by tree
                    // position, so without a key a warm terminal swapped in
                    // here would inherit the last one's focus and size, and
                    // never be resized to the pane.
                    let terminal = keyed_column([(
                        console.id(),
                        console.view(corners.radius()).map(Message::Terminal),
                    )])
                    .height(Fill);
                    let mut content = column![terminal].height(Fill).spacing(6);
                    if let Some(error) = failure {
                        content = content.push(text(error).size(13).color(p.red));
                    }
                    (
                        if open { "Attached" } else { "Detached" },
                        if open { p.green } else { p.muted() },
                        Some(if open {
                            ("Close", Message::CloseSession)
                        } else {
                            ("Reconnect", Message::Reconnect)
                        }),
                        content.into(),
                    )
                }
                ConsoleState::Failed(error) => (
                    "Could not connect",
                    p.red,
                    Some(("Retry", Message::Reconnect)),
                    placeholder("Terminal not started", Some(error), p),
                ),
                ConsoleState::Connecting(_) => (
                    "Connecting…",
                    p.muted(),
                    Some(("Cancel", Message::Detach)),
                    placeholder(
                        "Opening tmux",
                        Some("Connecting to this worktree’s session."),
                        p,
                    ),
                ),
                ConsoleState::Detached => (
                    "Detached",
                    p.muted(),
                    Some(("Connect", Message::Reconnect)),
                    placeholder(
                        "No terminal attached",
                        Some("Connect to start or resume the tmux session for this worktree."),
                        p,
                    ),
                ),
            }
        };
        let status = match badge {
            "Attached" => icons::connected(13, badge_color),
            "Connecting…" => icons::connecting(13, p.purple),
            "Detached" => icons::empty(13, badge_color),
            _ => icons::warning(13, badge_color),
        };
        let terminal_status: Element<'_, Message> = if let Some((label, message)) = action {
            tooltip(
                button(
                    row![status, text(label).size(11)]
                        .spacing(3)
                        .align_y(Center),
                )
                .padding([2, 5])
                .style(style::button(p, Button::Secondary))
                .on_press(message),
                container(text(format!("Terminal: {badge}")).size(11))
                    .padding([3, 5])
                    .style(style::panel(p, Panel::Console)),
                tooltip::Position::Bottom,
            )
            .delay(std::time::Duration::from_millis(500))
            .into()
        } else {
            row![status, text(badge).size(11).color(badge_color)]
                .spacing(3)
                .align_y(Center)
                .into()
        };
        (terminal_status, body)
    }
}
