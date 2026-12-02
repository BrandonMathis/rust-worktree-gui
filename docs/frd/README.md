# Worktree Browser — what the app does

One short page per area. Each page says what that part of the app is for, how it behaves at the level a user would describe it, what has to be checked by hand, and what is deliberately left out.

- [Project bookmarks](FRD-01-projects.md)
- [Worktree discovery and creation](FRD-02-worktrees.md)
- [Embedded terminal and tmux sessions](FRD-03-terminal-sessions.md)
- [Alacritty and tmux configuration](FRD-04-terminal-preferences.md)
- [Row menu actions and rename](FRD-05-actions-and-rename.md)
- [Pull request badges](FRD-06-pull-requests.md)
- [Look, layout and sidebar](FRD-07-interface.md)
- [Platform, safety and performance](FRD-08-constraints.md)
- [Settings and theme](FRD-09-settings.md)
- [Managed worktrees](FRD-10-managed-worktrees.md) (Claude, Codex and Pi agents)

## Where the detail lives

- **Tests are the detailed spec.** Edge cases, limits, timings and failure handling are pinned by tests named as behavior sentences, such as `unavailable_worktrees_never_start_a_terminal`. List them with `cargo test --locked -- --list`.
- **Module doc comments** (`//!`) say how each part works and why.
- **Rules the app must never break** (what it may read, change or destroy) are in [AGENTS.md](../../AGENTS.md) under "Rules", and only there.
- **Why a change was made** is in its pull request.

## Editing these pages

These pages used to be tables with a numbered row, test names and a status for every requirement. Nearly every pull request edited them, and two branches that each added "the next row" conflicted. So:

- Write at feature level. Add or change a bullet when a feature, workflow or safety rule changes, not for an edge case, a timing, a flag or visual polish.
- One bullet per line, under the heading it belongs to. Add a new bullet where it fits, not at the end of the page.
- No requirement IDs, numbering, priorities, status, test names, counts or quoted requests. Refer to a behavior by describing it or linking its page.
- Anything a unit test can't observe (rendering, macOS integration) goes under the page's **Manual checks**, as the steps to perform.
