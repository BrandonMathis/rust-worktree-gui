use crate::terminal_config::Preferences;
use iced::{Element, Size, Subscription, Task};
use iced_term::settings::{BackendSettings, Settings, ThemeSettings};
use iced_term::{AlacrittyEvent, BackendCommand, Command, Event, Terminal, TerminalView};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;

/// Logical pixels between the terminal grid and the edge of its pane.
const TERMINAL_INSET: f32 = 3.0;

pub struct Console {
    widget: Terminal,
    /// The worktree whose tmux session the client in this terminal shows.
    worktree: PathBuf,
    exited: bool,
    /// How the tmux client exited, once alacritty_terminal reports it.
    status: Option<ExitStatus>,
    scale: f32,
    /// The pane size the view last laid the terminal out at.
    layout: Option<Size>,
    /// The session rang the bell since `take_bell` last asked.
    bell: bool,
}

impl Console {
    pub fn open(
        id: u64,
        worktree: PathBuf,
        backend: BackendSettings,
        preferences: &Preferences,
        scale: f32,
    ) -> Result<Self, String> {
        let mut widget = Terminal::new(
            id,
            Settings {
                backend,
                font: preferences.font_at_scale(scale),
                theme: ThemeSettings::new(Box::new(preferences.palette.clone())),
            },
        )
        .map_err(|error| format!("Could not start the embedded terminal: {error}"))?;
        if !preferences.bindings.is_empty() {
            widget.handle(Command::AddBindings(preferences.bindings.clone()));
        }
        Ok(Self {
            widget,
            worktree,
            exited: false,
            status: None,
            scale,
            layout: None,
            bell: false,
        })
    }

    pub fn worktree(&self) -> &Path {
        &self.worktree
    }

    /// The pane size the view last laid this terminal out at, if it was ever
    /// on screen.
    pub fn layout_size(&self) -> Option<Size> {
        self.layout
    }

    /// Sizes the terminal (and so its tmux client) for a pane of `size`
    /// before it is on screen, as the view does once it lays it out. A hidden
    /// terminal at the visible one's size keeps tmux from resizing its
    /// session's windows, so showing it later needs no redraw.
    pub fn resize_to(&mut self, size: Size) {
        if self.layout != Some(size) && !self.exited {
            self.layout = Some(size);
            self.widget
                .handle(Command::ProxyToBackend(BackendCommand::Resize(
                    Some(size),
                    None,
                )));
        }
    }

    /// True once if the session rang the bell since the last call. tmux
    /// passes a bell on to its attached clients, but doesn't flag it for the
    /// sidebar badge while one is attached (TRM-14), so a hidden terminal
    /// reports it instead.
    pub fn take_bell(&mut self) -> bool {
        std::mem::take(&mut self.bell)
    }

    /// Identifies this terminal instance; a reconnect creates a new id.
    pub fn id(&self) -> u64 {
        self.widget.id
    }

    pub fn rescale(&mut self, preferences: &Preferences, scale: f32) {
        self.scale = scale;
        self.widget
            .handle(Command::ChangeFont(preferences.font_at_scale(scale)));
    }

    pub fn focus(&self) -> Task<Event> {
        TerminalView::focus(self.widget.widget_id().clone())
    }

    pub fn subscription(&self) -> Subscription<Event> {
        if self.exited {
            Subscription::none()
        } else {
            self.widget.subscription()
        }
    }

    /// The terminal, rounded to the `radius` of the pane it fills, so its
    /// background doesn't square off a rounded window corner (UI-13).
    pub fn view(&self, radius: iced::border::Radius) -> Element<'_, Event> {
        // A small inset in the terminal's own background color keeps glyphs
        // (wide emoji especially) off the pane's edge (UI-06). The user's
        // Alacritty `window.padding` still doesn't apply.
        TerminalView::show_rounded(&self.widget, self.scale, radius, TERMINAL_INSET)
    }

    pub fn is_open(&self) -> bool {
        !self.exited
    }

    pub fn paste_path(&mut self, path: &Path) {
        let input = path_paste_text(path);
        self.update(Event::BackendCall(
            self.widget.id,
            BackendCommand::PasteSingleLine(input),
        ));
    }

    pub fn failure(&self) -> Option<String> {
        self.status.and_then(exit_failure)
    }

    pub fn update(&mut self, Event::BackendCall(id, cmd): Event) {
        if id != self.widget.id || self.exited {
            return;
        }
        match &cmd {
            BackendCommand::ProcessAlacrittyEvent(AlacrittyEvent::ChildExit(status)) => {
                self.status = Some(*status);
            }
            BackendCommand::ProcessAlacrittyEvent(AlacrittyEvent::Bell) => self.bell = true,
            BackendCommand::Resize(Some(size), _) => self.layout = Some(*size),
            _ => {}
        }
        let action = self.widget.handle(Command::ProxyToBackend(cmd));
        self.exited = matches!(action, iced_term::actions::Action::Shutdown);
    }
}

