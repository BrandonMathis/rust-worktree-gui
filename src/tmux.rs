use iced_term::settings::BackendSettings;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::runner::{self, Tool};

const SOCKET: &str = "worktree-browser";
/// Limit for each short tmux query (`has-session`, `rename-session`, `display-message`).
const TIMEOUT: Duration = Duration::from_secs(5);

/// Which session a terminal connection landed on, so the app can tell
/// the user when an earlier session for this worktree was closed (TRM-25).
#[derive(Clone, Debug)]
pub struct Opened {
    /// Both names this worktree's session can have (short, then pre-migration legacy).
    pub names: [String; 2],
    /// True when the session already existed, so the terminal resumes it.
    pub resumed: bool,
}

pub fn prepare(common_dir: &Path, worktree: &Path) -> Result<(BackendSettings, Opened), String> {
    let worktree = canonical_worktree(worktree)?;
    let executable = find_tmux()?;
    let program = executable.to_str().ok_or_else(|| {
        format!(
            "The tmux executable path must be UTF-8: {}",
            executable.display()
        )
    })?;
    let names = SessionNames::new(common_dir, &worktree);
    let name = names.migrate(|| tmux_command(&executable));
    // After migration the chosen name exists exactly when there's a session to resume.
    let resumed = has_session(tmux_command(&executable), name);
    let backend = settings(program.to_owned(), name, worktree);
    Ok((backend, names.opened(resumed)))
}

fn canonical_worktree(worktree: &Path) -> Result<PathBuf, String> {
    let canonical = worktree.canonicalize().map_err(|error| {
        format!(
            "Could not open worktree {}: {error}. Refresh to check Git again.",
            worktree.display()
        )
    })?;
    if !canonical.is_dir() {
        return Err(format!(
            "Worktree directory is unavailable: {}",
            canonical.display()
        ));
    }
    Ok(canonical)
}

pub fn pane_directory(common_dir: &Path, worktree: &Path) -> Option<PathBuf> {
    let worktree = worktree.canonicalize().ok()?;
    let executable = find_tmux().ok()?;
    let names = SessionNames::new(common_dir, &worktree);
    let name = if has_session(tmux_command(&executable), &names.legacy) {
        &names.legacy
    } else {
        names.short()
    };
    let target = format!("={name}:");
    let mut command = tmux_command(&executable);
    command.args([
        "display-message",
        "-p",
        "-t",
        &target,
        "#{pane_current_path}",
    ]);
    let out = runner::run(&mut command, TIMEOUT).ok()?;
    if !out.status.success() {
        return None;
    }
    let mut bytes = out.stdout;
    if bytes.pop() != Some(b'\n') {
        return None;
    }
    let path = PathBuf::from(std::ffi::OsString::from_vec(bytes));
    (path.is_absolute() && path.is_dir()).then_some(path)
}

/// What the app's tmux server reports about one session, for the sidebar's
/// activity badges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionActivity {
    /// When the session last had output, in seconds since the Unix epoch.
    pub last_activity: u64,
    /// A window rang the bell and nobody has looked at it since. tmux clears
    /// the flag when a client views that window.
    pub bell: bool,
    /// When a client last attached to the session, in seconds since the Unix
    /// epoch, or 0 if none ever did. Picks the terminals to warm at launch.
    pub last_attached: u64,
}

/// One `list-windows -a` line per window: its session, when the window last
/// had output, whether it rang the bell unseen, and when a client last attached
/// to its session. (`session_activity` only moves on client input, so output
/// is read per window.) Tabs can't occur in `wt-` names.
const LIST_FORMAT: &str =
    "#{session_name}\t#{window_activity}\t#{window_bell_flag}\t#{session_last_attached}";

/// Reads every session on the app's socket in one `tmux list-windows -a` call
/// and matches them to `worktrees` (`(key, common_dir, worktree)`) by the
/// session naming scheme. Read-only. A missing tmux or a server that isn't
/// running means no sessions, not an error. Blocking: run it off the UI thread.
pub fn session_activity<K>(worktrees: Vec<(K, PathBuf, PathBuf)>) -> Vec<(K, SessionActivity)> {
    let Ok(executable) = find_tmux() else {
        return Vec::new();
    };
    let sessions = list_sessions(tmux_command(&executable));
    match_sessions(&sessions, worktrees)
}

