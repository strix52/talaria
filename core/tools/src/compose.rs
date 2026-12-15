//! Turning an action plus an object into one thing the shell can launch.

use std::path::Path;

use crate::catalog::{Surface, surface};
use crate::{Tools, key};

/// Where a path with no directory of its own lives.
const CURRENT_DIR: &str = ".";
/// Editor flags that need no terminal (matched as prefixes).
const NO_TERMINAL_FLAGS: [&str; 3] = ["--remote", "--headless", "-es"];
const REMOTE_UI_FLAG: &str = "--remote-ui";
const QUOTES: [char; 2] = ['"', '\''];
/// How a source's command line runs on Windows, as it does outside a terminal.
const WINDOWS_COMMAND_SHELL: [&str; 4] = ["cmd", "/D", "/S", "/C"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    File(String),
    Folder(String),
}

impl Target {
    pub fn path(&self) -> &str {
        match self {
            Target::File(path) | Target::Folder(path) => path,
        }
    }

    /// A folder is its own directory, a file's is its parent. Lexical: core
    /// never touches the filesystem to answer this.
    pub fn dir(&self) -> String {
        match self {
            Target::Folder(path) => path.clone(),
            // A bare filename has an empty parent and a root path has none.
            // Either would compose `cd ''`, which fails in the new window.
            Target::File(path) => Path::new(path)
                .parent()
                .map(|parent| parent.to_string_lossy().into_owned())
                .filter(|parent| !parent.is_empty())
                .unwrap_or_else(|| CURRENT_DIR.to_string()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launch {
    Shell {
        tool: String,
        command: String,
    },
    /// For a platform with no POSIX shell to compose through. A terminal that
    /// takes no directory flag is opened in one by `cwd` alone.
    Argv {
        tool: String,
        args: Vec<String>,
        cwd: String,
    },
    /// For the platform's application launcher (`open -a`), since a GUI app may
    /// ship no CLI and only the native side can find a bundle.
    Application {
        tool: String,
        path: String,
    },
    /// No tool declared, so the platform's own handler does it. This is today's
    /// behavior, and the reason declaring nothing changes nothing.
    SystemDefault {
        path: String,
    },
}

impl Launch {
    pub fn tool(&self) -> Option<&str> {
        match self {
            Launch::Shell { tool, .. }
            | Launch::Argv { tool, .. }
            | Launch::Application { tool, .. } => Some(tool),
            Launch::SystemDefault { .. } => None,
        }
    }
}

/// Every variant names something the user can act on: an action that is merely
/// absent reads as the feature being broken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unavailable {
    NotDeclared {
        key: &'static str,
    },
    TerminalRequired {
        tool: String,
        key: &'static str,
    },
    /// A terminal declared where an editor was meant. Named rather than tried:
    /// a terminal handed a path exits on the argument it cannot read, which
    /// reads as the action doing nothing at all.
    NotAnEditor {
        tool: String,
        key: &'static str,
    },
    CannotRunCommand {
        tool: String,
    },
}

impl Unavailable {
    /// Shown as-is, so both shells word it the same way.
    pub fn message(&self) -> String {
        match self {
            Unavailable::NotDeclared { key } => format!("Set {key} in your Talaria config"),
            Unavailable::TerminalRequired { tool, key } => {
                format!("{tool} runs in a terminal; set {key} in your Talaria config")
            }
            Unavailable::NotAnEditor { tool, key } => {
                format!("{tool} is a terminal; set {key} to the editor it should run")
            }
            Unavailable::CannotRunCommand { tool } => {
                format!("{tool} cannot be told to run a command")
            }
        }
    }

    /// The config key that would fix this, when one would.
    pub fn key(&self) -> Option<&'static str> {
        match self {
            Unavailable::NotDeclared { key }
            | Unavailable::TerminalRequired { key, .. }
            | Unavailable::NotAnEditor { key, .. } => Some(key),
            Unavailable::CannotRunCommand { .. } => None,
        }
    }
}

/// What Look can do to a row through a declared tool. Ids are shared so every
/// shell names the same action the same way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Edit,
    TerminalHere,
    Reveal,
}

impl Action {
    pub const ALL: &'static [Action] = &[Action::Edit, Action::TerminalHere, Action::Reveal];

