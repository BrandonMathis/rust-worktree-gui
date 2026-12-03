use crate::git;
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) fn run_git(cwd: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A new branch `name` from `HEAD`, the New Worktree form's default.
pub(crate) fn new_branch(name: &str) -> git::Start {
    git::Start::NewBranch {
        branch: name.to_owned(),
        base: "HEAD".to_owned(),
    }
}

pub(crate) fn fixture() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap().join("main checkout\n");
    std::fs::create_dir(&root).unwrap();
    run_git(&root, &["init", "-q", "-b", "main"]);
    run_git(&root, &["commit", "-qm", "initial", "--allow-empty"]);
    (tmp, root)
}

#[test]
fn checkout_subdirectory_and_linked_checkout_share_repository_identity() {
    let (_tmp, root) = fixture();
    let nested = root.join("nested");
    std::fs::create_dir(&nested).unwrap();
    run_git(
        &root,
        &["worktree", "add", "-qb", "topic", "../linked checkout"],
    );
    let linked = root.with_file_name("linked checkout");
    let main = git::discover(&root).unwrap();
    assert_eq!(main.root, root);
    assert_eq!(git::discover(&nested).unwrap(), main);
    let other = git::discover(&linked).unwrap();
    assert_eq!(other.root, linked);
    assert_eq!(main.common_dir, other.common_dir);
    assert_eq!(
        git::inventory(&main).unwrap(),
        git::inventory(&other).unwrap()
    );
}

#[test]
fn refresh_finds_external_additions_and_missing_directories() {
    let (_tmp, root) = fixture();
    let main = git::discover(&root).unwrap();
    assert_eq!(git::inventory(&main).unwrap().len(), 1);
    let relative = "../detached checkout\n";
    run_git(
        &root,
        &["worktree", "add", "-q", "--detach", relative, "HEAD"],
    );
    let detached = root.with_file_name("detached checkout\n");
    let trees = git::inventory(&main).unwrap();
    assert_eq!(trees.len(), 2);
    assert_eq!(trees[1].path, detached);
    assert_eq!(trees[1].label(), "Detached HEAD");
    assert!(trees[1].unavailable_reason().is_none());
    // The sidebar sorts by when each directory was created (UI-18).
    assert!(trees[1].created.is_some() && trees[1].created >= trees[0].created);

    std::fs::remove_dir_all(&detached).unwrap();
    let trees = git::inventory(&main).unwrap();
    assert_eq!(trees.len(), 2);
    assert_eq!(trees[1].path, detached);
    assert!(trees[1].prunable.is_some());
    assert_eq!(trees[1].created, None);
    assert!(trees[1].unavailable_reason().is_some());

    run_git(&root, &["worktree", "prune"]);
    assert_eq!(git::inventory(&main).unwrap().len(), 1);
}

#[test]
fn missing_anchor_is_an_error_but_a_live_checkout_can_replace_it() {
    let (_tmp, root) = fixture();
    run_git(&root, &["worktree", "add", "-qb", "old", "../old checkout"]);
    let old = root.with_file_name("old checkout");
    let anchor = git::discover(&old).unwrap();
    run_git(&root, &["worktree", "remove", "../old checkout"]);
    assert!(
        git::inventory(&anchor)
            .unwrap_err()
            .contains("Checkout not found")
    );
    let live = git::discover(&root).unwrap();
    assert_eq!(live.common_dir, anchor.common_dir);
    assert_eq!(git::inventory(&live).unwrap().len(), 1);
}

#[test]
fn creating_a_project_initializes_git_without_overwriting_an_existing_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let parent = tmp.path().canonicalize().unwrap();
    let folder = parent.join("New project");
    let checkout = git::new_project(&folder).unwrap();
    assert_eq!(checkout.root, folder);
    assert_eq!(git::discover(&folder).unwrap(), checkout);
    assert_eq!(git::inventory(&checkout).unwrap().len(), 1);
    assert!(git::new_project(&folder).is_err());
    let error = git::add_worktree(
        &checkout,
        &folder,
        &new_branch("first"),
        &parent.join("first"),
    )
    .unwrap_err();
    assert!(error.contains("make its first commit"));
    assert!(!parent.join("first").exists());
}

