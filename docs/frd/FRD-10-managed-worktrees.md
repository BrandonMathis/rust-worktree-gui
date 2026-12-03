# Managed worktrees

**Goal:** a worktree can be handed to a coding agent. Instead of a terminal, its pane is a small agent harness: pick Claude, Codex or Pi, a model and a thinking level, and prompt it.

## Choosing managed or terminal

- **New Worktree** has an **Open with** choice: **Terminal** (the default) or **Managed Agent**. A managed worktree opens the agent pane and never starts a terminal.
- A worktree's **⋮** menu switches it between managed agent and terminal. Switching stops neither the tmux session nor the agent's conversation.
- Which worktrees are managed is saved with the project's bookmark.
- A managed worktree whose folder is missing is unavailable and starts no agent.

## Starting a conversation

- A new managed worktree shows a prompt form in the center of the pane: the three harnesses, the models that harness offers the signed-in user, the thinking levels that model accepts, a multi-line prompt field and **Send**.
- Return sends; Shift+Return starts a new line.
- Once a conversation has started, its harness, model and thinking level are fixed and shown in the header.

## The agent SDKs

- Harnesses are driven through their official SDKs, hosted by a Node.js sidecar (`agent-bridge/`). Nothing is scraped from a terminal.
- The SDKs are installed only when the user clicks **Install Agent SDKs**, from the lockfile built into the app, without running install scripts.
- A missing or too-old Node.js, or a failed install, is explained in the pane with **Try Again**. No prompt can be sent before the install.

## Conversation

- The transcript shows the user's prompts, the agent's replies as Markdown, and one collapsed row per thinking block and tool call.
- A tool row is a one-line description of the activity (such as `Read src/main.rs`) with a running, done or failed mark. Clicking a row expands it to the detail.
- Follow-up prompts are always allowed. One sent while the agent works is queued, shown above the prompt field, and can be removed. Queued prompts go in one per turn.
- **Stop** interrupts the running turn.
- A link in a reply opens only if it is a plain `https://` URL.
- If the sidecar stops, the turn ends with the reason, queued follow-ups return to the prompt field, and the next prompt starts the agent again.

## Working in the background

- An agent keeps working while another worktree or project is selected. Its row's badge shows idle, working, or a turn that finished out of view.
- Quitting, or removing the project, stops its agents. The confirmation says so when one is working.

## Earlier chats

- **New Chat** stops the current conversation's agent, sets the conversation aside under **Earlier chats**, and returns to the prompt form.
- Clicking an earlier chat brings back its transcript and settings, and the next prompt resumes it, so the agent remembers what was said.
- Conversations survive a restart: the worktree opens on its last conversation. The app saves only pointers to them (`conversations.json`); the messages stay in the harness's own session files and are read back from it.
- Codex can't read a thread's messages back, so its transcript says so, but the agent still remembers them.

## Permissions

- The pane has no permission prompt, so each harness runs unattended within its own guard rails.
- Claude uses the permission mode from the user's Claude settings. A tool call that would ask for permission is declined, and the transcript says which tool.
- Codex runs in its `workspace-write` sandbox and never asks. It may write to the worktree and to the repository's Git directory, so it can commit from a linked worktree.
- Pi has no permission system.

## Manual checks

- The prompt form is centered and usable at the default and minimum window sizes.
- Send one prompt with each harness and watch it read, edit and run a command. Markdown lists, code and bold render in the palette's colors.
- With Claude's default permission mode, ask for a command that needs approval and read the notice. Ask Codex to commit in a linked worktree.
- Quit while an agent works and read the confirmation.
- With each harness, send a prompt, click **New Chat**, resume the chat and ask what was said before.
- With each harness, send a prompt, quit, relaunch, open the worktree, read the transcript and ask what was said before.

## Out of scope

- **Conversations started outside the app.** Only conversations the app started are listed, not sessions the harness CLIs saved for the same folder.
- **Approving tool calls in the app.** Until there is an approval prompt, choose a Claude permission mode that doesn't need one.
- **Changing the harness, model or thinking level mid-conversation.** Start a **New Chat** instead.
- **Attachments.** Prompts are text; dropped files aren't pasted into the prompt field.