    pub const fn id(self) -> &'static str {
        match self {
            Action::Edit => "edit",
            Action::TerminalHere => "terminal",
            Action::Reveal => "reveal",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|action| action.id() == id)
    }

    pub fn resolve(self, tools: &Tools, target: &Target) -> Result<Launch, Unavailable> {
        match self {
            Action::Edit => edit(tools, target),
            Action::TerminalHere => terminal_here(tools, target),
            Action::Reveal => Ok(reveal(tools, target)),
        }
    }
}

/// Show the target in a file manager. Undeclared means the platform's own, which
/// is what the launcher does today, so this never fails.
pub fn reveal(tools: &Tools, target: &Target) -> Launch {
    let path = target.path().to_string();
    match declared(&tools.file_manager) {
        // A custom manager is opened at the containing folder: only the
        // platform's own can select the file inside it.
        Some(manager) => Launch::Application {
            tool: manager.to_string(),
            path: target.dir(),
        },
        None => Launch::SystemDefault { path },
    }
}

/// `text_editor` for a file, `code_editor` for a folder; declaring one covers
/// both.
pub fn edit(tools: &Tools, target: &Target) -> Result<Launch, Unavailable> {
    let (preferred, fallback, missing) = match target {
        Target::File(_) => (&tools.text_editor, &tools.code_editor, key::TEXT_EDITOR),
        Target::Folder(_) => (&tools.code_editor, &tools.text_editor, key::CODE_EDITOR),
    };

    // Filtered before the choice, not after: a blank preferred key must fall
    // through to the other editor rather than swallow it.
    let editor = declared(preferred)
        .or_else(|| declared(fallback))
        .ok_or(Unavailable::NotDeclared { key: missing })?;

    match surface(editor) {
        Surface::Terminal => Err(Unavailable::NotAnEditor {
            tool: editor.to_string(),
            key: missing,
        }),
        Surface::Gui => Ok(Launch::Application {
            tool: editor.to_string(),
            path: target.path().to_string(),
        }),
        Surface::Tty => in_terminal(tools, target, Hosted::Editor(editor)),
    }
}

/// A source's own command line, opened in the declared terminal when the
/// program it starts needs one (`nvim {path}`). Run bare it gets no terminal and
/// exits at once, which reads as the action doing nothing. `None` when the
/// program does not need a terminal and the line can run as it is.
pub fn command_in_terminal(
    tools: &Tools,
    target: &Target,
    line: &str,
) -> Option<Result<Launch, Unavailable>> {
    let program = program_of(line)?;
    let needs_terminal = surface(program) == Surface::Tty
        && !line
            .split_whitespace()
            .filter(|word| *word != REMOTE_UI_FLAG)
            .any(|word| NO_TERMINAL_FLAGS.iter().any(|flag| word.starts_with(flag)));
    needs_terminal.then(|| in_terminal(tools, target, Hosted::Command { program, line }))
}

fn program_of(line: &str) -> Option<&str> {
    let line = line.trim_start();
    match line.chars().next()? {
        quote if QUOTES.contains(&quote) => line[quote.len_utf8()..].split(quote).next(),
        _ => line.split_whitespace().next(),
    }
}

/// A declared name, trimmed, or `None` when the key is absent or blank.
fn declared(value: &Option<String>) -> Option<&str> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

pub fn terminal_here(tools: &Tools, target: &Target) -> Result<Launch, Unavailable> {
    in_terminal(tools, target, Hosted::Shell)
}

/// What a terminal is opened to run.
enum Hosted<'a> {
    /// A shell in the target's directory: the terminal is the point.
    Shell,
    /// A declared TTY editor, handed the target's path.
    Editor(&'a str),
    /// A source's own command line, already expanded, starting `program`.
    Command { program: &'a str, line: &'a str },
}

