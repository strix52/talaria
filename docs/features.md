# Talaria features

## Search and launch

- Search apps, files, and folders together. Use `a"`, `f"`, or `d"` to scope
  the query, `r"` for regex, and `rc"` for recent files and folders.
- Ranking uses text matches, recency, and the results you choose for each
  query.
- Open a result, copy its path, paste it into the previous app, reveal it in
  a file manager, or move it to the Trash.
- Launch a new instance of an app with **Ctrl+N**. Use **Ctrl+K** to see
  actions for the current selection.
- Evaluate arithmetic in search or open the calculator panel. Run the
  network speed test from command mode.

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

- **Alt+Space** toggles the launcher. Configure shortcuts, start at login,
  and themes in Settings.
- On Windows, the launcher hides when another app takes the foreground.
- For the config, SQLite index, and import behavior, see the
  [data directory](../README.md#data).
