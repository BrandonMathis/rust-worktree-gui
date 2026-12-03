# Platform, safety and performance

**Goal:** a small standalone Rust app that is safe to point at real repositories and feels as immediate as a native terminal.

## Platform

- A standalone Rust application built with iced. It isn't a plugin to Pi or Alacritty.
- Targets macOS. It needs Git and tmux (versions in the [README](../../README.md)). `gh` (PR badges), VS Code (**Open in VS Code**) and Node.js (managed worktrees) are optional.

## Safety

- The app must be safe to point at real repositories: it never destroys the user's worktrees, files or configuration, and closes tmux sessions only under the explicit policies in `AGENTS.md`.
- The exact rules (what the app may read, change or close, and how it runs external tools) are in [AGENTS.md](../../AGENTS.md) under "Rules". They are kept only there, so edit that list, not this page.

## Performance

- Typing and scrolling in the embedded terminal feel as immediate as standalone Alacritty.
- Every pull request that changes the app has its keystroke latency measured against its base, and the check fails when typing gets significantly slower (`scripts/latency.rb`).

## Supply chain

- Dependency updates, pinning and audits follow [SECURITY.md](../../SECURITY.md).

## Manual checks

- Hold a key and trackpad-scroll a long `git log` in `cargo run --locked`: no visible lag compared with Alacritty.
- From a shell with `GIT_DIR=/tmp/elsewhere` exported, run `cargo run --locked` while no `worktree-browser` tmux server is running. Open a worktree: `echo $GIT_DIR` prints nothing and `git status` shows that worktree.
- `ruby scripts/latency.rb` passes when base and head are the same commit, and fails after drawing every terminal glyph twice in `vendor/iced_term/src/view.rs`.
- Confirm Dependabot alerts and security updates are on in the repository settings.

## Out of scope

- Launching agents automatically (presets).
