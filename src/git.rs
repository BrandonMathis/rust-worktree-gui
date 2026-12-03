use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::runner::{self, Tool};

/// Limit for quick Git queries (`rev-parse`, `worktree list`). A hung Git (for example
/// on an unreachable network volume) then fails the refresh instead of blocking it.
const QUERY_TIMEOUT: Duration = Duration::from_secs(30);
/// Limit for commands that write files: `init` and `worktree add` check out a tree.
const CHECKOUT_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    pub root: PathBuf,
    pub common_dir: PathBuf,
}

impl Checkout {
    /// The repository's name, taken from its common Git directory rather than from
    /// the anchor checkout, so a project added from (or re-anchored to) a linked
    /// worktree such as `feature-x` is still labeled after the repository.
    ///
    /// - `…/repo/.git` (a normal repository) is named `repo`. Any hidden folder is
    ///   treated the same way, so a bare repository kept as `…/project/.bare` beside
    ///   its worktrees is named `project`.
    /// - `…/repo.git` or `…/repo` (a bare repository) is named `repo`.
    ///
    /// It returns an `OsStr` borrowed from the path; convert it lossily only to display it.
    pub fn repository_name(&self) -> &OsStr {
        let common = &self.common_dir;
        let folder = match common.file_name() {
            Some(name) if name.as_bytes().starts_with(b".") => {
                common.parent().and_then(Path::file_name)
            }
            name => name,
        };
        // Fall back to the checkout's folder for odd layouts such as a common dir at `/`.
        let name = folder
            .or_else(|| self.root.file_name())
            .unwrap_or(self.root.as_os_str());
        match name.as_bytes().strip_suffix(b".git") {
            Some(stem) if !stem.is_empty() => OsStr::from_bytes(stem),
            _ => name,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub detached: bool,
    pub bare: bool,
    pub locked: Option<String>,
    pub prunable: Option<String>,
    pub directory_exists: bool,
    /// When the worktree's directory was created (its birth time), if the
    /// file system records it. The sidebar lists the newest first by default.
    pub created: Option<SystemTime>,
}

impl Worktree {
    pub fn label(&self) -> &str {
        if self.bare {
            "Bare repository"
        } else if self.detached {
            "Detached HEAD"
        } else {
            self.branch.as_deref().unwrap_or("Unknown branch")
        }
    }

    pub fn unavailable_reason(&self) -> Option<&str> {
        if self.bare {
            Some("Bare repository (no working directory)")
        } else if !self.directory_exists {
            Some("Worktree directory is unavailable")
        } else if self.prunable.is_some() {
            Some("Git marks this worktree prunable")
        } else {
            None
        }
    }
}

pub fn discover(picked: &Path) -> Result<Checkout, String> {
    let root = git_path(picked, &["rev-parse", "--show-toplevel"])?;
    let common_dir = git_path(
        &root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    Ok(Checkout { root, common_dir })
}

pub fn inventory(anchor: &Checkout) -> Result<Vec<Worktree>, String> {
    if !anchor.root.is_dir() {
        return Err(format!("Checkout not found: {}", anchor.root.display()));
    }
    if discover(&anchor.root)? != *anchor {
        return Err(format!(
            "{} no longer points to the saved checkout. Pick a live checkout to replace the anchor.",
            anchor.root.display()
        ));
    }

    let bytes = git(&anchor.root, &["worktree", "list", "--porcelain", "-z"])?;
    let mut worktrees = parse_worktrees(&bytes)?;
    for tree in &mut worktrees {
        // One `stat` gives both answers. `created()` is the birth time, which
        // macOS records; it is `Err` on file systems that don't.
        let metadata = std::fs::metadata(&tree.path).ok();
        tree.directory_exists = metadata.as_ref().is_some_and(std::fs::Metadata::is_dir);
        tree.created = metadata.and_then(|metadata| metadata.created().ok());
    }
    Ok(worktrees)
}

pub fn new_project(destination: &Path) -> Result<Checkout, String> {
    std::fs::create_dir(destination)
        .map_err(|error| format!("Could not create {}: {error}", destination.display()))?;
    if let Err(error) = git_args_with(
        destination,
        &[OsStr::new("init"), OsStr::new("--quiet")],
        CHECKOUT_TIMEOUT,
    ) {
        // Never remove files or an existing directory on failure.
        let _ = std::fs::remove_dir(destination);
        return Err(error);
    }
    discover(destination).map_err(|error| {
        format!(
            "Git was initialized in {}, but it could not be opened: {error}",
            destination.display()
        )
    })
}

/// What a new worktree checks out (the New Worktree form's **Start from**).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Start {
    /// A new branch named `branch`, starting at the commit `base` names.
    NewBranch { branch: String, base: String },
    /// A branch that already exists, local or on a remote.
    Branch(BranchRef),
    /// The head commit of a GitHub pull request.
    PullRequest(PullRequestHead),
}

/// An existing branch a worktree can check out.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BranchRef {
    /// `refs/heads/<name>`.
    Local(String),
    /// `refs/remotes/<remote>/<name>`. Checking it out creates a local branch
    /// `<name>` that tracks it.
    Remote { remote: String, name: String },
}

impl BranchRef {
    /// The local branch the worktree ends up on.
    pub fn local_name(&self) -> &str {
        match self {
            Self::Local(name) | Self::Remote { name, .. } => name,
        }
    }
}

/// `Display` is what the branch dropdown shows and searches.
impl std::fmt::Display for BranchRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Local(name) => f.write_str(name),
            Self::Remote { remote, name } => write!(f, "{remote}/{name}"),
        }
    }
}