#[test]
fn creating_a_worktree_uses_the_requested_branch_base_and_destination() {
    let (_tmp, root) = fixture();
    let project = git::discover(&root).unwrap();
    let destination = root.with_file_name("Feature checkout");
    let created =
        git::add_worktree(&project, &root, &new_branch("feature/new"), &destination).unwrap();
    assert_eq!(created, destination);
    let trees = git::inventory(&project).unwrap();
    assert_eq!(trees[1].path, destination);
    assert_eq!(trees[1].branch.as_deref(), Some("feature/new"));
    assert_eq!(trees[0].head, trees[1].head);
    assert!(git::add_worktree(&project, &root, &new_branch("another"), &destination).is_err());
    assert!(
        git::add_worktree(
            &project,
            &root,
            &new_branch("-bad"),
            &root.with_file_name("bad")
        )
        .is_err()
    );
    assert_eq!(git::inventory(&project).unwrap().len(), 2);
}

/// A clone of a fresh fixture, as if from GitHub's `acme/widgets`: the origin
/// is a bare repository at `…/acme/widgets.git`, so `remote_for` matches it to
/// `https://github.com/acme/widgets`. Returns the temp dir, the origin and the
/// clone's root.
fn cloned_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let (tmp, upstream) = fixture();
    let origin = tmp.path().canonicalize().unwrap().join("acme/widgets.git");
    std::fs::create_dir_all(&origin).unwrap();
    run_git(&origin, &["init", "-q", "--bare"]);
    run_git(&upstream, &["push", "-q", origin.to_str().unwrap(), "main"]);
    let clone = tmp.path().canonicalize().unwrap().join("my clone");
    run_git(
        tmp.path(),
        &[
            "clone",
            "-q",
            origin.to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );
    (tmp, origin, clone)
}

/// Commits on a new branch `name` in `checkout` and pushes it to `refspec` on
/// `origin`, then deletes the local branch. Returns the commit.
fn push_commit(checkout: &Path, origin: &Path, name: &str, refspec: &str) -> String {
    run_git(checkout, &["switch", "-qc", name]);
    run_git(checkout, &["commit", "-qm", name, "--allow-empty"]);
    let commit = head_of(checkout, "HEAD");
    let push = format!("HEAD:{refspec}");
    run_git(checkout, &["push", "-q", origin.to_str().unwrap(), &push]);
    run_git(checkout, &["switch", "-q", "main"]);
    run_git(checkout, &["branch", "-qD", name]);
    commit
}

fn head_of(checkout: &Path, revision: &str) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(checkout)
        .args(["rev-parse", revision])
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[test]
fn existing_branches_leave_out_checked_out_ones_and_remote_duplicates() {
    let (_tmp, origin, clone) = cloned_fixture();
    push_commit(&clone, &origin, "remote-only", "refs/heads/remote-only");
    push_commit(&clone, &origin, "both", "refs/heads/both");
    run_git(&clone, &["fetch", "-q"]);
    run_git(&clone, &["branch", "-q", "both", "origin/both"]);
    run_git(&clone, &["branch", "-q", "free"]);
    run_git(&clone, &["worktree", "add", "-qb", "busy", "../busy tree"]);

    let listed = git::branches(&clone).unwrap();
    let remote = |name: &str| git::BranchRef::Remote {
        remote: "origin".into(),
        name: name.into(),
    };
    assert_eq!(
        listed,
        [
            git::BranchRef::Local("both".into()),
            git::BranchRef::Local("free".into()),
            remote("remote-only"),
        ],
        "main and busy are checked out; origin/main and origin/both have local branches; origin/HEAD is a pointer"
    );
    assert_eq!(remote("remote-only").to_string(), "origin/remote-only");
}

#[test]
fn a_worktree_can_check_out_an_existing_local_or_remote_branch() {
    let (_tmp, origin, clone) = cloned_fixture();
    let project = git::discover(&clone).unwrap();
    let pushed = push_commit(
        &clone,
        &origin,
        "feature/remote",
        "refs/heads/feature/remote",
    );
    run_git(&clone, &["fetch", "-q"]);
    run_git(&clone, &["branch", "-q", "feature/local"]);
    let local = head_of(&clone, "feature/local");

    let start = git::Start::Branch(git::BranchRef::Local("feature/local".into()));
    let destination = clone.with_file_name("local tree");
    git::add_worktree(&project, &clone, &start, &destination).unwrap();
    let start = git::Start::Branch(git::BranchRef::Remote {
        remote: "origin".into(),
        name: "feature/remote".into(),
    });
    let tracking = clone.with_file_name("remote tree");
    git::add_worktree(&project, &clone, &start, &tracking).unwrap();

    let trees = git::inventory(&project).unwrap();
    assert_eq!(trees[1].branch.as_deref(), Some("feature/local"));
    assert_eq!(trees[1].head.as_deref(), Some(local.as_str()));
    assert_eq!(trees[2].branch.as_deref(), Some("feature/remote"));
    assert_eq!(trees[2].head.as_deref(), Some(pushed.as_str()));
    assert_eq!(
        head_of(&tracking, "@{upstream}"),
        pushed,
        "the new local branch tracks the remote one"
    );

    // A branch can be checked out in only one worktree, and Git says why.
    let again = git::Start::Branch(git::BranchRef::Local("feature/local".into()));
    let error =
        git::add_worktree(&project, &clone, &again, &clone.with_file_name("again")).unwrap_err();
    assert!(error.contains("feature/local"), "{error}");
}

