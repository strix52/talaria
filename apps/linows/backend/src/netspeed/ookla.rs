use std::fs;
use std::io::{self, BufRead, BufReader, Cursor, Read};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{Cancellation, Connection, Event, Phase, Reading};

const ARCHIVE_URL: &str = "https://install.speedtest.net/app/cli/ookla-speedtest-1.2.0-win64.zip";
const ARCHIVE_SHA256: &str = "13e3d888b845d301a556419e31f14ab9bff57e3f06089ef2fd3bdc9ba6841efa";
const MAX_ARCHIVE_BYTES: u64 = 10 * 1024 * 1024;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub(super) enum RunError {
    Unavailable,
    Cancelled,
    Failed(String),
}

pub(super) fn run(
    cancel: &Cancellation,
    emit: &mut impl FnMut(Event),
) -> Result<Reading, RunError> {
    let exe = install().map_err(|error| {
        eprintln!("[speed] installing Ookla CLI: {error}");
        RunError::Unavailable
    })?;
    let mut active = cancel.child.lock().unwrap_or_else(|p| p.into_inner());
    if cancel.is_cancelled() {
        return Err(RunError::Cancelled);
    }
    let mut child = Command::new(exe)
        .args([
            "--format",
            "json",
            "--progress",
            "--accept-license",
            "--accept-gdpr",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| {
            eprintln!("[speed] starting Ookla CLI: {error}");
            RunError::Unavailable
        })?;

    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    *active = Some(child);
    drop(active);
    let (stderr, output) = thread::scope(|scope| {
        let errors = scope.spawn(move || {
            let mut bytes = Vec::new();
            let mut stream = BufReader::new(stderr);
            let _ = stream.by_ref().take(8192).read_to_end(&mut bytes);
            let _ = io::copy(&mut stream, &mut io::sink());
            String::from_utf8_lossy(&bytes).into_owned()
        });
        let output = read_events(BufReader::new(stdout), cancel, emit);
        (errors.join().unwrap(), output)
    });
    let status = loop {
        let mut active = cancel.child.lock().unwrap_or_else(|p| p.into_inner());
        let child = active.as_mut().expect("running Speedtest");
        match child.try_wait().transpose() {
            None => {
                drop(active);
                thread::sleep(Duration::from_millis(25));
            }
            Some(status) => {
                *active = None;
                break status;
            }
        }
    };
    if cancel.is_cancelled() {
        return Err(RunError::Cancelled);
    }

    let status = status.map_err(|error| RunError::Failed(error.to_string()))?;
    if !status.success() {
        let detail = output.error.as_deref().unwrap_or_default();
        return Err(RunError::Failed(describe_failure(
            &format!("{stderr}\n{detail}"),
            status.code(),
        )));
    }
    output.result.ok_or_else(|| {
        RunError::Failed(match output.error {
            Some(error) => describe_failure(&error, status.code()),
            None => "Speedtest exited without producing a result.".into(),
        })
    })
}

fn install() -> io::Result<PathBuf> {
    let dir = crate::startup::data_dir().join("speedtest");
    let exe = dir.join("speedtest.exe");
    if exe.is_file() {
        return Ok(exe);
    }

    let bytes = download_archive()?;
    if !verify_sha256(&bytes, ARCHIVE_SHA256) {
        return Err(io::Error::other("Ookla archive SHA-256 mismatch"));
    }

    fs::create_dir_all(&dir)?;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
    let mut binary = archive.by_name("speedtest.exe")?;
    let mut staged = tempfile::NamedTempFile::new_in(dir)?;
    io::copy(&mut binary, staged.as_file_mut())?;
    match staged.persist_noclobber(&exe) {
        Ok(_) => Ok(exe),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists && exe.is_file() => {
            Ok(exe)
        }
        Err(error) => Err(error.error),
    }
}

fn download_archive() -> io::Result<Vec<u8>> {
    let mut child = Command::new("curl.exe")
        .args([
            "-q",
            "--fail",
            "--silent",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            "20",
            "--max-filesize",
            &MAX_ARCHIVE_BYTES.to_string(),
            ARCHIVE_URL,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .expect("piped stdout")
        .take(MAX_ARCHIVE_BYTES + 1)
        .read_to_end(&mut bytes);
    if read.is_err() || bytes.len() as u64 > MAX_ARCHIVE_BYTES {
        let _ = child.kill();
        let _ = child.wait();
        read?;
        return Err(io::Error::other("Ookla archive exceeds the download limit"));
    }
    if !child.wait()?.success() {
        return Err(io::Error::other("Could not download the Ookla archive"));
    }
    Ok(bytes)
}

fn verify_sha256(bytes: &[u8], expected: &str) -> bool {
    format!("{:x}", Sha256::digest(bytes)) == expected
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Interface {
    internal_ip: Option<String>,
    external_ip: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct Server {
    name: Option<String>,
    location: Option<String>,
    country: Option<String>,
    host: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Metadata {
    isp: Option<String>,
    interface: Interface,
    server: Server,
}

impl From<Metadata> for Connection {
    fn from(meta: Metadata) -> Self {
        Self {
            isp: meta.isp,
            internal_ip: meta.interface.internal_ip,
            external_ip: meta.interface.external_ip,
            server: meta.server.name,
            server_location: meta.server.location,
            server_country: meta.server.country,
            server_host: meta.server.host,
        }
    }
}

#[derive(Debug, Deserialize)]
struct Ping {
    latency: f64,
    jitter: Option<f64>,
    progress: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct Bandwidth {
    bandwidth: f64,
    progress: Option<f64>,
}

impl Bandwidth {
    fn measure(self, phase: Phase) -> Event {
        Event::Measure {
            phase,
            progress: self.progress,
            value: Some(self.bandwidth),
            jitter_ms: None,
        }
    }
}

#[derive(Debug, Deserialize)]
struct ResultLink {
    url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Final {
    #[serde(flatten)]
    metadata: Metadata,
    ping: Ping,
    download: Bandwidth,
    upload: Bandwidth,
    packet_loss: Option<f64>,
    result: ResultLink,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Message {
    TestStart(Metadata),
    Ping {
        ping: Ping,
    },
    Download {
        download: Bandwidth,
    },
    Upload {
        upload: Bandwidth,
    },
    Result(Box<Final>),
    Error {
        message: String,
    },
    Log {
        level: String,
        message: String,
    },
    #[serde(other)]
    Unknown,
}

fn parse_event(line: &str) -> Result<Option<Event>, serde_json::Error> {
    Ok(Some(match serde_json::from_str(line)? {
        Message::TestStart(meta) => Event::Connection(meta.into()),
        Message::Ping { ping } => Event::Measure {
            phase: Phase::Ping,
            progress: ping.progress,
            value: Some(ping.latency),
            jitter_ms: ping.jitter,
        },
        Message::Download { download } => download.measure(Phase::Download),
        Message::Upload { upload } => upload.measure(Phase::Upload),
        Message::Result(reading) => Event::Finished(Reading {
            connection: reading.metadata.into(),
            ping_ms: Some(reading.ping.latency),
            jitter_ms: reading.ping.jitter,
            packet_loss: reading.packet_loss,
            download_bytes_per_second: Some(reading.download.bandwidth),
            upload_bytes_per_second: Some(reading.upload.bandwidth),
            result_url: reading
                .result
                .url
                .filter(|url| url.starts_with("https://www.speedtest.net/result/")),
        }),
        Message::Error { message } => Event::Failed(message),
        Message::Log { level, message } if level == "error" => Event::Failed(message),
        Message::Log { .. } | Message::Unknown => return Ok(None),
    }))
}

#[derive(Default)]
struct Output {
    result: Option<Reading>,
    error: Option<String>,
}

fn read_events(
    stdout: impl BufRead,
    cancel: &Cancellation,
    emit: &mut impl FnMut(Event),
) -> Output {
    let mut output = Output::default();
    let mut connection = Connection::default();
    for line in stdout.lines() {
        if cancel.is_cancelled() {
            break;
        }
        match line {
            Ok(line) if !line.trim().is_empty() => match parse_event(&line) {
                Ok(Some(Event::Connection(update))) => {
                    connection = update.clone();
                    emit(Event::Connection(update));
                }
                Ok(Some(Event::Finished(mut reading))) => {
                    let final_meta = reading.connection;
                    reading.connection = Connection {
                        isp: final_meta.isp.or(connection.isp.take()),
                        internal_ip: final_meta.internal_ip.or(connection.internal_ip.take()),
                        external_ip: final_meta.external_ip.or(connection.external_ip.take()),
                        server: final_meta.server.or(connection.server.take()),
                        server_location: final_meta
                            .server_location
                            .or(connection.server_location.take()),
                        server_country: final_meta
                            .server_country
                            .or(connection.server_country.take()),
                        server_host: final_meta.server_host.or(connection.server_host.take()),
                    };
                    output.result = Some(reading);
                }
                Ok(Some(Event::Failed(error))) => {
                    output.error.get_or_insert(error);
                }
                Ok(Some(event)) => emit(event),
                Ok(None) => {}
                Err(_) => {
                    output
                        .error
                        .get_or_insert_with(|| "Could not read data from Speedtest".into());
                }
            },
            Ok(_) => {}
            Err(error) => {
                output.error = Some(error.to_string());
                break;
            }
        }
    }
    output
}

fn describe_failure(stderr: &str, code: Option<i32>) -> String {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("nonetworkconnection") || lower.contains("network is unreachable") {
        return "The internet connection appears to be offline.".into();
    }
    if lower.contains("too many requests") || lower.contains("limit reached") {
        return "Ookla's rate limit was reached. Try again in a few minutes.".into();
    }
    let detail = stderr
        .lines()
        .map(|line| {
            line.split_once("[error]")
                .map_or(line, |(_, detail)| detail)
                .trim()
        })
        .filter(|line| !line.is_empty())
        .find_map(|line| match parse_event(line) {
            Ok(Some(Event::Failed(message))) => Some(message),
            Ok(_) => None,
            Err(_) => Some(line.to_string()),
        });
    match (detail, code) {
        (Some(detail), _) => format!("Speedtest failed: {detail}"),
        (None, Some(code)) => format!("Speedtest exited with code {code}."),
        (None, None) => "Speedtest exited unexpectedly.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ookla_events() {
        let Some(Event::Connection(connection)) = parse_event(r#"{"type":"testStart","isp":"Example ISP","interface":{"internalIp":"192.168.1.2","externalIp":"203.0.113.2"},"server":{"id":42,"host":"speed.example.com","name":"Example Host","location":"Pune","country":"India"}}"#).unwrap() else {
            panic!("expected connection");
        };
        assert_eq!(connection.isp.as_deref(), Some("Example ISP"));
        assert_eq!(connection.internal_ip.as_deref(), Some("192.168.1.2"));
        assert_eq!(connection.external_ip.as_deref(), Some("203.0.113.2"));
        assert_eq!(
            connection.server_display().as_deref(),
            Some("Example Host, Pune")
        );
        assert_eq!(connection.server_country.as_deref(), Some("India"));
        assert_eq!(connection.server_host.as_deref(), Some("speed.example.com"));

        assert_eq!(
            parse_event(r#"{"type":"ping","ping":{"jitter":0.3,"latency":12.3,"progress":0.5}}"#)
                .unwrap(),
            Some(Event::Measure {
                phase: Phase::Ping,
                progress: Some(0.5),
                value: Some(12.3),
                jitter_ms: Some(0.3)
            })
        );
        assert_eq!(
            parse_event(r#"{"type":"download","download":{"bandwidth":12500000,"bytes":6250000,"elapsed":500,"progress":0.25}}"#).unwrap(),
            Some(Event::Measure { phase: Phase::Download, progress: Some(0.25), value: Some(12_500_000.0), jitter_ms: None })
        );
        let Some(Event::Finished(reading)) = parse_event(r#"{"type":"result","isp":"Example ISP","interface":{"externalIp":"203.0.113.2"},"server":{"name":"Example Host","location":"Pune"},"ping":{"jitter":0.3,"latency":12.3},"download":{"bandwidth":12500000},"upload":{"bandwidth":2500000},"packetLoss":0,"result":{"id":"123","url":"https://www.speedtest.net/result/c/123"}}"#).unwrap() else {
            panic!("expected final reading");
        };
        assert_eq!(reading.connection.isp.as_deref(), Some("Example ISP"));
        assert_eq!(reading.packet_loss, Some(0.0));
        assert_eq!(reading.download_bytes_per_second, Some(12_500_000.0));
        assert_eq!(reading.upload_bytes_per_second, Some(2_500_000.0));
        assert_eq!(
            reading.result_url.as_deref(),
            Some("https://www.speedtest.net/result/c/123")
        );
        assert_eq!(
            parse_event(r#"{"type":"log","level":"error","message":"Too many requests"}"#).unwrap(),
            Some(Event::Failed("Too many requests".into()))
        );
    }

    #[test]
    fn explains_cli_failures() {
        assert!(describe_failure("NoNetworkConnection", Some(1)).contains("offline"));
        for error in ["TOO MANY REQUESTS", "Limit reached"] {
            assert!(describe_failure(error, Some(1)).contains("rate limit"));
        }
        assert_eq!(
            describe_failure("[time] [error] Configuration failed", Some(1)),
            "Speedtest failed: Configuration failed"
        );
        assert_eq!(
            describe_failure(
                r#"{"type":"log","level":"error","message":"Configuration failed"}"#,
                Some(1),
            ),
            "Speedtest failed: Configuration failed"
        );
    }

    #[test]
    fn keeps_connection_details_from_test_start() {
        let lines = concat!(
            r#"{"type":"testStart","isp":"Example ISP","server":{"name":"Example Host","location":"Pune"}}"#,
            "\n",
            r#"{"type":"result","ping":{"latency":12.3},"download":{"bandwidth":12500000},"upload":{"bandwidth":2500000},"result":{}}"#,
        );
        let output = read_events(lines.as_bytes(), &Cancellation::default(), &mut |_| {});
        let result = output.result.unwrap();
        assert_eq!(result.connection.isp.as_deref(), Some("Example ISP"));
        assert_eq!(
            result.connection.server_display().as_deref(),
            Some("Example Host, Pune")
        );
    }

    #[test]
    fn verifies_sha256() {
        let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify_sha256(b"abc", digest));
        assert!(!verify_sha256(b"abd", digest));
    }
}