/// What Git needs to check out a pull request (see `pull_request::Open`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PullRequestHead {
    pub number: u64,
    /// The head branch's name in the repository it lives in.
    pub branch: String,
    /// Whether the head branch lives in a fork rather than this repository.
    pub fork: bool,
    /// The base repository as `https://host/owner/name`, taken from the PR's URL.
    pub repository: String,
}

impl PullRequestHead {
    /// The local branch the worktree checks out: the head branch itself for a PR
    /// from this repository, `pr-<number>` for a fork's, whose branch name
    /// (often `main` or `patch-1`) could clash with one here.
    pub fn local_branch(&self) -> String {
        if self.fork {
            format!("pr-{}", self.number)
        } else {
            self.branch.clone()
        }
    }
}

/// The branches a new worktree can check out: local branches not checked out in
/// any worktree (Git allows a branch in only one), then remote-tracking branches
/// that have no local branch of the same name. Reads local refs only; nothing is
/// fetched. Ref names that aren't UTF-8 are left out, since they couldn't be
/// passed back to Git exactly.
pub fn branches(cwd: &Path) -> Result<Vec<BranchRef>, String> {
    let remotes = git(cwd, &["remote"])?;
    let remotes: Vec<&str> = std::str::from_utf8(&remotes)
        .unwrap_or_default()
        .lines()
        .collect();
    // Ref names can't contain control characters, so a tab separates fields
    // safely. `%(worktreepath)` is printed only as a flag: paths may contain
    // tabs and newlines.
    let refs = git(
        cwd,
        &[
            "for-each-ref",
            "--format=%(refname)\t%(symref)\t%(if)%(worktreepath)%(then)checked-out%(end)",
            "refs/heads",
            "refs/remotes",
        ],
    )?;
    let mut local = std::collections::BTreeSet::new();
    let mut listed = Vec::new();
    for line in refs.split(|&byte| byte == b'\n') {
        let Ok(line) = std::str::from_utf8(line) else {
            continue;
        };
        let mut fields = line.split('\t');
        let (Some(refname), Some(symref), Some(checked_out)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if let Some(name) = refname.strip_prefix("refs/heads/") {
            local.insert(name.to_owned());
            if checked_out.is_empty() {
                listed.push(BranchRef::Local(name.to_owned()));
            }
        } else if let Some(rest) = refname.strip_prefix("refs/remotes/")
            && symref.is_empty() // `origin/HEAD` points at another branch.
            // Remote names may contain `/`, so prefer the longest that matches.
            && let Some(remote) = remotes
                .iter()
                .filter(|remote| rest.starts_with(&format!("{remote}/")))
                .max_by_key(|remote| remote.len())
        {
            let name = &rest[remote.len() + 1..];
            listed.push(BranchRef::Remote {
                remote: (*remote).to_owned(),
                name: name.to_owned(),
            });
        }
    }
    // `for-each-ref` lists `refs/heads` first, so every local name is known now.
    listed.retain(|branch| match branch {
        BranchRef::Local(_) => true,
        BranchRef::Remote { name, .. } => !local.contains(name),
    });
    Ok(listed)
}

/// Creates a linked worktree at `destination` (which must not exist yet) that
/// checks out `start`. Git runs in `source`, a live checkout of the project that
/// resolves the new branch's base. Blocking: run it with `background(...)`.
///
/// Only a pull request touches the network: it fetches the PR's head from the
/// remote that points to its repository (or from the repository's URL if none
/// does). An existing local branch is checked out as it is, never reset.
pub fn add_worktree(
    anchor: &Checkout,
    source: &Path,
    start: &Start,
    destination: &Path,
) -> Result<PathBuf, String> {
    let source_checkout = discover(source)?;
    if source_checkout.root != source || source_checkout.common_dir != anchor.common_dir {
        return Err(
            "The source checkout no longer belongs to this project. Refresh and try again.".into(),
        );
    }
    if destination.symlink_metadata().is_ok() {
        return Err(format!(
            "{} already exists. Choose another folder name.",
            destination.display()
        ));
    }
    match start {
        Start::NewBranch { branch, base } => {
            check_new_branch(source, branch)?;
            let revision = commit_of(source, base).map_err(|error| format!("Base ref {base} must point to a commit. For a new repository, make its first commit before adding a worktree. {error}"))?;
            worktree_add(source, &["-b", branch], destination, &revision)?;
        }
        Start::Branch(BranchRef::Local(name)) => {
            if !local_branch_exists(source, name) {
                return Err(format!("Branch {name} no longer exists. Choose another."));
            }
            worktree_add(source, &[], destination, name)?;
        }
        Start::Branch(BranchRef::Remote { remote, name }) => {
            check_new_branch(source, name)?;
            let tracked = format!("refs/remotes/{remote}/{name}");
            worktree_add(source, &["--track", "-b", name], destination, &tracked)?;
        }
        Start::PullRequest(pr) => add_pull_request_worktree(source, pr, destination)?,
    }
    Ok(destination
        .canonicalize()
        .unwrap_or_else(|_| destination.to_path_buf()))
}

fn add_pull_request_worktree(
    source: &Path,
    pr: &PullRequestHead,
    destination: &Path,
) -> Result<(), String> {
    let branch = pr.local_branch();
    if local_branch_exists(source, &branch) {
        return worktree_add(source, &[], destination, &branch);
    }
    check_new_branch(source, &branch)?;
    let remote = remote_for(source, &pr.repository);
    // A PR from this repository: fetch its branch like `git fetch` would and
    // track it, so pull and push work as usual in the new worktree.
    if !pr.fork
        && let Some(remote) = &remote
    {
        let tracked = format!("refs/remotes/{remote}/{branch}");
        fetch(source, remote, &format!("+refs/heads/{branch}:{tracked}"))?;
        return worktree_add(source, &["--track", "-b", &branch], destination, &tracked);
    }
    // A fork's PR (or no remote for this repository): GitHub keeps every PR's
    // head at `refs/pull/<n>/head` in the base repository.
    let from = remote.unwrap_or_else(|| format!("{}.git", pr.repository));
    fetch(source, &from, &format!("refs/pull/{}/head", pr.number))?;
    let revision = commit_of(source, "FETCH_HEAD")?;
    worktree_add(source, &["-b", &branch], destination, &revision)
}

/// Fails unless `branch` is a valid name for a branch that doesn't exist yet.
fn check_new_branch(source: &Path, branch: &str) -> Result<(), String> {
    if branch.is_empty()
        || branch.starts_with('-')
        || git(
            source,
            &["check-ref-format", &format!("refs/heads/{branch}")],
        )
        .is_err()
    {
        return Err(format!("{branch:?} is not a valid branch name."));
    }
    if local_branch_exists(source, branch) {
        return Err(format!(
            "A branch named {branch} already exists. Choose it under Existing Branch instead."
        ));
    }
    Ok(())
}

fn local_branch_exists(source: &Path, branch: &str) -> bool {
    git(
        source,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
    .is_ok()
}

/// The full commit hash `revision` names.
fn commit_of(source: &Path, revision: &str) -> Result<String, String> {
    let hash = git(
        source,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{revision}^{{commit}}"),
        ],
    )?;
    Ok(String::from_utf8_lossy(&hash).trim().to_owned())
}

/// `git worktree add <options> -- <destination> <commit-ish>`, without running
/// the repository's hooks.
fn worktree_add(
    source: &Path,
    options: &[&str],
    destination: &Path,
    commit: &str,
) -> Result<(), String> {
    let mut args: Vec<&OsStr> = ["-c", "core.hooksPath=/dev/null", "worktree", "add"]
        .into_iter()
        .chain(options.iter().copied())
        .chain(["--"])
        .map(OsStr::new)
        .collect();
    args.push(destination.as_os_str());
    args.push(OsStr::new(commit));
    git_args_with(source, &args, CHECKOUT_TIMEOUT).map(drop)
}

fn fetch(source: &Path, from: &str, refspec: &str) -> Result<(), String> {
    let args = [
        "-c",
        "core.hooksPath=/dev/null",
        "fetch",
        "--no-tags",
        "--",
        from,
        refspec,
    ];
    let args: Vec<&OsStr> = args.into_iter().map(OsStr::new).collect();
    git_args_with(source, &args, CHECKOUT_TIMEOUT).map(drop)
}

/// The remote whose URL points to `repository` (`https://host/owner/name`),
/// compared by `owner/name` so SSH, HTTPS and host-alias URLs all match.
fn remote_for(source: &Path, repository: &str) -> Option<String> {
    let wanted = owner_and_name(repository)?;
    // Exits with an error when no remote is configured: then there's no match.
    let config = git(source, &["config", "--get-regexp", r"^remote\..*\.url$"]).ok()?;
    String::from_utf8_lossy(&config).lines().find_map(|line| {
        let (key, url) = line.split_once(' ')?;
        let name = key.strip_prefix("remote.")?.strip_suffix(".url")?;
        (owner_and_name(url)? == wanted).then(|| name.to_owned())
    })
}

/// `owner/name` (lowercase) from a repository URL or path: the last two path
/// segments, without a trailing `/` or `.git`. `git@host:owner/name.git`,
/// `https://host/owner/name` and `/srv/owner/name.git` all work.
fn owner_and_name(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    let mut segments = url.rsplit(['/', ':']);
    let name = segments.next().filter(|s| !s.is_empty())?;
    let owner = segments.next().filter(|s| !s.is_empty())?;
    Some(format!("{owner}/{name}").to_lowercase())
}

fn git(cwd: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let args: Vec<_> = args.iter().map(OsStr::new).collect();
    git_args(cwd, &args)
}

fn git_args(cwd: &Path, args: &[&OsStr]) -> Result<Vec<u8>, String> {
    git_args_with(cwd, args, QUERY_TIMEOUT)
}

fn git_args_with(cwd: &Path, args: &[&OsStr], timeout: Duration) -> Result<Vec<u8>, String> {
    run_git(&runner::find(Tool::Git)?, cwd, args, timeout)
}

/// Runs `program` as Git. `runner::command` removes the Git environment overrides,
/// so if the app is started from a Git hook it still uses the chosen checkout,
/// not the hook's repository.
fn run_git(
    program: &Path,
    cwd: &Path,
    args: &[&OsStr],
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    let shown = args
        .iter()
        .map(|arg| arg.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");
    let mut command = runner::command(program);
    command.arg("-C").arg(cwd).args(args);
    // A fetch must fail rather than wait for a password nobody can type.
    command.env("GIT_TERMINAL_PROMPT", "0");
    let output = runner::run(&mut command, timeout).map_err(|error| match error {
        runner::RunError::TimedOut(_) => format!(
            "git {shown} in {} {error}. Refresh to try again.",
            cwd.display()
        ),
        _ => format!("Could not run Git: {error}"),
    })?;
    if !output.status.success() {
        return Err(format!(
            "git {shown} failed in {} ({}): {}",
            cwd.display(),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}

fn git_path(cwd: &Path, args: &[&str]) -> Result<PathBuf, String> {
    let mut bytes = git(cwd, args)?;
    // Strip only Git's terminator: even a trailing newline can be part of the path.
    if bytes.pop() != Some(b'\n') || bytes.is_empty() {
        return Err(format!("Git did not return a path for {}", cwd.display()));
    }
    let path = PathBuf::from(OsString::from_vec(bytes));
    path.canonicalize()
        .map_err(|err| format!("Could not resolve {}: {err}", path.display()))
}

fn parse_worktrees(output: &[u8]) -> Result<Vec<Worktree>, String> {
    let invalid = || "Git returned malformed worktree inventory".to_owned();
    let mut trees = Vec::new();
    let mut current: Option<Worktree> = None;
    // Each attribute ends in NUL and each record ends in an additional NUL.
    for attribute in output
        .strip_suffix(b"\0")
        .ok_or_else(invalid)?
        .split(|&byte| byte == 0)
    {
        if attribute.is_empty() {
            trees.push(current.take().ok_or_else(invalid)?);
            continue;
        }
        let (key, value) = attribute
            .iter()
            .position(|&byte| byte == b' ')
            .map_or((attribute, &b""[..]), |i| {
                (&attribute[..i], &attribute[i + 1..])
            });
        if key == b"worktree" {
            let path = PathBuf::from(OsString::from_vec(value.to_vec()));
            if !path.is_absolute() || current.is_some() {
                return Err(invalid());
            }
            current = Some(Worktree {
                path,
                branch: None,
                head: None,
                detached: false,
                bare: false,
                locked: None,
                prunable: None,
                directory_exists: false,
                created: None,
            });
        } else {
            let tree = current.as_mut().ok_or_else(invalid)?;
            let label = |value: &[u8]| String::from_utf8_lossy(value).into_owned();
            match key {
                b"branch" => {
                    tree.branch = Some(label(value.strip_prefix(b"refs/heads/").unwrap_or(value)))
                }
                b"HEAD" => tree.head = Some(label(value)),
                b"detached" => tree.detached = true,
                b"bare" => tree.bare = true,
                b"locked" => tree.locked = Some(label(value)),
                b"prunable" => tree.prunable = Some(label(value)),
                _ => {} // Allow future porcelain attributes.
            }
        }
    }
    if current.is_some() {
        return Err(invalid());
    }
    Ok(trees)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hung_git_fails_with_a_readable_error_instead_of_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let git = crate::runner::tests::script(dir.path(), "git", "exec /bin/sleep 30");
        let error = run_git(
            &git,
            dir.path(),
            &[OsStr::new("worktree"), OsStr::new("list")],
            Duration::from_millis(200),
        )
        .unwrap_err();
        assert!(error.starts_with("git worktree list in "), "{error}");
        assert!(
            error.ends_with("did not finish within 200 ms and was stopped. Refresh to try again."),
            "{error}"
        );
    }

    #[test]
    fn preserves_paths_and_parses_flags() {
        let trees = parse_worktrees(
            b"worktree /path with spaces\n\xff\0HEAD 0123456\0branch refs/heads/topic/sub\0locked\0future field\0\0\
              worktree /missing\0HEAD 7654321\0detached\0prunable gitdir file points\nto non-existent location\0\0\
              worktree /bare\0bare\0\0",
        ).unwrap();
        assert_eq!(
            trees[0].path.as_os_str().as_bytes(),
            b"/path with spaces\n\xff"
        );
        assert_eq!(trees[0].label(), "topic/sub");
        assert_eq!(trees[0].locked.as_deref(), Some(""));
        assert_eq!(trees[1].label(), "Detached HEAD");
        assert_eq!(trees[1].head.as_deref(), Some("7654321"));
        assert_eq!(
            trees[1].prunable.as_deref(),
            Some("gitdir file points\nto non-existent location")
        );
        assert_eq!(trees[2].label(), "Bare repository");
    }

    #[test]
    fn rejects_truncated_or_malformed_output() {
        for invalid in [
            &b""[..],
            b"worktree /path\0HEAD 0123456\0",
            b"worktree /path\0worktree /other\0\0",
            b"branch refs/heads/main\0\0",
            b"worktree relative\0\0",
        ] {
            assert!(parse_worktrees(invalid).is_err(), "{invalid:?}");
        }
    }
}