#[test]
fn a_worktree_can_check_out_a_pull_request_from_this_repository_or_a_fork() {
    let (_tmp, origin, clone) = cloned_fixture();
    let project = git::discover(&clone).unwrap();
    let ours = push_commit(&clone, &origin, "topic", "refs/heads/feature/pr");
    // GitHub keeps a fork's PR head only under `refs/pull/<n>/head`.
    let fork = push_commit(&clone, &origin, "fork", "refs/pull/8/head");
    let pr = |number: u64, branch: &str, fork: bool| {
        git::Start::PullRequest(git::PullRequestHead {
            number,
            branch: branch.into(),
            fork,
            repository: "https://github.com/acme/widgets".into(),
        })
    };

    let same_repo = clone.with_file_name("pr 7");
    git::add_worktree(&project, &clone, &pr(7, "feature/pr", false), &same_repo).unwrap();
    let forked = clone.with_file_name("pr 8");
    git::add_worktree(&project, &clone, &pr(8, "main", true), &forked).unwrap();

    let trees = git::inventory(&project).unwrap();
    assert_eq!(trees[1].branch.as_deref(), Some("feature/pr"));
    assert_eq!(trees[1].head.as_deref(), Some(ours.as_str()));
    assert_eq!(head_of(&same_repo, "@{upstream}"), ours, "tracks origin");
    assert_eq!(
        trees[2].branch.as_deref(),
        Some("pr-8"),
        "a fork's branch name could clash with ours"
    );
    assert_eq!(trees[2].head.as_deref(), Some(fork.as_str()));

    // A local branch for the PR already exists: it's checked out as it is.
    run_git(
        &same_repo,
        &["commit", "-qm", "local work", "--allow-empty"],
    );
    let local_work = head_of(&same_repo, "HEAD");
    run_git(&clone, &["worktree", "remove", same_repo.to_str().unwrap()]);
    let reopened = clone.with_file_name("pr 7 again");
    git::add_worktree(&project, &clone, &pr(7, "feature/pr", false), &reopened).unwrap();
    assert_eq!(head_of(&reopened, "HEAD"), local_work, "never reset");
}

#[test]
fn a_folder_outside_git_is_a_readable_error() {
    let tmp = tempfile::tempdir().unwrap();
    let error = git::discover(tmp.path()).unwrap_err();
    assert!(
        error.contains("git rev-parse --show-toplevel failed"),
        "{error}"
    );
}

#[test]
fn projects_are_named_after_the_repository_not_the_anchor_checkout() {
    use std::ffi::OsStr;
    let (tmp, root) = fixture();
    run_git(
        &root,
        &[
            "worktree",
            "add",
            "-qb",
            "feature-x",
            "../feature-x checkout",
        ],
    );
    let main = git::discover(&root).unwrap();
    let linked = git::discover(&root.with_file_name("feature-x checkout")).unwrap();
    assert_eq!(main.repository_name(), OsStr::new("main checkout\n"));
    assert_eq!(linked.repository_name(), OsStr::new("main checkout\n"));

    // A bare repository: `shared repo.git` is named without its `.git` suffix.
    let parent = tmp.path().canonicalize().unwrap();
    let bare = parent.join("shared repo.git");
    run_git(
        &parent,
        &[
            "clone",
            "-q",
            "--bare",
            "main checkout\n",
            "shared repo.git",
        ],
    );
    run_git(
        &bare,
        &["worktree", "add", "-q", "../bare checkout", "main"],
    );
    let checkout = git::discover(&parent.join("bare checkout")).unwrap();
    assert_eq!(checkout.repository_name(), OsStr::new("shared repo"));

    // A bare repository hidden inside its project folder is named after the folder.
    let project = parent.join("my project");
    std::fs::create_dir(&project).unwrap();
    run_git(
        &project,
        &["clone", "-q", "--bare", "../main checkout\n", ".bare"],
    );
    run_git(
        &project.join(".bare"),
        &["worktree", "add", "-q", "../main", "main"],
    );
    let checkout = git::discover(&project.join("main")).unwrap();
    assert_eq!(checkout.repository_name(), OsStr::new("my project"));
}
