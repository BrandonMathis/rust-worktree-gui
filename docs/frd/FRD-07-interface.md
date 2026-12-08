# Look, layout and sidebar

**Goal:** a compact, dark, native-feeling window that gives the terminal as much room as possible.

## Look

- Dark Dracula theme by default; the palette is user-editable (see [Settings and theme](FRD-09-settings.md)).
- The window is translucent, with native macOS blur behind glass-style panels with slightly rounded corners.
- Panels in the window's bottom corners follow the window's own corner curve, and so does the terminal's bottom row.
- The terminal fills its pane. Margins and gutters are minimal.
- The window title names the version. A build that isn't a tagged release also names its branch and commit.

## Sidebar

- Projects are expandable rows with a bold name. An expanded project lists its worktrees indented beneath it.
- Worktree names never wrap. Hovering a row, or the header title, shows the full name, branch and path.
- Each worktree has one icon on its left: main checkout, linked worktree, its PR state, or a warning when unavailable. The session or agent badge sits on the right.
- Expanding or collapsing a project only shows or hides its worktrees. It never changes the selection, the terminal or the PR badge.
- An expanded project lists at most 10 worktrees, then **Show N more**. The selected worktree is always listed.
- A project's main checkout is always its first worktree. It can't be dragged, and nothing can be placed above it.
- The other worktrees default to newest first. Dragging one within its project saves a custom order; newly discovered worktrees stay above that saved order.
- The project list scrolls without drawing a scrollbar, so nothing overlaps the row menus and badges.
- Toolbar buttons are icons with tooltips, and are disabled when their action isn't available.

## Hiding and resizing the sidebar

- The sidebar can be hidden to give the terminal the full width, and restored from the header. Toggling never detaches the terminal or changes the selection.
- With the sidebar hidden, hovering its toggle shows it as an overlay that can be used normally. It goes away shortly after the pointer leaves.
- Dragging the gutter between the sidebar and the workspace resizes the sidebar within limits. Double-clicking the gutter restores the default width.

## Header and notices

- The worktree header is one compact row: sidebar toggle (when hidden), title, terminal status and action, PR badge.
- Errors appear in a dismissible notice bar and never crash the app.

## Manual checks

Check these at the default and minimum window sizes (`src/main.rs`).

- Blur is visible behind the panels, and a screenshot of each bottom window corner shows nothing outside the curve. Repeat with the sidebar shown, hidden and previewed, in Settings, with a notice, and with a tmux status line filling the terminal's bottom row.
- Projects and worktrees are told apart at a glance, and long names truncate instead of wrapping.
- Each kind of worktree shows the right icon shape and color.
- Bookmark enough projects to overflow the sidebar, scroll it, and hover a worktree row: its **⋮** button is fully visible with no scrollbar beside it.
- In a project with more than 10 worktrees, check the **Show N more** count, then expand and collapse it.
- Drag a worktree to the top and bottom, check the insertion line, then relaunch and confirm the order remains. The main checkout stays first and doesn't drag. A click still selects the row, also after scrolling the sidebar, and its **⋮** menu still opens.
- Drag the sidebar gutter and check the resize cursor and that labels truncate.
- Read the title bar of `cargo run` on a branch, and of the installed release.