fn list_sessions(mut tmux: Command) -> BTreeMap<String, SessionActivity> {
    tmux.args(["list-windows", "-a", "-F", LIST_FORMAT]);
    match runner::run(&mut tmux, TIMEOUT) {
        // "no server running" exits non-zero: that just means no sessions.
        Ok(out) if out.status.success() => parse_sessions(&out.stdout),
        _ => BTreeMap::new(),
    }
}

/// Folds window lines into one entry per session: its latest output, and a
/// bell if any of its windows rang.
fn parse_sessions(stdout: &[u8]) -> BTreeMap<String, SessionActivity> {
    let mut sessions = BTreeMap::<String, SessionActivity>::new();
    for line in String::from_utf8_lossy(stdout).lines() {
        let mut fields = line.split('\t');
        let (Some(name), Some(Ok(last_activity)), Some(bell)) = (
            fields.next(),
            fields.next().map(str::parse::<u64>),
            fields.next(),
        ) else {
            continue;
        };
        // Empty for a session no client has attached to yet.
        let last_attached = fields.next().and_then(|t| t.parse().ok()).unwrap_or(0);
        let session = sessions.entry(name.to_owned()).or_insert(SessionActivity {
            last_activity,
            bell: false,
            last_attached,
        });
        session.last_activity = session.last_activity.max(last_activity);
        session.bell |= bell == "1";
    }
    sessions
}

fn match_sessions<K>(
    sessions: &BTreeMap<String, SessionActivity>,
    worktrees: Vec<(K, PathBuf, PathBuf)>,
) -> Vec<(K, SessionActivity)> {
    if sessions.is_empty() {
        return Vec::new();
    }
    worktrees
        .into_iter()
        .filter_map(|(key, common_dir, worktree)| {
            // Names hash the canonical path, as `prepare` does.
            let names = SessionNames::new(&common_dir, &worktree.canonicalize().ok()?);
            let activity = sessions
                .get(names.short())
                .or_else(|| sessions.get(&names.legacy))?;
            Some((key, activity.clone()))
        })
        .collect()
}

/// Both session names a worktree can have (short, then legacy). `worktree`
/// must already be canonical, as `prepare` makes it.
pub fn session_names(common_dir: &Path, worktree: &Path) -> [String; 2] {
    SessionNames::new(common_dir, worktree).both()
}

