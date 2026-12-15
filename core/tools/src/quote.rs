//! Windows command prompt quoting.

/// `cmd.exe` quoting: wrap in double quotes, double any inside.
///
/// Quoted state is what makes `&`, `|`, `>` and `^` inert, and a doubled quote
/// leaves and re-enters it in one step, so no value can end the argument or
/// start a command of its own. `%NAME%` still expands: the command line has no
/// escape for it, and that is the one thing quoting cannot make literal.
pub fn cmd_quote(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}
