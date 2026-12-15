//! Classify declared tools before handing them to the Windows launcher.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Gui,
    Tty,
    /// A terminal, which hosts an editor rather than being one. Only ever
    /// reached by a tool declared under the wrong key.
    Terminal,
}

/// Editors needing a terminal. `emacs` is absent on purpose: `emacs <path>`
/// starts the GUI build, and wanting `emacs -nw` is declaring a command rather
/// than a tool, which is what a source block is for.
pub const TTY_TOOLS: &[&str] = &[
    "vi", "vim", "nvim", "neovim", "hx", "helix", "kak", "kakoune", "nano", "micro", "pico", "ed",
];

/// Legacy names are still recognized in existing configurations. Launch arguments
/// are defined separately by the Windows terminal table.
pub const TERMINAL_NAMES: &[&str] = &[
    "ghostty",
    "kitty",
    "foot",
    "wezterm",
    "gnome-terminal",
    "ptyxis",
    "terminal",
    "apple terminal",
    "iterm",
    "iterm2",
    "warp",
    "hyper",
    "alacritty",
    "konsole",
    "xterm",
    "urxvt",
    "rxvt",
    "st",
    "kgx",
    "console",
    "xfce4-terminal",
    "tilix",
    "terminator",
    "rio",
    "contour",
    "zutty",
    "tabby",
    "guake",
    "yakuake",
    "sakura",
    "lxterminal",
    "mate-terminal",
    "qterminal",
    "deepin-terminal",
    "cool-retro-term",
    "wt",
    "windows terminal",
];

pub fn surface(tool: &str) -> Surface {
    let name = normalize(tool);
    if TTY_TOOLS.contains(&name.as_str()) {
        Surface::Tty
    } else if TERMINAL_NAMES.contains(&name.as_str()) {
        Surface::Terminal
    } else {
        Surface::Gui
    }
}

/// A declared name reduced to a catalog key. Case, a trailing `.app`, and a
/// leading directory are things a user should not have to get right: naming a
/// specific build (`/opt/homebrew/bin/nvim`) still means nvim.
pub(crate) fn normalize(tool: &str) -> String {
    let trimmed = tool.trim();
    let name = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let lowered = name.to_ascii_lowercase();
    APP_SUFFIXES
        .iter()
        .find_map(|suffix| lowered.strip_suffix(suffix))
        .unwrap_or(&lowered)
        .to_string()
}

const APP_SUFFIXES: [&str; 2] = [".app", ".exe"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windows_editor_path_is_still_the_editor() {
        assert_eq!(
            surface(r"C:\Program Files\Neovim\bin\nvim.exe"),
            Surface::Tty
        );
    }

    #[test]
    fn names_are_unique_and_normalized() {
        let mut seen = std::collections::HashSet::new();
        for name in TTY_TOOLS.iter().chain(TERMINAL_NAMES) {
            assert_eq!(&normalize(name), name);
            assert!(seen.insert(name), "duplicate tool name: {name}");
        }
    }

    /// A terminal is neither: it hosts an editor rather than being one, and a
    /// name reaching `edit` under an editor key is a misconfiguration Look can
    /// name instead of launching something that exits on its own argument.
    #[test]
    fn a_terminal_is_told_apart_from_both_kinds_of_editor() {
        let terminals = [
            "alacritty",
            "Alacritty",
            "/run/current-system/sw/bin/alacritty",
            "konsole",
            "xterm",
            "ghostty",
            "kitty",
            "wezterm",
            "iTerm2",
            "Terminal.app",
            "warp",
        ];
        for tool in terminals {
            assert_eq!(surface(tool), Surface::Terminal, "{tool:?} is a terminal");
        }
    }

    /// Every GUI editor rides the fallback, including ones that did not exist
    /// when this was written: a new editor ships and Look supports it without a
    /// release. `emacs` is deliberately GUI, since `emacs <path>` starts the GUI
    /// build and wanting `emacs -nw` is declaring a command, not a tool.
    #[test]
    fn a_tool_is_tty_only_when_the_catalog_says_so() {
        let tty = [
            "vim",
            "nvim",
            "Helix",
            "hx",
            "kak",
            "nano",
            "micro",
            "/opt/homebrew/bin/nvim",
            "/opt/my tools/nvim",
        ];
        let gui = [
            "zed",
            "vscode",
            "code",
            "cursor",
            "windsurf",
            "sublime",
            "xcode",
            "textmate",
            "emacs",
            "something-nobody-has-shipped-yet",
        ];

        for tool in tty {
            assert_eq!(surface(tool), Surface::Tty, "{tool:?} needs a terminal");
        }
        for tool in gui {
            assert_eq!(surface(tool), Surface::Gui, "{tool:?} draws its own window");
        }
    }
}
