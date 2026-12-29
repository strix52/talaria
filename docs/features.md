# Talaria features

## Search and launch

- Search apps and commands first, with up to three matching files from Desktop and Downloads.
  Use `:files <name>` to search every indexed file.
- Use `a"`, `f"`, or `d"` to scope the query, `r"` for regex, and `rc"` for recent files and folders.
- Ranking uses text matches, recency, and the results you choose for each
  query.
- App and command search accepts one typo, so `notepda` finds Notepad.
- Run `talaria --explain "<query>"` in a terminal to see how the first 10
  indexed results of a plain search were scored.
- Open a result, copy its path, paste it into the previous app, reveal it in
  a file manager, or move it to the Trash.
- Launch a new instance of an app with **Ctrl+N**. Use **Ctrl+K** to see
  actions for the current selection.
- Evaluate arithmetic and unit conversions (length, mass, temperature, US
  volume, area, speed, time, and data size) in search or the calculator panel.
  Type `speed` to open the live speed test dashboard.

## Clipboard history

- Off by default. Turn it on in **Settings > Advanced**, or type `:clip` and
  press Enter twice.
- Keeps copied text and images for 30 days. Mark several and paste them in one
  step, in the order you copied them. See the
  [clipboard history keys](user-guide.md#clipboard-history).

## Notes

- Type `:note` and press Enter to open the notes pad. Type `:note <text>` to
  create a note with that text. At the five-note limit, the command adds the
  text to the open note, or the first note if the pad was closed.
- Talaria uses the first line as the note title. An empty first line shows
  **Untitled**. Notes autosave as plain `.txt` files under `notes/` in the data
  directory. See the [notes keys](user-guide.md#notes).

## Power commands

- Type `:lock` and press **Enter** to lock the session immediately.
- `:sleep`, `:hibernate`, `:signout`, `:restart`, and `:shutdown` ask for confirmation.
  Press **Enter** or **Y** to confirm. Press **Esc** or **N** to cancel.

## Sources

- Use TOML files in `sources/` to add rows and actions. Applications can
  install namespaced manifests in `connectors/`. See
  [user sources](user-sources.md) and [connector integration](integrating.md).
- Choose a terminal, editor, and file manager in the config. Source
  declarations can override those tools for their rows.

## Settings

- **Alt+Space** toggles the launcher. Type `settings` or press **Ctrl+,** to
  manage shortcuts, startup, themes and the optional background image.
- On Windows, the launcher hides when another app takes the foreground.
- For the config, SQLite index, and import behavior, see the
  [data directory](../README.md#data).
