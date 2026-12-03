# Worktree discovery and creation

**Goal:** Git alone defines which worktrees a project has and where they live.

## Reading worktrees

- Worktrees come from `git worktree list`, run in the project's anchor checkout. No Pi extension or other metadata is consulted.
- Paths with spaces, newlines or non-UTF-8 bytes are kept exactly. Malformed Git output is rejected rather than half-read.
- Each worktree shows its branch name, `Detached HEAD` or `Bare repository`.
- A worktree whose folder is missing, that Git marks prunable, or that is bare is **unavailable** and can't open a terminal.

## Refreshing

- Git is re-read at launch, on **Refresh**, when the window gains focus, and when a repository's Git metadata changes on disk. A worktree added, removed or switched outside the app shows up without clicking anything.
- The app never prunes or deletes a worktree itself.
- A failed refresh keeps the last good list, the selection, the terminal and the PR badges. The project row shows a red `!` whose tooltip gives the error and what to do.
- If the selected worktree disappears from Git, the selection falls back to the project overview and its terminal detaches.
- One refresh per project runs at a time, and an answer from before **Replace Anchor** is discarded.
- If the anchor path now belongs to another repository, refresh fails and asks for a new anchor.

## Unavailable worktrees

- The sidebar leaves unavailable worktrees out, except the selected one.
- The project's **⋮** menu lists them in a read-only dialog with each one's name, reason and path.

## New Worktree

- **New Worktree**, in the project's **⋮** menu, creates a worktree in a folder that doesn't exist yet and selects it. Its **Start from** choice is **New Branch** (the default), **Existing Branch** or **Pull Request**.
- **New Branch** creates the named branch at a base ref.
- **Existing Branch** offers a searchable list of local branches no worktree has checked out, then remote branches without a local one. It reads local refs only and never fetches.
- **Pull Request** offers a searchable list of the repository's open PRs from `gh`. It fetches the PR's branch, from the fork if needed, without prompting for credentials. A problem with `gh` is shown in the form.
- A local branch that already exists is checked out as it is, never reset.

## Manual checks

- Delete a bookmarked project's anchor folder while a worktree of another project is selected, focus the window, and hover the `!` on that project.
- Delete a linked worktree's folder, check its row disappears, open the list from the project's **⋮** menu, scroll it, and close it with Escape and with a click outside.
- In **New Worktree**, choose **Existing Branch**, type part of a branch name and pick it from the filtered list.
- In a GitHub checkout, choose **Pull Request**, search for a PR and create its worktree.

## Out of scope

- File-system event watchers. The app polls a few Git metadata files instead, so a commit on a nested branch (`feature/x`) doesn't trigger a refresh.
- Dirty-status scans.
- Removing or pruning worktrees.
