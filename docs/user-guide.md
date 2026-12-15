# Talaria user guide

Press **Alt+Space** to open Talaria. Type part of an app, file, or folder name.
Use `a"` for apps, `f"` for files, and `d"` for folders. Press **Enter** to open
the selected result or **Esc** to hide the launcher.

| Key | Action |
| --- | --- |
| Ctrl+N | Launch a new instance of the selected app |
| Ctrl+K | Show actions for the selected result |
| Ctrl+C | Copy the selected path or value |
| Ctrl+I | Paste the selected file or folder into the previous app |
| Ctrl+F | Reveal the selection in the file manager |
| Ctrl+, | Open Settings |
| Ctrl+Shift+; | Reload config and sources |

Type an arithmetic expression such as `sqrt(16)` to use the calculator.
Press **Enter** to copy the answer. Type `:speed` to run the speed test from
the launcher.

## Notes

Type `:note` and press **Enter**. Click a note tab to open it. The editor wraps
long lines and scrolls as you write. Notes autosave as you edit and when you
leave the pad or hide the launcher.

| Key | Action |
| --- | --- |
| Ctrl+T | Create a note |
| Ctrl+1 through Ctrl+5 | Open the note at that position |
| Ctrl+Delete | Ask to delete the open note |
| Enter / Esc at the delete prompt | Confirm / cancel deletion |
| Enter in the editor | Insert a new line |
| Arrow keys, Home, End, Page Up, Page Down | Move the caret |
| Shift+movement key | Extend the selection |
| Ctrl+A / Ctrl+C / Ctrl+X / Ctrl+V | Select all / copy / cut / paste |
| Esc | Return to search |

You can click to place the caret or drag to select text. Use `:note <text>` to
create a note with that text. At the limit, Talaria adds it to the open note
or the first note if the pad was closed.

## Power commands

Type a command and press **Enter**.

| Command | Action |
| --- | --- |
| `:lock` | Lock the session immediately |
| `:sleep` | Put the computer to sleep |
| `:hibernate` | Hibernate the computer |
| `:signout` | Sign out of the session |
| `:restart` | Restart the computer |
| `:shutdown` | Shut down the computer |

All commands except `:lock` ask for confirmation. Press **Enter** or **Y** to
confirm. Press **Esc** or **N** to cancel.

## Settings

The launcher can start at login. On Windows it hides when another app takes
the foreground. Open Settings to manage shortcuts, appearance, and sources. The launcher uses a compact search window.

See the [data directory](../README.md#data) and the
[user sources guide](user-sources.md).