fn path_paste_text(path: &Path) -> String {
    let mut text = match path.to_str() {
        Some(path) if !path.chars().any(char::is_control) => {
            if path
                .chars()
                .all(|c| c.is_alphanumeric() || "/._-".contains(c))
            {
                path.to_owned()
            } else {
                format!("'{}'", path.replace('\'', "'\\''"))
            }
        }
        _ => {
            // zsh's $'…' quoting can preserve control characters and non-UTF-8
            // bytes without sending them as keystrokes to the terminal.
            let mut quoted = String::from("$'");
            for chunk in path.as_os_str().as_encoded_bytes().utf8_chunks() {
                for ch in chunk.valid().chars() {
                    match ch {
                        '\'' | '\\' => {
                            quoted.push('\\');
                            quoted.push(ch);
                        }
                        ch if ch.is_control() => {
                            for byte in ch.encode_utf8(&mut [0; 4]).bytes() {
                                quoted.push_str(&format!("\\{byte:03o}"));
                            }
                        }
                        ch => quoted.push(ch),
                    }
                }
                for byte in chunk.invalid() {
                    quoted.push_str(&format!("\\{byte:03o}"));
                }
            }
            quoted.push('\'');
            quoted
        }
    };
    // iced emits a separate event for each file in a multi-file drop.
    text.push(' ');
    text
}

/// The notice for a tmux client that exited unsuccessfully, or `None` for a
/// clean exit (for example, the session's last shell exited).
fn exit_failure(status: ExitStatus) -> Option<String> {
    if status.success() {
        return None;
    }
    // `code()` is `None` when a signal ended the client; ExitStatus's
    // Display then names the signal, e.g. "signal: 9 (SIGKILL)".
    let reason = match status.code() {
        Some(code) => format!("exited with status {code}"),
        None => format!("was stopped ({status})"),
    };
    Some(format!("Terminal client {reason}. Reconnect to try again."))
}

#[cfg(test)]
mod tests {
    use super::*;
    // `from_raw` builds an ExitStatus from a raw wait(2) status word: the exit
    // code sits in the second byte, a terminating signal in the low bits.
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn dropped_paths_are_separated_and_quoted_for_the_shell() {
        let paths = ["/tmp/diagram.png", "/tmp/plan d'été; $(whoami).jpg"];
        let text: String = paths
            .iter()
            .map(|path| path_paste_text(Path::new(path)))
            .collect();
        assert_eq!(
            text,
            "/tmp/diagram.png '/tmp/plan d'\\''été; $(whoami).jpg' "
        );
    }

    #[test]
    fn a_clean_client_exit_is_not_reported_as_a_failure() {
        assert_eq!(exit_failure(ExitStatus::from_raw(0)), None);
    }

    #[test]
    fn a_failed_client_exit_reports_its_exit_code() {
        assert_eq!(
            exit_failure(ExitStatus::from_raw(1 << 8)).as_deref(),
            Some("Terminal client exited with status 1. Reconnect to try again.")
        );
    }

    #[test]
    fn dropped_paths_never_send_control_keystrokes() {
        let text = path_paste_text(Path::new("/tmp/a\nb\tc\u{1b}[201~d\r.png"));
        assert_eq!(text, "$'/tmp/a\\012b\\011c\\033[201~d\\015.png' ");
    }

    #[cfg(unix)]
    #[test]
    fn dropped_paths_preserve_non_utf8_bytes() {
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};

        let path = Path::new(OsStr::from_bytes(b"/tmp/a\xff7.png"));
        assert_eq!(path_paste_text(path), "$'/tmp/a\\3777.png' ");
    }

    #[test]
    fn a_client_killed_by_a_signal_reports_the_signal() {
        let message = exit_failure(ExitStatus::from_raw(9)).unwrap_or_default();
        assert!(message.starts_with("Terminal client was stopped (signal: 9"));
        assert!(message.ends_with("Reconnect to try again."));
    }
}
