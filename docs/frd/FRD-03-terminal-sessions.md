# Embedded terminal and tmux sessions

**Goal:** clicking a worktree drops the user into a persistent shell for that worktree, inside the app window.

## Terminal

- The terminal is embedded in the main window, using Alacritty's terminal engine. It doesn't need the Alacritty app and opens no other window.
- Selecting an available worktree connects its terminal at once. Unavailable worktrees never start one.
- The header shows the connection state (**Connecting…**, **Attached**, **Detached**, **Could not connect**) with the matching action.
- If the terminal's tmux client fails, the notice bar says how. A shell that simply exits shows no error.
- Heavy output never freezes the app, including during a window resize, zoom or scroll.

## tmux sessions

- Each worktree has one tmux session, created or resumed when its terminal connects.
- The session belongs to the repository and worktree path, not the branch, so renaming a branch keeps the session.
- Session names are short and stable. A change to how they are derived migrates running sessions in place, never kills them.
- All sessions live on the app's own tmux server (`tmux -L worktree-browser`), apart from the user's default one.
- New panes default to `zsh`, unless the user's tmux config chooses another shell. The first pane starts in the worktree folder.
- Switching worktrees, cancelling a connection, hiding the sidebar or quitting never stops the shell. Reconnecting resumes it unless the user closed the session or idle cleanup closed it.
- While a terminal is attached, **Close** asks for confirmation that names the worktree, then ends that worktree's tmux session and everything running in it. Cancelling leaves it alone, and a failure appears in the notice bar.
- tmux is found on `PATH` or in the usual Homebrew and MacPorts folders. A missing tmux shows install guidance.

## Warm terminals

- Leaving a worktree keeps its terminal hidden and attached, so coming back shows it at once with no reconnect or redraw.
- Up to 6 are kept besides the one on screen. Past that, the least recently viewed one is closed; its session keeps running.
- At launch, the app warms the worktrees whose sessions were attached most recently. It never creates a session to do so.
- Closing a session closes only the terminal on screen and that worktree's session. Other worktrees' sessions and warm terminals stay running.

## Session badges

- Each worktree row shows whether its session is running, has new output since the user last looked, or rang the bell (for example, an agent finished or needs input).
- Selecting the worktree clears its badge, and the session on screen never shows as unseen.
- Closing a session clears its badge immediately.
- Badges come from a read-only tmux query every few seconds. A missing tmux or a stopped server shows no badges and no error.

## Idle session cleanup

- At launch and then hourly, the app closes tmux sessions nobody has typed in or attached to: after **1 day** if no bookmarked project lists the worktree, otherwise after **7 days**.
- Program output doesn't count as use, and a session with a program running closes like an idle shell.
- A session with a client attached is never closed, nor is one the app didn't create.
- Cleanup fails safe: if a project can't be read from Git, every session gets the longer limit; if the bookmarks or the cleanup log can't be read, nothing is closed.
- Each closed session is logged in `closed-sessions.json`. Reopening that worktree says once, in the notice bar, when and why its previous session was closed.

## Keyboard, mouse and paste

- `⌘C` and `⌘V` copy and paste, and `Ctrl+C` interrupts.
- `⌘V` arrives as one paste, not typed keys, so a program that supports bracketed paste takes it in one piece. Pasted text can't end the paste early.
- Mouse wheels and trackpads scroll the same way. When tmux has the mouse, the wheel goes to the pane under the pointer; Shift-scroll uses the terminal's own history.
- When tmux has the mouse, a drag reaches it whole, so pane borders resize and text selects in tmux. Shift-drag selects locally for `⌘C`.
- ⌘-clicking a URL opens it without the punctuation around it, as Alacritty does.
- Dropping files or folders on the window pastes their shell-quoted paths into the attached terminal. It sends no Return and leaves the clipboard alone.

## Manual checks

- Select a worktree: no new window appears, and `echo $0` in a new pane shows zsh.
- Export a variable, switch away and back, restart the app, and check it is still set.
- Resize the window and split tmux panes: the terminal redraws correctly.
- Open two worktrees and switch between them quickly: the terminal swaps with no "Opening tmux" pane or tmux redraw.
- Open three worktrees, quit and relaunch, open one, wait a few seconds, then switch to the others: they show at once.
- Run `sleep 3; printf '\a'` in one worktree and switch to another: the bell appears on the first row within a few seconds.
- With `set -g mouse on`, print several pages of lines and scroll over both sides of a split. Drag the border between panes, then drag over text. Release one drag over the sidebar and check tmux isn't left mid-drag.
- Hold ⌘ over a link in parentheses: the underline stops before the `)`.
- Type `ls -- ` and drop two Finder items, one with a space in its name: the paths appear and nothing runs until Return. Repeat while detached: nothing is pasted on reconnect.
- Start Pi (or `zsh`) and `⌘V` a few hundred lines: it appears at once as one paste and nothing runs until Return.
- Run three busy agents in tmux splits, then drag-resize the window, double-click the title bar and scroll: the app stays responsive.
- After a sweep closes a session (or with a hand-written log entry), open that worktree and read the notice.

## Out of scope

- Sessions surviving a reboot (tmux servers don't).
- Several terminals or tabs per worktree (use tmux windows and panes).
- Automatically launching a coding agent. The user starts it in the shell.
