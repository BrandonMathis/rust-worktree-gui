# Settings and theme

**Goal:** the user can recolor the app and see the result before committing to it.

## Opening Settings

- A gear button in the sidebar's bottom-left corner opens Settings. With the sidebar hidden, it is reachable from the sidebar's hover preview.
- Settings fills the window: pages on the left (Theme is the first), the selected page on the right, **Cancel** and **Save & Confirm** at the bottom.
- While Settings is open it replaces the workspace, so the terminal can't receive its keystrokes.
- **Cancel**, Escape or a second click on the gear closes Settings and discards unsaved edits.

## Theme

- The Theme page lists the eleven Dracula palette colors, each with a color chip and a hex field. Clicking one moves the color wheel to it.
- Dragging on the wheel sets hue and saturation, and a slider sets brightness. Only the selected color changes.
- Hex fields accept `#RRGGBB` or `#RGB` and apply as soon as the code is valid.
- A **Preset** dropdown replaces every color with a built-in palette (Dracula, Alucard and the Dracula Pro variants). It shows **Custom** once any color differs.
- Every edit previews live across the whole app.

## Saving

- **Save & Confirm** writes the palette to `theme.json` in the app's Application Support folder and applies it. It loads at launch.
- A missing file, or a color missing from it, means Dracula. An unreadable file shows a notice and uses Dracula.
- If saving fails, the error is shown and Settings stays open with the edits intact.

## Limits

- The theme covers the app's own chrome only. The embedded terminal keeps the user's Alacritty colors, and the Alacritty config is never written.

## Manual checks

- The gear is visible bottom left with the sidebar shown, and in the hover preview when hidden. With Settings open it stays in place, and a second click closes Settings.
- Check the Settings layout at the default and minimum window sizes, and that Escape closes it.
- Switch presets: the terminal's colors don't change.