fn in_terminal(tools: &Tools, target: &Target, hosted: Hosted) -> Result<Launch, Unavailable> {
    let terminal = declared(&tools.terminal).ok_or_else(|| match hosted {
        Hosted::Shell => Unavailable::NotDeclared { key: key::TERMINAL },
        Hosted::Editor(tool) | Hosted::Command { program: tool, .. } => {
            Unavailable::TerminalRequired {
                tool: tool.to_string(),
                key: key::TERMINAL,
            }
        }
    })?;

    windows_launch(terminal, target, &hosted)
}

/// `windows_terminals` owns which argv a terminal takes.
/// Paths go in with backslashes, the separator every console host parses.
fn windows_launch(terminal: &str, target: &Target, hosted: &Hosted) -> Result<Launch, Unavailable> {
    let cwd = native_path(&target.dir());
    let path = native_path(target.path());
    let command: Vec<&str> = match *hosted {
        Hosted::Shell => Vec::new(),
        Hosted::Editor(tool) => vec![tool, &path],
        Hosted::Command { line, .. } => WINDOWS_COMMAND_SHELL.into_iter().chain([line]).collect(),
    };

    let args = crate::windows_terminals::argv(terminal, &cwd, &command).ok_or_else(|| {
        Unavailable::CannotRunCommand {
            tool: terminal.to_string(),
        }
    })?;

    Ok(Launch::Argv {
        tool: terminal.to_string(),
        args,
        cwd,
    })
}

