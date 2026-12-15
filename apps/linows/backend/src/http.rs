//! Tiny blocking HTTP-GET-JSON helper built on the system `curl`, shared by all
//! Lookbook and update requests.

use std::io::Read;
use std::process::{Command, Stdio};

use std::os::windows::process::CommandExt;
// Suppress the console window when curl spawns from a GUI shell.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const USER_AGENT: &str = "Talaria-Launcher";
/// Appended after the body so one stdout carries both; split on the last newline.
const WRITE_OUT_STATUS: &str = "\n%{http_code}";
const HTTP_OK: u16 = 200;
const HTTP_MULTIPLE_CHOICES: u16 = 300;
const MAX_BODY_BYTES: u64 = 20 * 1024 * 1024;
/// What `WRITE_OUT_STATUS` adds after the body: a newline and three digits.
const STATUS_SUFFIX_BYTES: u64 = 4;

/// Returns a JSON response from a successful GET within the timeout.
pub fn get_json(url: &str, timeout_secs: u32) -> Option<serde_json::Value> {
    serde_json::from_slice(&get_bytes(url, timeout_secs)?).ok()
}

/// GETs `url` and returns the body of a 2xx reply as is, for binary payloads
/// such as a Lookbook source.
pub fn get_bytes(url: &str, timeout_secs: u32) -> Option<Vec<u8>> {
    let stdout = curl(url, timeout_secs)?;
    let (body, status) = split_status(&stdout)?;
    is_success(status).then(|| body.to_vec())
}

fn is_success(status: u16) -> bool {
    (HTTP_OK..HTTP_MULTIPLE_CHOICES).contains(&status)
}

/// curl's stdout: the body followed by `WRITE_OUT_STATUS`.
fn curl(url: &str, timeout_secs: u32) -> Option<Vec<u8>> {
    let mut command = Command::new("curl");
    command.args([
        "-s",
        "-m",
        &timeout_secs.to_string(),
        "--user-agent",
        USER_AGENT,
        "--tlsv1.2",
        "-w",
        WRITE_OUT_STATUS,
    ]);
    command.arg(url);
    command.creation_flags(CREATE_NO_WINDOW);

    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = Vec::new();
    let read = (child.stdout.take()?)
        .take(MAX_BODY_BYTES + STATUS_SUFFIX_BYTES + 1)
        .read_to_end(&mut stdout);
    if read.is_err() || stdout.len() as u64 > MAX_BODY_BYTES + STATUS_SUFFIX_BYTES {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    }
    child.wait().ok()?.success().then_some(stdout)
}

/// Splits curl's stdout at the last newline into the body and the status.
/// The body keeps its own newlines, trailing one included.
fn split_status(stdout: &[u8]) -> Option<(&[u8], u16)> {
    let at = stdout.iter().rposition(|&b| b == b'\n')?;
    let status = std::str::from_utf8(&stdout[at + 1..])
        .ok()?
        .trim()
        .parse()
        .ok()?;
    Some((&stdout[..at], status))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_body_from_written_out_status() {
        assert_eq!(
            split_status(b"{\"a\":1}\n200"),
            Some((&b"{\"a\":1}"[..], 200))
        );
        assert!(is_success(200));

        let (body, status) = split_status(b"line1\nline2\n\n429").expect("parsed");
        assert_eq!(body, b"line1\nline2\n");
        assert!(!is_success(status));
        assert_eq!(status, 429);

        assert!(split_status(b"no status written out").is_none());
        assert!(split_status(b"body\nnot-a-status").is_none());
    }
}
