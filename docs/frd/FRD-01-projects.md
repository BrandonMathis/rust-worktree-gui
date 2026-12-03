# Project bookmarks

**Goal:** the user chooses which repositories appear in the app. Nothing is scanned automatically.

## Adding a project

- **Add Project** opens a native macOS folder picker.
- The chosen folder may be a repository root, a subdirectory or a linked worktree. All of them resolve to the same project.
- A repository is bookmarked at most once. Adding another checkout of it selects the existing project and explains **Replace Anchor**.
- A folder that isn't inside a Git checkout shows a readable error and adds nothing.
- A project is labeled with its repository's name, not the name of the checkout it was added from.

## Saved bookmarks

- Bookmarks are saved in `~/Library/Application Support/Worktree Browser/projects.json` and restored at launch, when every project is refreshed.
- Only user choices are saved: the anchor checkout, display names, the project order and which worktrees are managed. The list of worktrees is never saved.
- A bookmarks file that can't be read or is invalid is reported, never treated as empty or overwritten. Adding projects is disabled until it is fixed.
- Saving is atomic, so a failed save never loses existing bookmarks.

## Changing a project

- If the anchor checkout disappears, the project shows as unavailable. **Replace Anchor** accepts only another live checkout of the same repository.
- **Remove Project** asks for confirmation and names the project. Confirming removes only the bookmark: Git data, files and running tmux sessions are untouched.
- Projects can be dragged by their grips to reorder the sidebar. Dragging changes nothing else, and a failed save keeps the old order and reports the error.

## Manual checks

- Choose **Remove Project** in a project's menu, check the sheet names the project, and press Escape to cancel.
- Drag a project past an expanded one at the default and minimum window sizes and check the insertion line.

## Out of scope

- Automatic repository discovery or scanning.
