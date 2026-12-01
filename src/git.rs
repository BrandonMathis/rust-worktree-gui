use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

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
        tree.directory_exists = tree.path.is_dir();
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

pub fn add_worktree(
    anchor: &Checkout,
    source: &Path,
    branch: &str,
    destination: &Path,
    base: &str,
) -> Result<PathBuf, String> {
    let source_checkout = discover(source)?;
    if source_checkout.root != source || source_checkout.common_dir != anchor.common_dir {
        return Err(
            "The source checkout no longer belongs to this project. Refresh and try again.".into(),
        );
    }
    if branch.is_empty() || branch.starts_with('-') || destination.symlink_metadata().is_ok() {
        return Err(
            "Use a valid new branch and a destination folder that does not exist yet.".into(),
        );
    }
    git(
        source,
        &["check-ref-format", &format!("refs/heads/{branch}")],
    )?;
    let revision = git(
        source,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{base}^{{commit}}"),
        ],
    );
    let worktree_add = [
        OsStr::new("-c"),
        OsStr::new("core.hooksPath=/dev/null"),
        OsStr::new("worktree"),
        OsStr::new("add"),
    ];
    match revision {
        Ok(revision) => {
            let revision = String::from_utf8_lossy(&revision);
            let mut args = worktree_add.to_vec();
            args.extend([
                OsStr::new("-b"),
                OsStr::new(branch),
                OsStr::new("--"),
                destination.as_os_str(),
                OsStr::new(revision.trim()),
            ]);
            git_args_with(source, &args, CHECKOUT_TIMEOUT)?;
        }
        // A repository with no commits yet (fresh from `git init` or New Project)
        // has nothing to branch from, so the worktree starts on a new empty branch
        // instead. Only the default base does this: an explicit base that doesn't
        // resolve is a typo and stays an error.
        Err(_) if base == "HEAD" && has_unborn_head(source) => {
            let mut args = worktree_add.to_vec();
            args.extend([
                OsStr::new("--orphan"),
                OsStr::new("-b"),
                OsStr::new(branch),
                OsStr::new("--"),
                destination.as_os_str(),
            ]);
            git_args_with(source, &args, CHECKOUT_TIMEOUT).map_err(|error| {
                format!(
                    "This repository has no commits yet, so the worktree must start on an empty branch, which needs Git 2.42 or newer (`brew upgrade git`). Or make the first commit and try again. {error}"
                )
            })?;
        }
        Err(error) => {
            return Err(format!("Base ref {base} must point to a commit. {error}"));
        }
    }
    Ok(destination
        .canonicalize()
        .unwrap_or_else(|_| destination.to_path_buf()))
}

/// True when `checkout`'s HEAD names a branch that has no commit yet, as in a
/// repository straight after `git init`. A detached or broken HEAD is not unborn.
fn has_unborn_head(checkout: &Path) -> bool {
    git(checkout, &["symbolic-ref", "--quiet", "HEAD"]).is_ok()
        && git(checkout, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_err()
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
