//! Speed test events for the launcher dashboard.

use std::process::Child;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

mod ookla;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Connection {
    pub isp: Option<String>,
    pub internal_ip: Option<String>,
    pub external_ip: Option<String>,
    pub server: Option<String>,
    pub server_location: Option<String>,
    pub server_country: Option<String>,
    pub server_host: Option<String>,
}

impl Connection {
    pub fn server_display(&self) -> Option<String> {
        let parts: Vec<_> = [&self.server, &self.server_location]
            .into_iter()
            .filter_map(|part| part.as_deref().filter(|part| !part.is_empty()))
            .collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Reading {
    pub connection: Connection,
    pub ping_ms: Option<f64>,
    pub jitter_ms: Option<f64>,
    pub packet_loss: Option<f64>,
    pub download_bytes_per_second: Option<f64>,
    pub upload_bytes_per_second: Option<f64>,
    pub result_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Phase {
    Ping,
    Download,
    Upload,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Connection(Connection),
    Measure {
        phase: Phase,
        progress: Option<f64>,
        value: Option<f64>,
        jitter_ms: Option<f64>,
    },
    Fallback,
    Finished(Reading),
    Failed(String),
}

static RUN: Mutex<()> = Mutex::new(());

#[derive(Default)]
pub struct Cancellation {
    cancelled: AtomicBool,
    child: Mutex<Option<Child>>,
}

impl Cancellation {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        if let Some(child) = self
            .child
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_mut()
        {
            let _ = child.kill();
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

/// Blocks on the worker thread. A restart cancels the previous worker before
/// taking the same lock, so only one test can draw traffic at a time.
pub fn run(cancel: &Cancellation, mut emit: impl FnMut(Event)) {
    let _run = RUN.lock().unwrap_or_else(|poison| poison.into_inner());
    if cancel.is_cancelled() {
        return;
    }

    match ookla::run(cancel, &mut emit) {
        Ok(reading) => {
            if !cancel.is_cancelled() {
                emit(Event::Finished(reading));
            }
            return;
        }
        Err(ookla::RunError::Cancelled) => return,
        Err(ookla::RunError::Failed(message)) => {
            if !cancel.is_cancelled() {
                emit(Event::Failed(message));
            }
            return;
        }
        Err(ookla::RunError::Unavailable) => {
            if cancel.is_cancelled() {
                return;
            }
            emit(Event::Fallback);
        }
    }

    let result = look_netspeed::run_with_progress(|progress| {
        if cancel.is_cancelled() {
            return false;
        }
        use look_netspeed::Progress;
        let (phase, value) = match progress {
            Progress::Latency(value) => (Phase::Ping, value),
            Progress::Download(bits) => (Phase::Download, bits.map(|bits| bits / 8.0)),
            Progress::Upload(bits) => (Phase::Upload, bits.map(|bits| bits / 8.0)),
        };
        emit(Event::Measure {
            phase,
            progress: value.map(|_| 1.0),
            value,
            jitter_ms: None,
        });
        true
    });
    if !cancel.is_cancelled() {
        emit(match result {
            Ok(reading) => Event::Finished(Reading {
                connection: Connection {
                    isp: reading.provider,
                    external_ip: reading.public_ip,
                    server: reading.download_source,
                    ..Connection::default()
                },
                ping_ms: reading.latency_ms,
                download_bytes_per_second: cloudflare_rate(reading.download_bits_per_second),
                upload_bytes_per_second: cloudflare_rate(reading.upload_bits_per_second),
                ..Reading::default()
            }),
            Err(error) => Event::Failed(error.message().to_string()),
        });
    }
}

fn cloudflare_rate(bits: f64) -> Option<f64> {
    (bits > 0.0).then_some(bits / 8.0)
}
