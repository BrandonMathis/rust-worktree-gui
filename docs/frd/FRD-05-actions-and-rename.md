# Row menu actions and rename

**Goal:** from the sidebar, the user can open a worktree's folder elsewhere and give the worktree a name of their own.

## Row menu

- Hovering a sidebar row shows a **⋮** button. It is the only place a worktree's actions are offered; the header has no actions menu.
- The menu offers **Open in Finder**, **Open in VS Code** and **Copy Directory Path**. A worktree also gets **Rename Worktree** and the switch between terminal and managed agent (see [Managed worktrees](FRD-10-managed-worktrees.md)).
- An action applies to the row it was opened on, without changing the selection or the attached terminal.
- For a worktree with a live tmux session, actions use the active pane's current folder. Otherwise they use the worktree root, or the anchor checkout for a project.
- A missing folder shows an error instead of launching Finder or VS Code.

## Rename

- **Rename Worktree** sets a display name in the app only. It never changes the Git branch, the folder or the tmux session.
- The name survives restarts and **Replace Anchor**. Clearing it shows the branch again.
- Names are a single trimmed line of at most 80 characters.
- A project has no rename action.

## Manual checks

- `cd` into a subfolder in tmux, then choose **Open in Finder**: Finder opens that subfolder.
- Check the worktree header shows no actions menu.