fn native_path(path: &str) -> String {
    path.replace('/', "\\")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools(text: Option<&str>, code: Option<&str>, terminal: Option<&str>) -> Tools {
        Tools {
            text_editor: text.map(str::to_string),
            code_editor: code.map(str::to_string),
            terminal: terminal.map(str::to_string),
            ..Tools::default()
        }
    }

    fn file() -> Target {
        Target::File("/tmp/a.txt".into())
    }

    fn folder() -> Target {
        Target::Folder("/tmp".into())
    }

    #[test]
    fn nothing_declared_names_the_key_to_set() {
        let none = Tools::default();
        assert_eq!(
            edit(&none, &file()),
            Err(Unavailable::NotDeclared {
                key: key::TEXT_EDITOR
            })
        );
        assert_eq!(
            edit(&none, &folder()),
            Err(Unavailable::NotDeclared {
                key: key::CODE_EDITOR
            })
        );
    }

    /// Asked before the platform split, so both compositions name the same key.
    #[test]
    fn a_terminal_with_nothing_declared_names_the_terminal_key() {
        assert_eq!(
            terminal_here(&Tools::default(), &folder()),
            Err(Unavailable::NotDeclared { key: key::TERMINAL })
        );
    }

    /// Windows has no shell to compose through, so the terminal is started
    /// directly: its own argv, in the target directory.
    #[test]
    fn a_windows_terminal_is_started_in_the_target_directory() {
        assert_eq!(
            terminal_here(
                &tools(None, None, Some("wt")),
                &Target::Folder("C:/look".into())
            ),
            Ok(Launch::Argv {
                tool: "wt".into(),
                args: vec!["-d".into(), "C:\\look".into()],
                cwd: "C:\\look".into(),
            })
        );
        // A file row opens its parent, the same as everywhere else.
        assert_eq!(
            terminal_here(
                &tools(None, None, Some("cmd")),
                &Target::File("C:/look/a.txt".into())
            ),
            Ok(Launch::Argv {
                tool: "cmd".into(),
                args: Vec::new(),
                cwd: "C:\\look".into(),
            })
        );
    }

    /// A TTY editor still needs a terminal on Windows, and rides in as argv
    /// rather than as a quoted shell line.
    #[test]
    fn a_windows_tty_editor_rides_in_its_terminals_argv() {
        assert_eq!(
            edit(&tools(Some("nvim"), None, None), &file()),
            Err(Unavailable::TerminalRequired {
                tool: "nvim".into(),
                key: key::TERMINAL
            })
        );
        assert_eq!(
            edit(
                &tools(Some("nvim"), None, Some("wt")),
                &Target::File("C:/look/a.txt".into())
            ),
            Ok(Launch::Argv {
                tool: "wt".into(),
                args: vec![
                    "-d".into(),
                    "C:\\look".into(),
                    "nvim".into(),
                    "C:\\look\\a.txt".into()
                ],
                cwd: "C:\\look".into(),
            })
        );
        // cmd takes no argv for a command, and says so rather than opening a
        // window that ignores the editor.
        assert_eq!(
            edit(&tools(Some("nvim"), None, Some("cmd")), &file()),
            Err(Unavailable::CannotRunCommand { tool: "cmd".into() })
        );
    }

    #[test]
    fn edit_prefers_the_editor_for_the_row_kind() {
        let both = tools(Some("zed"), Some("cursor"), None);
        assert_eq!(edit(&both, &file()).unwrap().tool(), Some("zed"));
        assert_eq!(edit(&both, &folder()).unwrap().tool(), Some("cursor"));
    }

    #[test]
    fn one_editor_declared_serves_both_row_kinds() {
        assert_eq!(
            edit(&tools(None, Some("zed"), None), &file())
                .unwrap()
                .tool(),
            Some("zed")
        );
        assert_eq!(
            edit(&tools(Some("zed"), None, None), &folder())
                .unwrap()
                .tool(),
            Some("zed")
        );
    }

    /// `Option::or` would keep the blank and never consult the fallback, so a
    /// usable editor would be reported as undeclared.
    #[test]
    fn a_blank_key_falls_through_to_the_other_editor() {
        assert_eq!(
            edit(&tools(Some("   "), Some("zed"), None), &file())
                .unwrap()
                .tool(),
            Some("zed")
        );
        assert_eq!(
            edit(&tools(Some("zed"), Some(""), None), &folder())
                .unwrap()
                .tool(),
            Some("zed")
        );
        assert_eq!(
            edit(&tools(Some("   "), None, None), &file()),
            Err(Unavailable::NotDeclared {
                key: key::TEXT_EDITOR
            })
        );
    }

    /// A GUI editor is handed to the platform launcher with the path, since only
    /// native code can find and start a bundle.
    /// The trap this exists for: a terminal handed a path exits on the argument
    /// it cannot read, so the row reads as doing nothing at all.
    #[test]
    fn a_terminal_named_as_an_editor_says_which_key_to_fix() {
        for terminal in ["alacritty", "wt", "Windows Terminal", "wezterm"] {
            assert_eq!(
                edit(&tools(Some(terminal), None, Some("wt")), &file()),
                Err(Unavailable::NotAnEditor {
                    tool: terminal.into(),
                    key: key::TEXT_EDITOR
                }),
                "{terminal:?} on a file row"
            );
            assert_eq!(
                edit(&tools(None, Some(terminal), None), &folder()),
                Err(Unavailable::NotAnEditor {
                    tool: terminal.into(),
                    key: key::CODE_EDITOR
                }),
                "{terminal:?} on a folder row"
            );
        }
    }

    #[test]
    fn a_gui_editor_goes_to_the_application_launcher() {
        assert_eq!(
            edit(
                &tools(None, Some("zed"), None),
                &Target::Folder("/tmp/look".into())
            ),
            Ok(Launch::Application {
                tool: "zed".into(),
                path: "/tmp/look".into()
            })
        );
    }

    /// An empty `cd ''` fails inside the new window, so every target has to
    /// resolve to a directory something can change into.
    #[test]
    fn every_target_resolves_to_a_usable_directory() {
        let cases = [
            (Target::Folder("/tmp/look".into()), "/tmp/look"),
            (Target::File("/tmp/look/a.txt".into()), "/tmp/look"),
            (Target::File("a.txt".into()), CURRENT_DIR),
            (Target::File("/".into()), CURRENT_DIR),
        ];

        for (target, expected) in cases {
            assert_eq!(target.dir(), expected, "{target:?}");
        }
    }

    /// (label, file_manager, target, expected). Only the platform's own manager
    /// can select a file inside its folder, so a declared one is opened at the
    /// containing directory instead.
    #[test]
    fn reveal_uses_the_declared_manager_or_the_platform() {
        let platform = |path: &str| Launch::SystemDefault { path: path.into() };
        let app = |path: &str| Launch::Application {
            tool: "nautilus".into(),
            path: path.into(),
        };
        let cases: &[(&str, Option<&str>, Target, Launch)] = &[
            ("nothing declared", None, file(), platform("/tmp/a.txt")),
            (
                "a blank declaration",
                Some("  "),
                file(),
                platform("/tmp/a.txt"),
            ),
            (
                "a file opens its folder",
                Some("nautilus"),
                Target::File("/tmp/look/a.txt".into()),
                app("/tmp/look"),
            ),
            (
                "a folder is its own",
                Some("nautilus"),
                Target::Folder("/tmp/look".into()),
                app("/tmp/look"),
            ),
        ];

        for (label, manager, target, expected) in cases {
            let declared = Tools {
                file_manager: manager.map(str::to_string),
                ..Tools::default()
            };
            assert_eq!(&reveal(&declared, target), expected, "{label}");
        }
    }

    /// (reason, key that would fix it, what the message must name).
    #[test]
    fn a_reason_names_what_would_fix_it() {
        let cases: &[(Unavailable, Option<&str>, &str)] = &[
            (
                Unavailable::NotDeclared {
                    key: key::TEXT_EDITOR,
                },
                Some(key::TEXT_EDITOR),
                key::TEXT_EDITOR,
            ),
            (
                Unavailable::TerminalRequired {
                    tool: "nvim".into(),
                    key: key::TERMINAL,
                },
                Some(key::TERMINAL),
                "nvim",
            ),
            (
                Unavailable::NotAnEditor {
                    tool: "alacritty".into(),
                    key: key::TEXT_EDITOR,
                },
                Some(key::TEXT_EDITOR),
                "alacritty",
            ),
            (
                Unavailable::CannotRunCommand {
                    tool: "warp".into(),
                },
                None,
                "warp",
            ),
        ];

        for (reason, expected_key, mentions) in cases {
            assert_eq!(reason.key(), *expected_key, "{reason:?}");
            let message = reason.message();
            assert!(
                message.contains(mentions),
                "{reason:?} should name {mentions:?}: {message}"
            );
        }
    }

    #[test]
    fn a_sources_gui_command_runs_as_it_is() {
        let declared = tools(None, None, Some("alacritty"));
        assert_eq!(
            command_in_terminal(&declared, &file(), "code '/tmp/a.txt'"),
            None
        );
        assert_eq!(command_in_terminal(&declared, &file(), "  "), None);
    }

    #[test]
    fn a_remote_or_headless_editor_runs_without_a_terminal() {
        let none = tools(None, None, None);
        for line in [
            "nvim --server /tmp/nvim.sock --remote '/tmp/a.txt'",
            "vim --remote-silent '/tmp/a.txt'",
            "nvim --headless -c 'wq' '/tmp/a.txt'",
        ] {
            assert_eq!(command_in_terminal(&none, &file(), line), None, "{line}");
        }
        assert!(
            command_in_terminal(&none, &file(), "nvim --server /tmp/nvim.sock --remote-ui")
                .is_some()
        );
    }

    #[test]
    fn a_quoted_editor_path_is_still_recognised() {
        assert_eq!(
            command_in_terminal(
                &tools(None, None, None),
                &file(),
                "\"/opt/my tools/nvim\" '/tmp/a.txt'"
            ),
            Some(Err(Unavailable::TerminalRequired {
                tool: "/opt/my tools/nvim".into(),
                key: key::TERMINAL
            }))
        );
    }

    #[test]
    fn action_ids_round_trip_and_reject_the_unknown() {
        for action in Action::ALL {
            assert_eq!(Action::from_id(action.id()), Some(*action));
        }
        assert_eq!(Action::from_id("frobnicate"), None);
    }

    #[test]
    fn resolve_dispatches_to_the_same_result_as_the_direct_call() {
        let declared = tools(None, Some("zed"), Some("alacritty"));
        let target = Target::Folder("/tmp/look".into());

        assert_eq!(
            Action::Edit.resolve(&declared, &target),
            edit(&declared, &target)
        );
        assert_eq!(
            Action::TerminalHere.resolve(&declared, &target),
            terminal_here(&declared, &target)
        );
        assert_eq!(
            Action::Reveal.resolve(&declared, &target),
            Ok(reveal(&declared, &target))
        );
    }
}
