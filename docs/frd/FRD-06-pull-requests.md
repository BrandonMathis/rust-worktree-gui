# Pull request badges

**Goal:** the user sees which worktrees have a pull request and can open it in one click.

## Lookup

- The app lists a project's pull requests with one `gh pr list` call, using the user's existing `gh` login.
- It runs when the project's worktrees load, on **Refresh**, and when a worktree on another branch is selected. Automatic refreshes list again only when a worktree is new or changed branch.
- The lookup never prompts and is stopped after a few seconds. A missing or logged-out `gh`, an error or a timeout hides the badges silently.

## Matching

- A worktree is matched to the PR whose head branch is its branch. PRs from forks are ignored, because a fork can reuse any branch name.
- If several PRs share the branch, an open or draft one wins over a closed or merged one, then the most recent.
- Detached HEAD and unavailable worktrees never get a badge.

## Badges

- The badge shows the PR's number and state (open, draft, closed or merged). The header shows the selected worktree's badge and the sidebar shows every worktree's.
- Clicking the badge opens the PR in the default browser. Only `https://…/pull/<N>` URLs are accepted.
- A refresh keeps the badges until the new answer arrives, so they don't flicker. A badge is dropped at once if its worktree disappeared or changed branch.