/// True for names this app generates: `wt-` plus 10 (current) or 32 (legacy)
/// lowercase hex digits. Anything else on the socket was made by someone else
/// and is never cleaned up (TRM-23).
pub fn is_app_session(name: &str) -> bool {
    name.strip_prefix("wt-").is_some_and(|hex| {
        matches!(hex.len(), 10 | 32) && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Returns a factory for commands that talk to the app's tmux server.
///
/// It returns a closure (`impl Fn`) rather than a `Command` because a
/// `Command` is used up once it runs; callers that need several commands just
/// call the closure again. Tests pass a closure for a private server instead.
pub fn app_server() -> Result<impl Fn() -> Command, String> {
    let executable = find_tmux()?;
    Ok(move || tmux_command(&executable))
}

/// One session as the idle cleanup sees it (TRM-22).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdleSession {
    pub name: String,
    pub attached: bool,
    /// Unix seconds of the last key press or attach (`#{session_activity}`).
    /// Program output does not count, unlike the badges' `window_activity`.
    pub last_input: u64,
}

/// Lists every session on the server with its attach state and last input.
/// Returns nothing if no server is running. Blocking: run it off the UI thread.
pub fn idle_sessions(tmux: impl Fn() -> Command) -> Vec<IdleSession> {
    let mut command = tmux();
    command.args([
        "list-sessions",
        "-F",
        // The name goes last so the first two tab-separated fields are always numbers.
        "#{session_attached}\t#{session_activity}\t#{session_name}",
    ]);
    match runner::run(&mut command, TIMEOUT) {
        Ok(out) if out.status.success() => parse_idle_sessions(&out.stdout),
        _ => Vec::new(),
    }
}

fn parse_idle_sessions(stdout: &[u8]) -> Vec<IdleSession> {
    String::from_utf8_lossy(stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            let attached = fields.next()?.parse::<u32>().ok()?;
            let last_input = fields.next()?.parse().ok()?;
            Some(IdleSession {
                name: fields.next()?.to_owned(),
                attached: attached > 0,
                last_input,
            })
        })
        .collect()
}

/// Kills an app session unless a client is attached to it, and reports
/// whether it is gone.
///
/// The attached check runs inside the tmux server as part of the same command
/// (`if-shell -F` evaluates a format; it does not start a shell), so a
/// terminal that attaches between listing and closing is never cut off.
pub fn close_if_detached(tmux: impl Fn() -> Command, name: &str) -> bool {
    if !is_app_session(name) {
        return false;
    }
    let target = format!("={name}");
    let mut command = tmux();
    command.args([
        "if-shell",
        "-F",
        "-t",
        &format!("{target}:"),
        "#{==:#{session_attached},0}",
        &format!("kill-session -t {target}"),
    ]);
    let _ = runner::run(&mut command, TIMEOUT);
    !has_session(tmux(), name)
}

/// Ends a worktree's tmux session (under either of its names) and every
/// process in it, even with clients attached. Only the user asks for this,
/// after confirming (TRM-28). A worktree with no session is already done.
/// Blocking: run it off the UI thread.
pub fn close_session(
    tmux: impl Fn() -> Command,
    common_dir: &Path,
    worktree: &Path,
) -> Result<(), String> {
    // Names hash the canonical path, as `prepare` does.
    let worktree = canonical_worktree(worktree)?;
    for name in SessionNames::new(common_dir, &worktree).both() {
        if has_session(tmux(), &name) {
            let _ = runner::run(
                tmux().args(["kill-session", "-t", &format!("={name}")]),
                TIMEOUT,
            );
            if has_session(tmux(), &name) {
                return Err(format!("Could not close the tmux session {name}."));
            }
        }
    }
    Ok(())
}

/// The tmux client runs in the PTY with the app's environment plus `env` below. The
/// backend can only add variables, so the Git overrides are removed from the app's
/// own environment at startup instead (`runner::remove_git_overrides_from_process`).
fn settings(program: String, name: &str, worktree: PathBuf) -> BackendSettings {
    BackendSettings {
        program,
        // Keep a separate socket, but let tmux find its normal config files and apply
        // the user's options. -T advertises embedded terminal capabilities, not preferences.
        args: [
            "-L",
            SOCKET,
            "-u",
            "-T",
            "RGB,extkeys",
            "new-session",
            "-A",
            "-s",
            name,
        ]
        .map(str::to_owned)
        .into(),
        // Inherit the PTY's cwd when creating the first pane. This avoids tmux format expansion
        // in -c and preserves non-UTF-8 worktree paths without passing them through a shell.
        working_directory: Some(worktree),
        env: [
            ("TERM", "xterm-256color"),
            ("COLORTERM", "truecolor"),
            ("SHELL", "/bin/zsh"),
            ("TMUX", ""),
            ("TMUX_PANE", ""),
        ]
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .into(),
    }
}

struct SessionNames {
    legacy: String,
}

impl SessionNames {
    fn new(common_dir: &Path, worktree: &Path) -> Self {
        let mut hash = Sha256::new();
        hash.update(b"worktree-browser.v1\0");
        hash.update(common_dir.as_os_str().as_bytes());
        hash.update(b"\0");
        hash.update(worktree.as_os_str().as_bytes());
        let digest = hash.finalize();
        // sha2 0.11's output array doesn't implement `{:x}`, so hex-encode the
        // bytes ourselves. The legacy name keeps the first 16 bytes (32 hex digits).
        let hex: String = digest[..16]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Self {
            legacy: format!("wt-{hex}"),
        }
    }

    fn short(&self) -> &str {
        &self.legacy[..13] // wt- followed by ten hex digits.
    }

    fn both(&self) -> [String; 2] {
        [self.short().to_owned(), self.legacy.clone()]
    }

    fn opened(&self, resumed: bool) -> Opened {
        Opened {
            names: self.both(),
            resumed,
        }
    }

    fn migrate(&self, tmux: impl Fn() -> Command) -> &str {
        // tmux refuses to rename a session onto an existing name. If that happens,
        // keep using the old name instead of attaching to the other session.
        let renamed = succeeded(tmux().args([
            "rename-session",
            "-t",
            &format!("={}", self.legacy),
            self.short(),
        ]));
        if !renamed && has_session(tmux(), &self.legacy) {
            &self.legacy
        } else {
            self.short()
        }
    }
}

fn tmux_command(executable: &Path) -> Command {
    let mut command = runner::command(executable);
    command.args(["-L", SOCKET]);
    command
}

fn has_session(mut tmux: Command, name: &str) -> bool {
    succeeded(tmux.args(["has-session", "-t", &format!("={name}")]))
}

fn succeeded(command: &mut Command) -> bool {
    runner::run(command, TIMEOUT).is_ok_and(|output| output.status.success())
}

fn find_tmux() -> Result<PathBuf, String> {
    runner::find(Tool::Tmux)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        git,
        git_fixtures::{fixture, run_git},
    };

    #[test]
    fn reuses_name_by_repository_and_worktree_not_branch_or_anchor() {
        let (_tmp, root) = fixture();
        run_git(
            &root,
            &["worktree", "add", "-qb", "topic", "../linked # checkout"],
        );
        let linked = root.with_file_name("linked # checkout");
        let main_anchor = git::discover(&root).unwrap();
        let linked_anchor = git::discover(&linked).unwrap();
        let names = SessionNames::new(&main_anchor.common_dir, &linked);
        let name = names.short();
        assert_eq!(
            name,
            SessionNames::new(&linked_anchor.common_dir, &linked).short()
        );
        assert_ne!(
            name,
            SessionNames::new(&main_anchor.common_dir, &root).short()
        );
        assert_ne!(
            name,
            SessionNames::new(Path::new("/another/.git"), &linked).short()
        );
        assert_eq!(name.len(), 13);
        assert_eq!(names.legacy.len(), 35);
        assert!(name[3..].bytes().all(|byte| byte.is_ascii_hexdigit()));
        run_git(&linked, &["branch", "-m", "renamed"]);
        assert_eq!(
            name,
            SessionNames::new(&git::discover(&linked).unwrap().common_dir, &linked).short()
        );
    }

    #[test]
    fn session_names_stay_stable_so_running_sessions_are_not_orphaned() {
        // Expected values come from:
        // printf 'worktree-browser.v1\0/repo/.git\0/repo/feature' | shasum -a 256
        let names = SessionNames::new(Path::new("/repo/.git"), Path::new("/repo/feature"));
        assert_eq!(names.legacy, "wt-f8f7d8e15bfd836aed6b1cf1bedc5f44");
        assert_eq!(names.short(), "wt-f8f7d8e15b");
    }

    #[test]
    fn isolates_sessions_without_overriding_home_config_and_passes_a_literal_cwd() {
        let worktree = PathBuf::from("/a # directory\n");
        let spec = settings("/opt/bin/tmux".into(), "wt-abcdef1234", worktree.clone());
        assert_eq!(
            spec.args,
            [
                "-L",
                SOCKET,
                "-u",
                "-T",
                "RGB,extkeys",
                "new-session",
                "-A",
                "-s",
                "wt-abcdef1234"
            ]
        );
        assert_eq!(spec.env["SHELL"], "/bin/zsh");
        assert_eq!(spec.working_directory, Some(worktree));
        assert_eq!(spec.env["TMUX"], "");
        assert!(
            spec.env
                .keys()
                .all(|key| !runner::GIT_OVERRIDES.contains(&key.as_str()))
        );
    }

    /// A throwaway tmux server on its own socket, with no config file. It is
    /// killed on drop and never touches the user's `worktree-browser` server.
    pub(crate) struct PrivateServer {
        program: PathBuf,
        socket: PathBuf,
        _dir: tempfile::TempDir,
    }

    impl PrivateServer {
        /// `None` (skip the test) when tmux isn't installed.
        pub(crate) fn start() -> Option<Self> {
            let program = find_tmux().ok()?;
            let dir = tempfile::tempdir().unwrap();
            Some(Self {
                program,
                socket: dir.path().join("sock"),
                _dir: dir,
            })
        }

        pub(crate) fn command(&self) -> Command {
            let mut command = Command::new(&self.program);
            command
                .arg("-S")
                .arg(&self.socket)
                .args(["-f", "/dev/null"]);
            command
        }

        /// Starts a detached session running `program` with `args`.
        pub(crate) fn new_session(&self, name: &str, program: &[&str]) {
            assert!(succeeded(
                self.command()
                    .args(["new-session", "-d", "-x", "80", "-y", "24", "-s", name])
                    .args(program)
            ));
        }
    }

    impl Drop for PrivateServer {
        fn drop(&mut self) {
            let _ = self.command().arg("kill-server").output();
        }
    }

    #[test]
    fn parses_window_output_bells_and_last_attach_into_one_entry_per_session() {
        let parsed = parse_sessions(
            b"wt-0123456789\t1700000000\t0\t\n\
              wt-abcdefabcd\t1700000100\t0\t1690000000\n\
              wt-abcdefabcd\t1700000050\t1\t1690000000\n\
              not a session line\n\
              wt-bad\tnot-a-time\t0\t\n",
        );
        assert_eq!(parsed.len(), 2);
        // Never attached: tmux prints an empty time.
        assert_eq!(
            parsed["wt-0123456789"],
            SessionActivity {
                last_activity: 1_700_000_000,
                bell: false,
                last_attached: 0,
            }
        );
        // The latest window wins for activity; any window's bell counts.
        assert_eq!(
            parsed["wt-abcdefabcd"],
            SessionActivity {
                last_activity: 1_700_000_100,
                bell: true,
                last_attached: 1_690_000_000,
            }
        );
    }

    #[test]
    fn reports_live_sessions_and_bells_by_worktree_from_a_private_server() {
        let Some(server) = PrivateServer::start() else {
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let (ringing, quiet, idle) = (
            tmp.path().join("ringing tree"),
            tmp.path().join("quiet tree"),
            tmp.path().join("no session"),
        );
        for dir in [&ringing, &quiet, &idle] {
            std::fs::create_dir(dir).unwrap();
        }
        let common_dir = PathBuf::from("/repo/.git");
        let name = |dir: &Path| {
            SessionNames::new(&common_dir, &dir.canonicalize().unwrap())
                .short()
                .to_owned()
        };
        server.new_session(
            &name(&ringing),
            &["/bin/sh", "-c", "printf '\\a'; exec sleep 60"],
        );
        server.new_session(&name(&quiet), &["/bin/sleep", "60"]);
        let worktrees = || {
            vec![
                ("ringing", common_dir.clone(), ringing.clone()),
                ("quiet", common_dir.clone(), quiet.clone()),
                ("idle", common_dir.clone(), idle.clone()),
            ]
        };

        // tmux flags the bell asynchronously.
        let mut found = Vec::new();
        for _ in 0..50 {
            found = match_sessions(&list_sessions(server.command()), worktrees());
            if found
                .iter()
                .any(|(key, activity)| *key == "ringing" && activity.bell)
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let keys: Vec<_> = found.iter().map(|(key, _)| *key).collect();
        assert_eq!(keys, ["ringing", "quiet"], "no session, no badge");
        assert!(found[0].1.bell);
        assert!(!found[1].1.bell);
        assert!(found[1].1.last_activity > 0);
        assert_eq!(found[1].1.last_attached, 0, "no client ever attached");

        // A server that isn't running is quiet: no sessions, no error.
        drop(server);
        assert!(list_sessions(Command::new("/nonexistent/tmux")).is_empty());
    }

    /// Why warm terminals report bells themselves (TRM-14): tmux doesn't flag
    /// a bell in the window an attached client shows, but passes it on to
    /// that client, which here is a hidden terminal nobody is looking at.
    #[test]
    fn a_hidden_terminal_hears_its_sessions_bell_that_tmux_does_not_flag() {
        use crate::{terminal::Console, terminal_config::Preferences};
        use iced::futures::{StreamExt, executor::block_on, stream};
        use std::time::{Duration, Instant};
        let Some(server) = PrivateServer::start() else {
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("ringing tree");
        std::fs::create_dir(&dir).unwrap();
        let dir = dir.canonicalize().unwrap();
        let name = SessionNames::new(Path::new("/repo/.git"), &dir)
            .short()
            .to_owned();
        // Rings once told to, so the client is attached first.
        server.new_session(
            &name,
            &["/bin/sh", "-c", "read x; printf '\\a'; exec sleep 60"],
        );

        // The app's terminal, attached as `prepare` would, but on the private server.
        let mut backend = settings(
            server.program.to_str().unwrap().to_owned(),
            &name,
            dir.clone(),
        );
        let socket = server.socket.to_str().unwrap().to_owned();
        backend.args = ["-S", &socket, "-f", "/dev/null", "-u"]
            .into_iter()
            .map(str::to_owned)
            .chain(backend.args.into_iter().skip(2)) // Drop `-L worktree-browser`.
            .collect();
        let mut console = Console::open(1, dir, backend, &Preferences::default(), 1.0)
            .expect("the terminal starts");
        // Read the terminal's events as its iced subscription would, on a
        // thread, so the test can give up instead of hanging.
        let recipe = iced::advanced::subscription::into_recipes(console.subscription())
            .pop()
            .unwrap();
        let mut events = recipe.stream(stream::empty().boxed());
        let (sender, received) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            block_on(async {
                while let Some(event) = events.next().await {
                    if sender.send(event).is_err() {
                        break;
                    }
                }
            });
        });
        // Feeds the terminal what arrives within 50 ms; false past the deadline.
        let deadline = Instant::now() + Duration::from_secs(10);
        let pump = |console: &mut Console| {
            while let Ok(event) = received.recv_timeout(Duration::from_millis(50)) {
                console.update(event);
            }
            Instant::now() < deadline
        };
        let attached = || {
            server
                .command()
                .args(["list-clients", "-t", &format!("={name}")])
                .output()
                .is_ok_and(|out| !out.stdout.is_empty())
        };
        while !attached() {
            assert!(pump(&mut console), "the terminal attaches");
        }
        assert!(succeeded(server.command().args([
            "send-keys",
            "-t",
            &format!("={name}:"),
            "Enter"
        ])));
        while !console.take_bell() {
            assert!(pump(&mut console), "the bell reaches the terminal");
        }
        let sessions = list_sessions(server.command());
        assert!(!sessions[&name].bell, "tmux left it unflagged");
        assert!(sessions[&name].last_attached > 0);
    }

    #[test]
    fn closing_a_worktrees_session_ends_it_and_leaves_other_sessions_running() {
        let Some(server) = PrivateServer::start() else {
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let (closing, other) = (
            tmp.path().join("closing tree"),
            tmp.path().join("other tree"),
        );
        for dir in [&closing, &other] {
            std::fs::create_dir(dir).unwrap();
        }
        let common_dir = Path::new("/repo/.git");
        let names = |dir: &Path| SessionNames::new(common_dir, &dir.canonicalize().unwrap());
        let closing_names = names(&closing);
        let other_name = names(&other).short().to_owned();
        // A session under each of the worktree's names, plus another worktree's.
        server.new_session(closing_names.short(), &["/bin/sleep", "60"]);
        server.new_session(&closing_names.legacy, &["/bin/sleep", "60"]);
        server.new_session(&other_name, &["/bin/sleep", "60"]);

        // The path is canonicalized first, as `prepare` does.
        let uncanonical = tmp.path().join("other tree/../closing tree");
        assert_eq!(
            close_session(|| server.command(), common_dir, &uncanonical),
            Ok(())
        );
        assert!(!has_session(server.command(), closing_names.short()));
        assert!(!has_session(server.command(), &closing_names.legacy));
        assert!(has_session(server.command(), &other_name));

        // Nothing left to close is not an error.
        assert_eq!(
            close_session(|| server.command(), common_dir, &closing),
            Ok(())
        );
    }

    #[test]
    fn migrates_tmux_session_in_place_and_preserves_a_conflicting_session() {
        let Ok(program) = find_tmux() else { return };
        let fixture = tempfile::tempdir().unwrap();
        let socket = fixture.path().join("tmux.sock");
        let tmux = || {
            let mut command = Command::new(&program);
            command.arg("-S").arg(&socket).args(["-f", "/dev/null"]);
            command
        };
        struct Server(Command);
        impl Drop for Server {
            fn drop(&mut self) {
                let _ = self.0.arg("kill-server").output();
            }
        }
        let _server = Server(tmux());
        let names = SessionNames::new(Path::new("/repo/.git"), Path::new("/repo"));
        let start =
            |name| succeeded(tmux().args(["new-session", "-d", "-s", name, "/bin/sleep", "60"]));
        let identity = |name: &str| {
            let out = tmux()
                .args([
                    "display-message",
                    "-p",
                    "-t",
                    &format!("={name}:"),
                    "#{session_id} #{pane_pid}",
                ])
                .output()
                .unwrap();
            assert!(out.status.success());
            out.stdout
        };
        assert!(start(&names.legacy));
        let original = identity(&names.legacy);
        assert_eq!(names.migrate(tmux), names.short());
        assert_eq!(identity(names.short()), original);
        assert!(!has_session(tmux(), &names.legacy));

        assert!(start(&names.legacy));
        let conflicting = identity(&names.legacy);
        assert_eq!(names.migrate(tmux), &names.legacy);
        assert_eq!(identity(&names.legacy), conflicting);
        assert_eq!(identity(names.short()), original);
    }
}
