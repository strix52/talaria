//! Power commands run from the search catalog.

use gpui::Context;
use linows_backend::power;

use crate::confirm::Confirm;
use crate::glyphs;
use crate::launcher::Launcher;
use crate::modes::CommandEntry;

pub(crate) type Run = fn() -> Result<(), &'static str>;

pub(crate) struct Action {
    run: Run,
    question: Option<&'static str>,
}

const fn command(
    id: &'static str,
    title: &'static str,
    aliases: &'static [&'static str],
    detail: &'static str,
    glyph: &'static str,
    run: Run,
    question: Option<&'static str>,
) -> CommandEntry {
    CommandEntry {
        id,
        title,
        aliases,
        detail,
        glyph,
        power: Some(Action { run, question }),
    }
}

pub(crate) const LOCK: CommandEntry = command(
    "lock",
    "Lock",
    &[],
    "Lock the session",
    glyphs::LOCK,
    power::lock,
    None,
);
pub(crate) const SLEEP: CommandEntry = command(
    "sleep",
    "Sleep",
    &[],
    "Put the computer to sleep",
    glyphs::MOON,
    power::sleep,
    Some("Put the computer to sleep?"),
);
pub(crate) const HIBERNATE: CommandEntry = command(
    "hibernate",
    "Hibernate",
    &[],
    "Hibernate the computer",
    glyphs::MOON,
    power::hibernate,
    Some("Hibernate the computer?"),
);
pub(crate) const SIGNOUT: CommandEntry = command(
    "signout",
    "Sign Out",
    &["log off", "log out"],
    "Sign out of the session",
    glyphs::LOG_OUT,
    power::signout,
    Some("Sign out of the session?"),
);
pub(crate) const RESTART: CommandEntry = command(
    "restart",
    "Restart",
    &["reboot"],
    "Restart the computer",
    glyphs::REFRESH,
    power::restart,
    Some("Restart the computer?"),
);
pub(crate) const SHUTDOWN: CommandEntry = command(
    "shutdown",
    "Shut Down",
    &["power off"],
    "Shut down the computer",
    glyphs::POWER,
    power::shutdown,
    Some("Shut down the computer?"),
);

impl Action {
    pub(crate) fn activate(
        &self,
        glyph: &'static str,
        launcher: &mut Launcher,
        cx: &mut Context<Launcher>,
    ) {
        let run = self.run;
        if let Some(question) = self.question {
            launcher.ask(
                Confirm {
                    title: question.into(),
                    detail: String::new(),
                    glyph: Some(glyph),
                    on_yes: Some(Box::new(move |this, cx| this.run_power(run, cx))),
                },
                cx,
            );
        } else {
            launcher.run_power(run, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::commands::{Commands, inline_command};
    use crate::modes::{COMMAND_ENTRIES, REGULAR_COMMANDS, command_rows};
    use crate::rows::Open;

    #[test]
    fn power_commands_are_catalog_actions_and_only_lock_runs_immediately() {
        for id in [
            "lock",
            "sleep",
            "hibernate",
            "signout",
            "restart",
            "shutdown",
        ] {
            let index = Commands::index_of(id).expect("power command in catalog");
            assert!(index >= REGULAR_COMMANDS.len());
            let entry = &COMMAND_ENTRIES[index];
            let action = entry.power.as_ref().expect("power action configured");
            assert_eq!(action.question.is_none(), id == "lock");
            assert!(inline_command(&format!(":{id} ")).is_none());
            let rows = command_rows(id);
            assert!(matches!(&rows[0].open, Open::Command(command) if command == id));
        }
    }
}
