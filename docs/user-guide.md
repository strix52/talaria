# Talaria user guide

Press **Alt+Space** to open Talaria. Type part of an app, file, or folder name.
Use `a"` for apps, `f"` for files, and `d"` for folders. Press **Enter** to open
the selected result or **Esc** to hide the launcher.

Regular search puts apps and commands first and shows up to three matching
files from Desktop and Downloads. Use `:files <name>` to search every indexed file.

| Key | Action |
| --- | --- |
| Ctrl+N | Launch a new instance of the selected app |
| Ctrl+K | Show actions for the selected result |
| Ctrl+C | Copy the selected path or value |
| Ctrl+I | Paste the selected file or folder into the previous app |
| Ctrl+F | Reveal the selection in the file manager |
| Ctrl+, | Open Settings |
| Ctrl+Shift+; | Reload config and sources |

Type an arithmetic expression such as `sqrt(16)` or a unit conversion such as
`72 F to C` or `5 km in miles` to use the calculator (volume uses US gallons).
Press **Enter** to copy the answer. Type `speed` or `:speed` and press **Enter** to run the speed test.
The dashboard shows live download, upload, ping and jitter. Use <kbd>Ctrl</kbd>+<kbd>C</kbd> to copy a finished result.

## Clipboard history

Clipboard history is off until you turn it on. Type `:clip`, press **Enter** to
open it, then press **Enter** again to turn it on. You can also use
**Settings > Advanced > Clipboard history**.

To paste several screenshots into a chat:

1. Take the screenshots.
2. Click the text box, open Talaria and press Ctrl+Shift+V.
3. Press Ctrl+3 to mark the newest three images.
4. Press **Enter**. Talaria closes and pastes them, oldest first.

| Key | Action |
| --- | --- |
| Enter | Paste the selected clip, or all marked clips. Images go as files |
| Ctrl+Shift+I | Paste images as pictures, one after another, for apps such as Word or Paint |
| Ctrl+P | Mark or unmark the selected clip |
| Shift+Up or Shift+Down | Mark a run of clips |
| Ctrl+1 through Ctrl+9 | Mark that many of the newest images |
| Ctrl+C | Copy without pasting |
| Ctrl+Delete | Delete the selected or marked clips |
| Ctrl+Shift+Delete | Delete the whole history, after you confirm |
| Ctrl+S | Pause or resume keeping new copies |
| Esc | Clear the marks, then go back to search |

You can also Ctrl-click or Shift-click to mark, and double-click to paste.

Clips stay on your PC, in the `clipboard/` folder and the database in the data
directory. They are **not encrypted**. Talaria deletes them after 30 days and
keeps at most 200 images or 200 MB of images. It skips very large copies and
copies that an app marks as private, as most password managers do. Copies from
an app that does not mark them are kept, so pause the history first if you copy
a secret from one. Turning the history off stops new clips and does not delete
the old ones.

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

Type `settings` and press **Enter**, or press **Ctrl+,**. Settings manages
shortcuts, appearance, sources and startup. The launcher hides when another app takes the foreground.

In **Appearance**, select **System** to follow Windows light and dark mode.
To add a background image, open **Advanced** and select **Choose Background Image**.
The image tint controls appear in **Appearance** after you choose an image.

See the [data directory](../README.md#data) and the
[user sources guide](user-sources.md).
