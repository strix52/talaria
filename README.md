<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/readme-header-dark.png">
    <img src="assets/brand/readme-header-light.png" alt="Talaria" width="720">
  </picture>
</h1>

<p align="center">
  <b>Press <kbd>Alt</kbd>+<kbd>Space</kbd>, type a few letters, hit <kbd>Enter</kbd>.</b><br>
  A keyboard launcher for Windows that finds apps, files and folders, and runs a handful of commands. Nothing else.
</p>

<p align="center">
  <a href="https://github.com/strix52/talaria/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/strix52/talaria/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  <a href="LICENSE"><img alt="License: GPL-3.0-or-later" src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue?style=flat-square"></a>
  <img alt="Platform: Windows 10 and 11" src="https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D4?style=flat-square&logo=windows&logoColor=white">
  <img alt="Written in Rust" src="https://img.shields.io/badge/rust-1.95%2B-B7410E?style=flat-square&logo=rust&logoColor=white">
  <img alt="UI: GPUI" src="https://img.shields.io/badge/UI-GPUI-F0B429?style=flat-square">
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#use-it">Use it</a> ·
  <a href="#commands">Commands</a> ·
  <a href="#build-from-source">Build</a> ·
  <a href="#acknowledgements">Acknowledgements</a>
</p>

<p align="center">
  <img src="assets/demo/talaria-demo.gif" alt="Talaria: searching for invoice, typing 48*12.5 to get 600, adding a line to a note, then running a speed test (sped up)" width="720">
</p>

## Why Talaria

Most launchers grow into dashboards: weather, music, clipboard history, AI chat, widgets.
Talaria goes the other way. It does search and a few commands, and it opens instantly.

- **Fast.** Native Rust with a GPU-drawn UI. No Electron, no web view.
- **Keyboard first.** Every action has a key. The mouse is optional.
- **Learns from you.** Results you open for a query rank higher the next time you type it.
- **Commands in search.** Type `speed`, `note` or `shut` and the command shows up next to your apps.
- **Local.** Your index, history and notes stay on your machine. No account, no telemetry.

## Install

Download `Talaria_<version>_x64-setup.exe` from the [latest release](https://github.com/strix52/talaria/releases/latest) and run it.
It installs for your user only, so it needs no admin rights. Windows x64 only.

> [!IMPORTANT]
> The installer is not code-signed yet, so Windows SmartScreen warns about an unknown publisher.
> Click **More info**, then **Run anyway**. To check the download, compare its SHA-256 with the
> `Talaria-<version>-windows-checksums.txt` file in the same release:
>
> ```powershell
> Get-FileHash .\Talaria_0.1.0_x64-setup.exe -Algorithm SHA256
> ```
>
> If you would rather not run an unsigned installer, [build from source](#build-from-source).

Talaria starts at login by default. Turn that off in **Settings → Advanced**.

> [!NOTE]
> Moving from [Look](https://github.com/kunkka19xx/look)? On first start Talaria copies your Look settings,
> sources and usage history. Your Look files are not changed.

## Use it

| Keys | Action |
| --- | --- |
| <kbd>Alt</kbd>+<kbd>Space</kbd> | Show or hide Talaria |
| <kbd>Enter</kbd> | Open the selected result |
| <kbd>Ctrl</kbd>+<kbd>K</kbd> | Show actions for the result |
| <kbd>Ctrl</kbd>+<kbd>N</kbd> | Launch a new instance of the selected app |
| <kbd>Ctrl</kbd>+<kbd>C</kbd> | Copy the path or value |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> | Show the file in Explorer |
| <kbd>Ctrl</kbd>+<kbd>I</kbd> | Paste the file into the app you came from |
| <kbd>Ctrl</kbd>+<kbd>,</kbd> | Settings |
| <kbd>Esc</kbd> | Hide |

Narrow a search with a prefix: `a"` for apps, `f"` for files, `d"` for folders.
Type math such as `sqrt(16) * 3` and press <kbd>Enter</kbd> to copy the answer.

## Commands

Type a command's name in search, or start with `:`.

| Command | What it does |
| --- | --- |
| `:speed` | Internet speed test with a live dashboard: ping, jitter, download, upload, call and streaming quality |
| `:note` | Up to five plain-text notes that save as you type |
| `:calc` | Calculator |
| `:sys` | System information |
| `:shell` | Run a shell command |
| `:lock` `:sleep` `:hibernate` | Lock, sleep or hibernate |
| `:signout` `:restart` `:shutdown` | Sign out, restart or shut down, after you confirm |

<p align="center">
  <img src="assets/demo/commands.png" alt="The command list after typing a colon" width="49%">
  <img src="assets/demo/notes.png" alt="The notes pad with two tabs" width="49%">
</p>

<details>
<summary><b>Notes keys</b></summary>

| Keys | Action |
| --- | --- |
| <kbd>Ctrl</kbd>+<kbd>T</kbd> | New note |
| <kbd>Ctrl</kbd>+<kbd>1</kbd> … <kbd>Ctrl</kbd>+<kbd>5</kbd> | Switch note |
| <kbd>Ctrl</kbd>+<kbd>Delete</kbd> or the tab's × | Delete the note, after you confirm |
| <kbd>Esc</kbd> | Save and go back to search |

`:note buy milk` adds a note without opening the pad. Empty notes are removed when you leave them.

</details>

<details>
<summary><b>Your own sources</b></summary>

Add rows to search from a small TOML file: git branches, SSH hosts, project folders, anything a command can list.
See the [user sources guide](docs/user-sources.md). Reload with <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>;</kbd>.

</details>

<details>
<summary><b>Where Talaria keeps its data</b></summary>

Everything lives in `%LOCALAPPDATA%\Talaria`: the config file, the search index, your notes and your sources.
Delete the folder to reset Talaria.

</details>

## Build from source

You need stable Rust 1.95 or later and the Visual Studio Build Tools (x64). Details are in [BUILDING.md](apps/linows/BUILDING.md).

```sh
git clone https://github.com/strix52/talaria
cd talaria
cargo build --release --locked --manifest-path apps/linows/Cargo.toml -p talaria
```

The binary is `apps\linows\target\release\talaria.exe`.

## Status

Talaria is early (0.x). Expect rough edges.

- **Windows 10 is untested.** Talaria is built and tested on Windows 11. If you run Windows 10,
  please [open an issue](https://github.com/strix52/talaria/issues/new/choose) and say whether it works.
- The speed test panel has known layout bugs: long server names overlap the next row, and the
  details column can cut off. They are cosmetic and will be fixed in a later release.

## Contributing

Bug reports and pull requests are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) first.
Talaria stays small on purpose, so open an issue before you start on a new feature.

## Acknowledgements

Talaria is a fork of [Look](https://github.com/kunkka19xx/look) by kunkka19xx, a cross-platform launcher.
Talaria keeps Look's search engine and Windows shell and removes everything outside search and commands.
[FORK.md](FORK.md) lists what changed.

The speed test uses the [Ookla Speedtest CLI](https://www.speedtest.net/apps/cli), downloaded from speedtest.net
on first use and never bundled. It is free for personal, non-commercial use under
[Ookla's licence](https://www.speedtest.net/about/eula). Without it, Talaria falls back to Cloudflare's speed test.

## License

Talaria is free software under the [GNU General Public License v3.0 or later](LICENSE), the same license as Look.
Third-party notices are in [NOTICE](NOTICE).
