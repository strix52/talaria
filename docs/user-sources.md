# Your Own Sources

Talaria indexes apps, files, and System Settings out of the box. **Sources** are how you add your own rows: your git repos, your SSH hosts, your morning routine, your deploy script. You declare them in a small TOML file, they show up in the same list as everything else, and they rank by how often you use them.

No plugin to install, no API to learn. One directory, one file format, four keys to remember.

**In a hurry?** [lookbook](https://github.com/kunkka19xx/lookbook) is a collection of ready-made sources: git branches, SSH hosts, docker containers, project folders. Browse it from `Settings > Extend` (**Browse lookbook**, under what you already have), or copy one in by hand and reload. Come back here when you want to change it.

In the browser, each card says whether the entry works on this platform and which programs it needs that you do not have, and its name links to the entry's README. `Install` opens the declaration before anything is written: the commands it will run, what will need changing on this machine, and any values the author asked you to fill in (see [Values to fill in when installing](#values-to-fill-in-when-installing-setup)). Declarations land in `~/AppData/Local/Talaria/sources/`, helper scripts in `~/AppData/Local/Talaria/bin/`, and Talaria reloads. An entry you already have reads `Reconfigure`, and the sheet names the files it would replace. The catalog is fetched only when that tab is open, never on launch.

A copied example usually needs one or two lines changed to match your machine, and Talaria says which. Settings -> Extend lists every declaration it loaded, and under each block the values that cannot work here: a folder that is not there, a command that is not installed, a path left pointing at the author's home directory. Nothing is run to find that out, so a `do` block is read rather than performed.

That screen is also where a declaration goes off or away: `Turn off` writes `enabled = false` into every block in the file, and `Remove` moves the file to the Trash. Removing is offered for the files you wrote, not for the manifests an app installed, since that app would write its own back on its next launch; turn those off instead.

> Talaria runs commands with Windows Command Prompt. Use the [Talaria data directory](../README.md#data) and leave placeholders unquoted unless the examples call for a URL.

**Writing one**

- [Start here](#start-here)
- [How a file is organised](#how-a-file-is-organised)
- [The four kinds of block](#the-four-kinds-of-block)
- [Key reference](#key-reference)

**Making it do more**

- [Placeholders](#placeholders)
- [Typing into a block (`{arg}`)](#typing-into-a-block-arg)
- [What Enter does](#what-enter-does-verbs)
- [Chaining blocks with `then`](#chaining-blocks-with-then)
- [Actions on any row (`applies`)](#actions-on-any-row-applies)
- [Searching inside one block](#searching-inside-one-block)
- [Asking before acting](#asking-before-acting-confirm)
- [Row formats](#row-formats-lines-and-json)

**Commands, and the shell that runs them**

- [A script with no TOML at all](#a-script-with-no-toml-at-all)
- [Your shell, and your shell config](#your-shell-and-your-shell-config)

**Reference**

- [Ranking and appearance](#ranking-and-appearance)
- [When things refresh](#when-things-refresh)
- [Limits](#limits)
- [Troubleshooting](#troubleshooting)
- [Values to fill in when installing](#values-to-fill-in-when-installing-setup)
- [Recipes](#recipes)
- [The whole format in one file](#the-whole-format-in-one-file)

## Start here

1. Make the directory:

   ```powershell
   New-Item -ItemType Directory -Force "$env:LOCALAPPDATA/Talaria/sources"
   ```

2. Put a file in it. Any name you like, as long as it ends in `.toml`, and as many files as you like:

   ```powershell
   notepad "$env:LOCALAPPDATA/Talaria/sources/mine.toml"
   ```

   ```toml
   [projects]
   name = "Projects"
   dir  = "~/dev"
   only = "dirs"

   [work]
   name = "Work setup"
   do = [
     "slack",
     "start \"\" https://github.com",
   ]
   ```

3. Reload Talaria: `Ctrl+Shift+;`.

Type `projects` and your repos are there. Type `work setup` and one Enter opens both apps.

That's the whole loop: edit the file, press reload, type. Nothing else to restart.

> **Where the files live.** `~/AppData/Local/Talaria/sources/` by default. Set `TALARIA_SOURCES_DIR` to point somewhere else, which is what you want if your dotfiles live in a repo you symlink from.

## How a file is organised

A file is a list of **blocks**. Every `[header]` in the file is one block:

```toml
[projects]     # <- a block, id "projects"
dir = "~/dev"

[hosts]        # <- another block, id "hosts"
file = "~/AppData/Local/Talaria/hosts.txt"
```

Each block needs exactly **one producer key**, which says what kind of block it
is. That is the only real decision you have to make.

Four things to know:

- **Keep it short and stable.** It namespaces the block's rows, its usage
  history, and its cache, so renaming it loses that block's ranking. It cannot
  contain `:`.
- **It must be unique across the whole directory**, not just per file. Talaria
  reads **every** `.toml` in `~/AppData/Local/Talaria/sources/` and merges them, so two
  `[projects]` blocks in two files are a collision: the alphabetically-first
  file wins and the other is reported.
- **Nothing is file-wide.** No settings at the top of a file, so moving a block
  between files never changes what it does. Split them by topic or by machine
  however you like, and turn one off with `enabled = false`, from
  `Settings > Extend` (`Turn off`, which writes that key into every block in
  the file), or by moving its file out of the directory.
- **`then` reaches across files.** Targets resolve after every file is loaded,
  so `[projects]` in `git.toml` may name `[deploy]` in `work.toml`.

Keeping your sources in a dotfiles repo works the way you would expect: point
`TALARIA_SOURCES_DIR` at the directory in the repo, or symlink `~/AppData/Local/Talaria/sources` to
it. Talaria reads through symlinks.

> **An app may have installed some too.** `~/AppData/Local/Talaria/connectors/` holds manifests
> apps write, in this same format. Every key in this guide means the same thing
> there, with two differences, both because a manifest's blocks are namespaced
> by its file name: `[notes]` in `myapp.toml` is the block `myapp.notes`, so it
> cannot collide with your own `[notes]`.
>
> - **Its `then` may only name its own blocks.** A target the manifest does not
>   declare is dropped and reported, rather than resolving against whatever you
>   happen to call that: otherwise an app could run a block of yours by guessing
>   its id. Inside the manifest it still writes the plain name.
> - **Moving a block to another manifest renames it**, since the id follows the
>   file. That is what makes uninstalling an app one file.

## The four kinds of block

| Producer | What it makes                         | Use it for                                             |
| -------- | ------------------------------------- | ------------------------------------------------------ |
| `do`     | one row, and Enter performs its steps | routines, bundles, a single command you run often      |
| `dir`    | one row per child of a directory      | projects, notes, screenshots, anything already on disk |
| `file`   | one row per line of a text file       | a list you maintain by hand: SSH hosts, bookmarks      |
| `run`    | one row per line a command prints     | anything that changes: branches, containers, tickets   |

Declaring two of them in one block is an error. Pick one and the block is unambiguous.

> Two more exist for apps shipping their own rows, `connect` and `ask`, and you
> are unlikely to write either by hand. They are in
> [Integrating your app](integrating.md).

### `do` - one row that does things

```toml
[work]
name = "Work setup"
icon = "🚀"
do = [
  "slack",
  "ghostty",
  "start \"\" https://github.com",
]
```

One row, called "Work setup". Enter runs every step in order. A step that fails does not stop the rest, so a bundle that opens four apps still opens the three you have installed.

### `dir` - rows from a directory

```toml
[projects]
name  = "Projects"
dir   = "~/dev"                 # or: dirs = ["~/dev", "~/work"]
depth = 1                       # 1 = immediate children only
only  = "dirs"                  # dirs | files | all
```

The rows are **real files and folders**, so everything Talaria already does to a file keeps working on them: preview, reveal, copy path, open with your editor.

- `depth = 1` is the immediate children. `depth = 2` also includes their children, and so on.
- Hidden entries (names starting with `.`) are always skipped.
- `match` and `exclude` are globs tested against the **entry name**, not the full path:

  ```toml
  match   = ["*.md"]            # keep only these
  exclude = ["archive*", "tmp"] # drop these
  ```

- Rows are sorted by name, so the list does not reshuffle as the directory changes.
- One unreadable root (an unmounted drive) does not take the other roots down with it.

### `file` - rows from a text file

```toml
[hosts]
name = "SSH hosts"
file = "~/AppData/Local/Talaria/hosts.txt"
open = "ssh {id}"
```

One row per line. See [Row formats](#row-formats-lines-and-json) for what a line may contain. This is the block for a list you maintain by hand and rarely change.

### `run` - rows from a command

```toml
[branches]
name = "Git branches"
run  = "git -C ~/dev/look for-each-ref --format=\"%(refname:short)\" refs/heads"
open = "git -C ~/dev/look checkout {id}"
```

The command runs **on reload, not on every keystroke**, and its rows are cached until the next reload. That is deliberate: search stays instant no matter how slow your command is.

Optional:

```toml
cwd     = "~/dev/look"          # where the command runs
timeout = "5s"                  # give up after this long: s, m, h, d
format  = "json"                # see Row formats
preview = "git -C ~/dev/look log -10 --format='%h %s' {id}"
```

`preview` is not part of the producer: it runs for whichever row you have selected, in that row's own folder, and its output fills the right panel. It always gets 5 seconds, whatever `timeout` says, because you are watching it happen. Any block can declare one, not just `run`.

A `preview` that prints a JSON array of blocks is drawn as a layout rather than as text. Each block has a `type`: `fields` (`rows` of `{label, value}`), `list` (`items` of `{label}`, optionally with `id` and `on`), `text` (`text`), `code` (`text`, optional `language`), or `markdown` (`text`). Anything else, including a command that happens to print its own JSON or a block of an unknown type, is shown as the plain text it always was:

```json
[
  { "type": "fields", "rows": [{ "label": "Branch", "value": "main" }] },
  { "type": "code", "language": "diff", "text": "+ added line" }
]
```

If the command fails, times out, or prints nothing, **the rows it produced last time are kept**. Losing them would also lose the ranking those rows had earned, which is worse than showing something slightly stale.

## Key reference

### Every block can have these

| Key                               | Type              | Default      | What it does                                                                                               |
| --------------------------------- | ----------------- | ------------ | ---------------------------------------------------------------------------------------------------------- |
| `name`                            | string            | the block id | What you type to find the rows, and what the panel shows                                                   |
| `aliases`                         | list of strings   | none         | Extra words that also find this block's rows                                                               |
| `bias`                            | integer           | `0`          | Score offset. Negative sits below apps and files, positive above                                           |
| `icon`                            | string            | none         | Emoji, SF Symbol name, or an image path                                                                    |
| `enabled`                         | bool              | `true`       | `false` keeps the file but stops loading the block. `Settings > Extend` writes it for you (`Turn off`)      |
| `preview`                         | string            | none         | Command run for the selected row, in that row's folder; its output fills the right panel. Fixed 5s timeout |
| `scope`                           | bool              | `false`      | The block's words narrow a search to its own rows: `obsnote inv`. See [Searching inside one block](#searching-inside-one-block) |
| `confirm`                         | string            | none         | Yes/no question asked before the block does anything                                                       |
| `control`                         | table             | none         | A switch or button this block's rows carry, supplied by the declaration. `{ id, kind, title, on, off }`; a connector answers its state and its press. See [Integrating your app](integrating.md#offering-a-control) |
| `then`                            | list of block ids | none         | Other blocks a picked row can reach                                                                        |
| `open` `edit` `terminal` `reveal` | string            | none         | See [What Enter does](#what-enter-does-verbs)                                                              |

### Producer keys

| Key       | Type                       | Belongs to    | Notes                                                                                                             |
| --------- | -------------------------- | ------------- | ----------------------------------------------------------------------------------------------------------------- |
| `do`      | list of strings            | `do`          | The steps, run in order                                                                                           |
| `applies` | word or table              | `do`          | Rows this action joins even though it did not produce them. See [Actions on any row](#actions-on-any-row-applies) |
| `dir`     | string                     | `dir`         | One root                                                                                                          |
| `dirs`    | list of strings            | `dir`         | More roots. `dir` and `dirs` combine                                                                              |
| `depth`   | integer                    | `dir`         | Default `1`, immediate children                                                                                   |
| `only`    | `dirs` \| `files` \| `all` | `dir`         | Default `all`                                                                                                     |
| `match`   | list of globs              | `dir`         | Keep only entry names matching one of these                                                                       |
| `exclude` | list of globs              | `dir`         | Drop entry names matching one of these                                                                            |
| `file`    | string                     | `file`        | Path to the list                                                                                                  |
| `run`     | string                     | `run`         | The command line                                                                                                  |
| `connect` | string                     | `connect`     | A program Talaria keeps running. See [`connect`](#connect---rows-from-a-program-that-stays-running)                  |
| `ask`     | string                     | `ask`         | A verb the connector that owns the selected row is asked to plan and then run. See [Integrating your app](integrating.md#offering-a-verb) |
| `cwd`     | string                     | `run`         | Working directory. Default: [the filesystem root](#where-a-command-runs)                                          |
| `timeout` | duration string            | `run`         | `30s`, `5m`, `1h`, `2d`. Default 5s, capped at 30s                                                                |
| `format`  | `lines` \| `json`          | `file`, `run` | Default `lines`                                                                                                   |

A leading `~` in any path key (`dir`, `dirs`, `file`, `cwd`, `icon`, and a JSON row's `path`) is your home directory: Talaria resolves those itself. A `~` anywhere else in the value is left alone, because it is a legal character in a filename. Inside a **command** it is your shell's job instead, which matters on Windows: see [Point a block at your own script](#point-a-block-at-your-own-script).

Keys Talaria does not recognise are reported and ignored, never fatal: a file written for a newer version still loads on an older one.

### `connect` - rows from a program that stays running

Where `run` asks a command for rows and waits, `connect` starts a program once
and leaves it running, and it sends rows whenever it likes:

```toml
[records]
name    = "Records"
icon    = "🗂️"
connect = "~/.local/bin/myapp-connector"
```

This is the one producer you probably will not write by hand. It exists so an
app can show its own records, updated without a reload, and the program has to
speak a line-based JSON protocol. What matters from this side:

- its rows appear and change **without a reload**, which is the whole point
- nothing blocks on it. Slow, silent or dead, the last rows it sent are still
  there, and it is restarted the next time the launcher opens
- it can fill the panel for its own rows, and offer a verb or a switch on them
- it may only touch blocks in **its own manifest**, so one app cannot rewrite
  another's rows

The protocol, its limits, and a worked example you can run are in
[Integrating your app](integrating.md). Declaring a `preview` command on the
block overrides whatever the program would have shown.

## Searching inside one block

A block that makes rows can be searched on its own. Two ways, and neither needs
anything declared for the first one:

**Press Enter on the block's row.** You go into it, the list shows only its
rows, and what you type filters them. `Esc` comes back. Every block that lists
(`dir`, `file`, `run`, `connect`) works this way.

**Or name it at the start of a line**, which a block has to opt into:

```toml
[obsnote]
name    = "Obsidian"
aliases = ["obsnote"]
scope   = true
dir     = "~/Documents/my-vault"
```

Now `obsnote invoice` lists only this block's rows matching `invoice`. Any
single-word `name` or alias opens it; a name with a space in it cannot, since
only the first word is matched.

- it is **opt-in on purpose**: the word is reserved as the first word of a
  line, so a block aliased `new` would otherwise swallow every search starting
  with "new "
- `obsnote` with nothing after it is not a scope, it is the block's own row
- a `do` block cannot declare it and Talaria says so, since it makes no rows to
  narrow
- a block that takes `{arg}` keeps that meaning: the word feeds its command
  rather than filtering

Neither is needed just to find a row. A block whose producer names no
placeholder is already in the main index, so the rows it makes are findable by
typing their own names.

## Placeholders

Every command a block declares expands against the selected row: `do` steps, the four verbs, `preview`, `confirm`, and (when the block is drilled into) its `dir`, `file`, `run`, and `cwd` lines.

| Placeholder                                                   | Expands to                                                                              |
| ------------------------------------------------------------- | --------------------------------------------------------------------------------------- |
| `{id}`                                                        | The row's id: its path for a `dir` row, its first field for a `file`/`run` row          |
| `{title}`                                                     | What the row displays                                                                   |
| `{path}`                                                      | The row's filesystem path, when it has one                                              |
| `{dir}`                                                       | The row itself when it is a folder, its parent folder when it is a file                 |
| `{query}`                                                     | What you had typed when you picked the row                                              |
| `{arg}`                                                       | The rest of the line, after the word that named the block. See [Typing into a block](#typing-into-a-block-arg) |
| `{parent.id}` `{parent.title}` `{parent.path}` `{parent.dir}` | The same, for the row above. Repeat `parent.` to go further out: `{parent.parent.path}` |
| `{path:url}`, and `:url` on any of the above                  | The same value, percent-encoded for use inside a URL                                    |

Three rules worth internalising:

**1. Never quote a placeholder yourself.** Every value is shell-escaped on
substitution, so `start "" {path}` handles a folder called `My Project`.
Writing `start "" "{path}"` adds a second set of quotes and can break the path.

**2. A placeholder in the producer makes the block a `then` target, not a row
you can type for.** `do = ["make -C {path} deploy"]` only means something
against a selected project, so Talaria keeps it out of the main index and reaches
it through another block's [`then`](#chaining-blocks-with-then). `do = ["start Slack"]` names nothing, so it is a row you can type for directly. `{arg}` is the
exception, because it is the line you typed rather than a row: see
[Typing into a block](#typing-into-a-block-arg).

Which lines count:

| Line | Counts as the producer? |
| ---- | ----------------------- |
| `do` `dir` `file` `run` | yes |
| `cwd` | yes. `run = "npm test"` with `cwd = "{path}"` is the same block as `run = "npm --prefix {path} test"` |
| `open` `edit` `terminal` `reveal` `preview` `confirm` | no. These already act on a row the block produced |

And one level trips everyone up once. While a block is **producing** rows, the
row you drilled in from _is_ the row, so its `run` line says `{path}`. The
commands that then act on a row it produced are one level further out, so
_there_ the same project is `{parent.path}`:

```toml
run  = "git -C {path} branch --format=\"%(refname:short)\""   # the project
open = "git -C {parent.path} switch {id}"                   # the branch
```

**3. A value that lands inside a URL needs `:url`.** Quoting protects the shell
and does nothing for the URL, so a note called `Notes & ideas (draft).md` ends
the query string early and the app opens the wrong thing, or nothing. `:url`
percent-encodes the value first:

```toml
do = ["start \"\" \"obsidian://open?path={path:url}\""]
```

Both forms can appear in one command, since they mean different things:
`{path}` for the filesystem, `{path:url}` for a URL. `:url` is the one thing
Talaria does **not** shell-quote, and does not need to: what comes out is only
`A-Za-z0-9-._~%`. Put the complete URL in double quotes so its literal
separators, such as `&`, stay part of the argument.

Steps also see the row in their environment, for [a script that would rather read a variable](#point-a-block-at-your-own-script) than take an argument: `LOOK_ID`, `LOOK_TITLE`, `LOOK_PATH`.

Commands run through Windows Command Prompt, so operators such as `&&`, `|`, and `>` work. See [Your shell](#your-shell-and-your-shell-config).

## Typing into a block (`{arg}`)

A block whose producer uses `{arg}` takes the rest of what you typed as its
argument, so it stays a row you can reach directly:

```toml
[newnote]
name    = "New note"
aliases = ["newnote", "nn"]
icon    = "🆕"
do      = ["start \"\" \"obsidian://new?vault=notes&name={arg:url}\""]
```

Type `newnote Meeting with Bob`, or `nn Meeting with Bob`, and the row leads the
results showing `Meeting with Bob` as its subtitle, so `Enter` is not a guess.

- the opening word is the block's `name` or one of its `aliases`, matched
  without regard to case. **The block's id is not one of them**, and a name with
  a space in it cannot be the word either, since you type one token before the
  argument begins. Both are why the example above repeats `newnote` as an alias.
- only a `do` block can take an argument. `dir`, `file` and `run` make their
  rows before you have typed anything, so `{arg}` in one of those is reported
  and the block stays out of the index rather than running with the braces
  still in it.
- `{arg}` is empty when the row was reached any other way, by search or through
  `Ctrl+K`. The query that found a row is not an argument, and handing it over
  would create a note called `meeting`.
- `{arg}` alone, with nothing typed after the word, is also empty, and the row
  is simply the block's own row.
- this is why `{arg}` and `{query}` are different keys. `{query}` means "the
  query that found this row", which only makes sense against a row, so a
  producer using it is reachable only through another block's `then`.

## What Enter does (verbs)

Four verbs have one key each across the whole app, so the same chord means the same thing whatever the row is:

| Verb       | Key                | Meaning                           |
| ---------- | ------------------ | --------------------------------- |
| `open`     | `Enter`            | The main action                   |
| `edit`     | `Ctrl+E` | Open in your editor               |
| `terminal` | `Ctrl+T` | Open a terminal there             |
| `reveal`   | `Ctrl+F` | Show in Explorer / Files |

Declare only what differs from your global [preferred tools](https://noah-code.com/docs/look#configuration-preferred-tools) in `~/AppData/Local/Talaria/config`:

```toml
[projects]
dir      = "~/dev"
only     = "dirs"
edit     = "nvim {path}"
terminal = "tmux new-session -As {title} -c {path}"
```

Writing one of these:

- **Leave it out unless these rows need something different.** Left out, or empty (`edit = ""`), the key uses your tools from `~/AppData/Local/Talaria/config`, which already know whether an editor is an app or needs a terminal.
- **It is a command, so its program has to be installed.** `code {path}` needs VS Code's `code` command, which VS Code does not add by itself. A missing program does nothing when you press the key; `Settings > Extend` lists it under the block.
- **An app by name:** `zed {path}` on Windows.
- **A terminal editor** (`nvim {path}`, `hx {path}`) opens in your `terminal`, the same as a global `text_editor = nvim` does. With no `terminal` declared, Talaria says so instead of running it with nowhere to draw.

The rule for `Enter`:

1. If the block declares `open`, that runs.
2. Otherwise, if the row has a path, the path opens the way any file in Talaria opens. This is why most `dir` blocks declare no verbs at all.
3. Otherwise nothing can happen, and Talaria says so.

A `do` block cannot declare verbs. It already _is_ the action, and a second meaning for `Enter` would be one meaning too many.

## Chaining blocks with `then`

`then` lists other blocks a picked row can reach. Press `Ctrl+K` on a row to open the action menu, the arrow keys to move, `Enter` to run, `Esc` to close.

The target's own producer decides what happens, so `then` is a plain list of names with no mode to declare:

- a target that **performs steps** (`do`) is an **action** on the selected row;
- a target that **produces rows** (`dir`, `file`, `run`) is a **drill-down**: you descend into its rows, and `Esc` comes back.

```toml
[projects]
name = "Projects"
dir  = "~/dev"
only = "dirs"
then = ["deploy", "branches"]

[deploy]                          # an action: runs against the picked project
name = "Deploy"
do   = ["make -C {path} deploy"]

[branches]                        # a drill-down: lists the project's branches
name = "Branches"
run  = "git -C {path} branch --format=\"%(refname:short)\""
open = "git -C {parent.path} switch {id}"
```

`[branches]` is [the level rule](#placeholders) in one block: `run` is asked for
rows while the project is still the selected row, so `{path}` is the project,
and `open` acts on a branch that `run` produced, so there the project is
`{parent.path}`.

Levels stack up to five deep. If you need six, you have stopped using a launcher.

A `then` target may live in another file; names are resolved after everything is loaded, so only a genuine typo is reported.

## Actions on any row (`applies`)

`then` gives a verb to the rows of one block. `applies` gives one to rows **anything** produced, including the files and folders Talaria already indexes:

```toml
[optimize]
name    = "Optimize"
applies = { ext = ["png"] }
do      = ["oxipng -o4 {path}"]
```

Select any `.png` anywhere, press `Ctrl+K`, and Optimize is there. No `[images]` block, no folder to keep the pictures in.

Only a `do` block can declare it. A block that produces rows is a list, and a list is not a verb.

| Written as                                             | Matches                                                       |
| ------------------------------------------------------ | ------------------------------------------------------------- |
| `applies = "files"`                                    | any row whose path is not a directory                         |
| `applies = "dirs"`                                     | any row whose path is a directory                             |
| `applies = "paths"`                                    | any row with a path, apps included                            |
| `applies = "apps"`                                     | app rows                                                      |
| `applies = { ext = ["png"] }`                          | that extension, any case, written without the dot. Files only |
| `applies = { match = ["*.tar.gz"] }`                   | a glob on the file **name**, not the whole path               |
| `applies = { only = "dirs", match = ["*.xcodeproj"] }` | both at once                                                  |

A row with nothing on disk (a settings pane) matches nothing, since `{path}` would be empty.

**Where these land.** After the standard verbs, never in place of them: `Ctrl+E` still edits and `Ctrl+F` still reveals. A row of a block that declares `then` shows that block's own targets first, and these after.

**Keep them narrow.** Every `applies = "paths"` block puts one more entry on every row in the launcher, forever. Ten per row is the ceiling; past that the rest are dropped, highest `bias` first, and the overflow is reported.

## Asking before acting (`confirm`)

```toml
[drop-branch]
name    = "Delete local branch"
confirm = "Delete local branch {id}?"
do      = ["git -C ~/dev/look branch -d {id}"]
```

The question is expanded against the row, so it names what is about to happen. It goes through the same shell-escaping as the command it guards, so a value containing a space appears quoted in the question ('my project'). **Anything destructive should have one.** A launcher makes `Enter` on the wrong row very cheap, and this is the one line that makes it expensive again.

## Row formats: lines and JSON

### `lines` (the default)

One row per line, tab separated:

```
id<TAB>title<TAB>subtitle
```

A bare line with no tabs is a row whose id and title are the same text. Blank lines are skipped.

The **id** is what verbs and placeholders receive, and what usage is recorded against. The **title** is what you see. Keeping them separate lets a row show one thing and act on another:

```
i-0abc123<TAB>web-prod-1<TAB>running, us-east-1
```

Tab separated on purpose: a naive `ls` or `awk` one-liner is already a valid source.

### `json`

Set `format = "json"` for the two fields tabs cannot carry: `path`, which makes a row a real filesystem object (so `Ctrl+E`, `Ctrl+T`, `Ctrl+F`, and `{path}` all work), and a per-row `icon`.

```json
[
  {
    "id": "look",
    "title": "Talaria",
    "subtitle": "3 uncommitted",
    "path": "~/dev/look"
  }
]
```

| Field      | Required | Notes                                                           |
| ---------- | -------- | --------------------------------------------------------------- |
| `id`       | yes      | What actions receive                                            |
| `title`    | no       | Defaults to the id                                              |
| `subtitle` | no       | Defaults to the block name                                      |
| `path`     | no       | Makes the row a filesystem object                               |
| `icon`     | no       | Emoji, SF Symbol name, or an image path. Beats the block's icon |

Three shapes are accepted, whichever your tool already prints: one top-level array, one object per line, or pretty-printed objects run together. A bare string in the array is a row, like a bare line. Keys Talaria does not know are ignored, so you can pipe richer output through untouched.

Use a row `icon` when the rows are not alike (a favicon per history entry, a status glyph per deploy) and the block's `icon` when they are. A row image that is missing or cannot be decoded falls back to the block's icon in both the result list and preview header. Empty row icons and unsupported symbol names also keep the block's icon.

## A script with no TOML at all

Drop an executable straight into `~/AppData/Local/Talaria/sources/`, with no `.toml` beside it:

Create `repos.ps1` in the sources folder:

```powershell
Get-ChildItem "$HOME/dev" -Directory | Where-Object { Test-Path (Join-Path $_.FullName '.git') } | Select-Object -ExpandProperty Name
```

Talaria treats it as a `run` block whose id and name are the file name, and everything else is a default. This is the fastest way to try an idea: if it later needs a `then`, an `open`, or a `preview`, add a `.toml` block that names the script in `run`.

The extension decides which files run: `.exe`, `.cmd`, `.bat`, `.com`, and `.ps1` count, and a `.ps1` is run through PowerShell for you.

Files that are neither executable nor `.toml` are ignored, and Talaria says why rather than staying silent about them.

## Your shell, and your shell config

Talaria runs command text with `cmd /D /S /C`. The command inherits the
environment of the running launcher. If a program is not found, use its full
path or update PATH and restart Talaria. For PowerShell-specific code, invoke
it explicitly or put the code in a `.ps1` file.

### Point a block at your own script

A declaration can run a script instead of a one-line command. Unlike a path
key, command text does not expand a leading tilde. Use an absolute path or
`%USERPROFILE%`. Talaria also passes the row as `LOOK_ID`, `LOOK_TITLE`, and
`LOOK_PATH` environment variables when available. If a script needs no options,
[drop it into the sources folder](#a-script-with-no-toml-at-all).

### Where a command runs

| Command                  | Working directory                                                                                                                                                                 |
| ------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A `do` step, and a verb  | The selected row's folder, meaning its parent when the row is a file. A row with no path (a bundle, a `file` row) leaves it at Talaria's own working directory, so do not rely on it |
| `preview`                | The selected row's folder                                                                                                                                                         |
| A `run` block's producer | Its `cwd` if it declares one, otherwise the system drive root (`%SystemDrive%\`)                                                                                 |

That last row is the one to watch: a `run` block with no `cwd` does **not** start in your home directory, so any relative path in it is resolved against the system drive root. Use absolute paths, or `-C`-style flags, or declare `cwd`.

`cwd` takes `~` and placeholders like any other path: `cwd = "~/dev/look"`, or `cwd = "{path}"` in a drill-down. A `cwd` naming a row placeholder makes the whole block a drill-down, exactly as if the command had named one.

## Ranking and appearance

Your rows compete with apps and files on one scale, and they earn usage history exactly like any other row: run one every morning and it climbs.

- **`name`** is the main handle. Every one of a block's rows carries the block name in its search keywords, so typing `projects` brings up the whole block and `projects look` narrows it.
- **`aliases`** are extra words that find the same rows: `aliases = ["repo", "code"]`.
- **`bias`** nudges a whole block. Negative keeps a big noisy block below your apps and files; positive lifts a small block you always want first. It is a score offset, not a priority level, so the size that helps depends on what you are trying to beat: see [How big a bias](#how-big-a-bias).
- **`icon`** takes an emoji (`"🚀"`), or a path to an image.

### Choose a name nothing else answers to

This is the one that bites quietly. `name` and `aliases` are what you type to reach a block, and they compete with everything Talaria already indexes: your apps, your files and folders, System Settings, your history. Claim a word your machine already uses and every search for it gets muddier. Nothing breaks and nothing is reported.

```toml
[distinctive_example]
name    = "Build logs"     # good: two words, both distinctive
aliases = ["bldlogs"]              # good: short, means nothing else

[generic_example]
name    = "Files"             # a generic name
aliases = ["code", "git"]     # an editor, and a directory half of us have
```

Two rules cover it:

- **Distinctive beats short.** `notes`, `files`, `code`, `git`, `downloads` and `settings` all collide on a normal machine. `zk`, `worktrees` and `standup` collide with nothing.
- **Two words beat one.** `"Build logs"` is reachable by typing either word and matches far less than `sessions` alone.

An alias earns its place only by being shorter than the name _and_ colliding with less, so most blocks need none.

The block **id** (the `[header]`) is what you type only when `name` is omitted, since `name` defaults to it. It has to be unique inside the sources directory. Renaming one loses that block's ranking history, so pick it once and leave it.

### How big a bias

A block's rows match on its **name**, which is a subtitle match, while a file or page whose own title carries your word gets a title match. Those are not close:

| What matched                             | Score     |
| ---------------------------------------- | --------- |
| the row's own title contains your query  | 1200      |
| the row's title _starts with_ your query | +200 more |
| the row's title _is_ your query          | +500 more |
| the block name (how your rows match)     | 900       |

So a row that happens to have your word in its title starts 300 ahead of your block, 500 ahead if its title also starts with that word, and 1000 ahead if the title is exactly it, all before recency. `10` is enough to order two blocks that both match by name; beating a title match takes several hundred.

Remember that `bias` applies to **every** query, not only the one you had in mind. If a single big block is the problem, sinking that block is usually better than lifting everything else past it.

## When things refresh

| Block  | Rows re-read when                       |
| ------ | --------------------------------------- |
| `do`   | reload                                  |
| `dir`  | reload, and on the normal index refresh |
| `file` | reload, and on the normal index refresh |
| `run`  | reload only                             |

Reload is `Ctrl+Shift+;`. It re-reads every file in the sources directory, re-runs every enabled `run` block, and re-indexes. Editing a block and reloading is the whole development loop.

Talaria also watches `~/AppData/Local/Talaria/sources/` and `~/AppData/Local/Talaria/connectors/` (or their overrides) and reloads by itself about two seconds after a `.toml` in either is created, changed, or removed, so a manifest an app installs while Talaria runs is picked up without a keypress.

`run` rows are cached in `~/AppData/Local/Talaria/cache/rows/<block-id>`, which is what makes a failed refresh harmless.

Drill-down levels are different: those rows are produced **live** every time you descend, because they depend on the row you came from.

## Limits

| Limit                                         | Value    | Why                                                                                                          |
| --------------------------------------------- | -------- | ------------------------------------------------------------------------------------------------------------ |
| Rows per block                                | 2,000    | A root pointed at your home directory should give a capped list and a visible warning, not a frozen launcher |
| Default command timeout                       | 5s       | A refresh happens while you wait                                                                             |
| Longest `timeout` a block may ask for         | 30s      | `timeout = "24h"` would otherwise hold the reload for a day                                                  |
| Captured output per command                   | 256 KB   | Both `run` and `preview`                                                                                     |
| Total time one reload spends running commands | 60s      | Blocks run one after another, so without a budget each new source makes every reload slower                  |
| Drill-down depth                              | 5 levels |                                                                                                              |

Blocks below one second of remaining budget are skipped rather than handed a sliver they would fail in.

## Troubleshooting

**My block does not appear at all.**

- Does it declare exactly one of `do`, `dir`, `file`, `run`, `connect`, `ask`? Zero or two is an error and the block is skipped.
- Does its producer, or its `cwd`, mention `{path}`, `{id}`, or another placeholder? Then it is a `then` target by design and never a top-level row. That is [the rule above](#placeholders).
- Is `enabled = false` still sitting in it?
- Is the file extension exactly `.toml`?

**A `run` block shows nothing, or shows stale rows.** Run the command in a terminal first. If it prints nothing, or exits non-zero, or takes longer than the timeout, Talaria keeps the previous rows. That failure is not a declaration error, so it is not in `Settings > Extend`.

**Errors in a declaration are listed in `Settings > Extend`**, under the file or block they belong to, and printed to stderr, one line per problem, prefixed `look sources:`. Launch Talaria from a terminal to read the stderr copy. If you have the repo checked out, the parser will also tell you what it made of a directory:

```powershell
cargo run -p look-sources --example parse_check -- "$env:LOCALAPPDATA/Talaria/sources"
```

It prints every problem, then every block it loaded with its resolved name, icon, and any keys it did not recognise.

**Common messages**

| Message                                                    | Meaning                                                                                                               |
| ---------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| `needs one of do, dir, file, run, connect, or ask`         | The block declares no producer                                                                                        |
| `declares dir and run, but a block is one thing: pick one` | Two producers in one block                                                                                            |
| `a block id cannot contain ":"`                            | Rename the `[header]`                                                                                                 |
| `then names unknown block "x"`                             | A typo, or the target was deleted                                                                                     |
| `duplicate block [x]: only the first is loaded`            | Two blocks share an id, possibly across two files                                                                     |
| `ignored: not executable and not a .toml declaration`      | A file in the directory Talaria cannot use. Use a supported executable extension, or make it a TOML declaration                                       |
| `produced no rows; keeping the previous ones`              | A `run` command printed nothing                                                                                       |
| `The system cannot find the path specified` | Check that the command and its working directory exist. |

**A command works in my terminal but not in Talaria.** In rough order of likelihood:

- **Command not found.** Check the path in a regular Command Prompt. Use the full path or restart Talaria after changing PATH.
- **A relative path.** A `run` block with no `cwd` starts at `/`, not at home. See [Where a command runs](#where-a-command-runs).
- **You quoted a placeholder.** They are escaped for you, so `open "{path}"` is doubly quoted and resolves to nothing. Write `open {path}`.
- **It wants a terminal.** Steps get no stdin and no TTY, so anything that prompts, pages, or draws a full-screen UI will not work. Wrap it in your terminal emulator instead: `ghostty -e top`.

## Values to fill in when installing (`[[setup]]`)

For a file you mean to share. The readiness check catches a folder or a program that is not on this machine, but not a value that is valid and simply yours, like a vault name inside a URL. Name those in `[[setup]]` tables and the install sheet asks for them, with your label beside a folder picker, a file picker, a text box, or a list:

```toml
[notes]
name = "Notes"
dir  = "~/Documents/my-vault"
open = "open 'obsidian://open?vault=my-vault&file={path:url}'"

[[setup]]
label = "Vault folder"
type  = "folder"
block = "notes"
key   = "dir"

[[setup]]
label = "Vault name"
block = "notes"
key   = "open"
match = "my-vault"
note  = "The name Obsidian shows for the vault, URL-encoded: My%20Vault for My Vault"
```

| Key       | What it does                                                                                          |
| --------- | ----------------------------------------------------------------------------------------------------- |
| `label`   | Shown beside the control                                                                              |
| `type`    | `folder`, `file`, `text` (the default), or `choice`                                                   |
| `block`   | The block the value lives in                                                                          |
| `key`     | The key within it. Without `match` it must be a string, and the whole value is replaced               |
| `match`   | The exact text to replace inside that value, which must appear in it exactly once                     |
| `options` | The choices, for `choice`. The value as written must be one of them                                   |
| `note`    | A hint shown under the control                                                                        |

The file still works as written: a field points at a real value, not a placeholder, so copying the `.toml` by hand is unaffected. Filling a value in rewrites only that value, so your comments survive the install. `setup` is reserved as an array of tables and is not a block; the loader skips it.

## Recipes

A few to start from. [lookbook](https://github.com/kunkka19xx/lookbook) has the fuller set, one folder per tool, each with its own README.

**Every project, opened in your editor**

```toml
[projects]
name    = "Projects"
dir     = "~/dev"
only    = "dirs"
aliases = ["repo", "code"]
open    = "code {path}"
```

**A morning routine**

```toml
[morning]
name = "Morning"
icon = "☕"
do = [
  "slack",
  "outlook",
  "start \"\" https://github.com/pulls",
]
```

**SSH hosts from a list you keep by hand**

`~/AppData/Local/Talaria/hosts.txt`:

```
prod-web-1	Production web	us-east-1
db-primary	Primary database	us-east-1
```

```toml
[hosts]
name     = "SSH hosts"
file     = "~/AppData/Local/Talaria/hosts.txt"
icon     = "🖥️"
open     = "wt ssh {id}"
```

**Branches of a project, then a guarded delete**

```toml
[projects]
name = "Projects"
dir  = "~/dev"
only = "dirs"
then = ["branches"]

[branches]
name    = "Branches"
run     = "git -C {path} branch --format=\"%(refname:short)\""   # {path} is the project
preview = "git -C {parent.path} log -10 --oneline {id}"
open    = "git -C {parent.path} switch {id}"
then    = ["drop-branch"]

[drop-branch]
name    = "Delete branch"
confirm = "Delete {id} in {parent.title}?"
do      = ["git -C {parent.path} branch -D {id}"]
```

**A script that decides its own icons**

```toml
[deploys]
name   = "Deploys"
run    = 'powershell -NoProfile -File "%LOCALAPPDATA%\Talaria\bin\deploys.ps1"'
format = "json"
open   = 'start "" {id}'
```

```powershell
# deploys.ps1: one JSON object per line
$records = gh run list --limit 20 --json displayTitle,conclusion,url | ConvertFrom-Json
foreach ($record in $records) {
    @{ id = $record.url; title = $record.displayTitle; subtitle = $record.conclusion } |
        ConvertTo-Json -Compress
}
```

**One verb for every archive you ever download**

```toml
[unpack]
name    = "Unpack here"
applies = { match = ["*.tar.gz", "*.tgz", "*.tar.xz"] }
do      = ["tar -xf {path} -C {dir}"]
```

No list to declare and nothing to keep up to date: it appears on the archive wherever the file index found it.

**Search your notes and open the match**

```toml
[notes]
name    = "Notes"
dir     = "~/notes"
depth   = 2
only    = "files"
match   = ["*.md"]
bias    = -5
edit    = "nvim {path}"
```

## The whole format in one file

`core/sources/example.toml` in the repo is a single annotated file covering every key, kept honest by a test that fails if a key is renamed without updating it. Copy it into `~/AppData/Local/Talaria/sources/` and delete what you do not need.

## Related docs

- User guide: [`docs/user-guide.md`](user-guide.md)
- Feature status: [`docs/features.md`](features.md)
- Architecture guide: [`docs/architecture.md`](architecture.md)
- Ready-made sources: [lookbook](https://github.com/kunkka19xx/lookbook)
