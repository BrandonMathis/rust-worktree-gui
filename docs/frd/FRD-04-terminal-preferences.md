# Alacritty and tmux configuration

**Goal:** the embedded terminal looks and behaves like the user's own Alacritty and tmux setup, without modifying either config.

## Alacritty

- The Alacritty config is found in Alacritty's own search order, and its imports are followed. An import cycle is an error.
- The app takes the font family, size and offset, the colors, and key bindings that send literal characters. Anything else is ignored, entry by entry.
- Without a config, the terminal uses the Dracula palette.
- Text is the same size as in standalone Alacritty, not zoomed.
- The sidebar and headers use the terminal's font family at their own sizes.
- A config that fails to parse shows a notice, and the app starts with default preferences.

## tmux

- tmux reads the user's normal config, such as `~/.tmux.conf`. The app passes no config file and no option overrides.

## Never written

- The app never writes to the user's Alacritty or tmux configuration.

## Manual checks

- Compare the terminal's cell size with standalone Alacritty using the same config.
- Check the sidebar and header use the terminal's font.
- Break the Alacritty config: a notice appears and the app still starts.

## Known differences from standalone Alacritty

- Glyphs are painted by iced, so antialiasing can differ slightly.
- `window.padding`, `dynamic_padding`, decorations, cursor and selection styling, Option-as-Alt and Alacritty-specific binding actions aren't imported.
