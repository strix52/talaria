use std::collections::VecDeque;
use std::time::Instant;

use linows_backend::netspeed::{Event, Phase, Reading};

const SAMPLE_LIMIT: usize = 120;
const UNKNOWN: &str = "?";
pub const DASH: &str = "\u{2014}";

#[derive(Default)]
pub enum Status {
    #[default]
    Starting,
    Measuring(Phase, Option<f64>),
    Finished,
    Failed(String),
}

impl Status {
    pub fn label(&self) -> String {
        match self {
            Self::Starting => "Starting\u{2026}".into(),
            Self::Measuring(Phase::Ping, _) => "Measuring latency\u{2026}".into(),
            Self::Measuring(Phase::Download, progress) => phase_label("Downloading", *progress),
            Self::Measuring(Phase::Upload, progress) => phase_label("Uploading", *progress),
            Self::Finished => "Finished".into(),
            Self::Failed(_) => "Failed".into(),
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self, Self::Starting | Self::Measuring(_, _))
    }

    /// Overall progress across Ping -> Download -> Upload -> Finished in `0.0..=1.0`.
    pub fn overall_progress(&self) -> f32 {
        match self {
            Self::Starting => 0.03125,
            Self::Measuring(Phase::Ping, progress) => {
                0.0625 + 0.0625 * progress.map_or(0.5, |p| p.clamp(0.0, 1.0) as f32)
            }
            Self::Measuring(Phase::Download, progress) => {
                0.125 + 0.4375 * progress.map_or(0.5, |p| p.clamp(0.0, 1.0) as f32)
            }
            Self::Measuring(Phase::Upload, progress) => {
                0.5625 + 0.4375 * progress.map_or(0.5, |p| p.clamp(0.0, 1.0) as f32)
            }
            Self::Finished | Self::Failed(_) => 1.0,
        }
    }
}

fn phase_label(label: &str, progress: Option<f64>) -> String {
    match progress {
        Some(progress) => format!("{label} {:.0}%", progress.clamp(0.0, 1.0) * 100.0),
        None => format!("{label}…"),
    }
}

#[derive(Default)]
pub struct Dashboard {
    pub status: Status,
    pub reading: Reading,
    pub download: VecDeque<(Instant, f64)>,
    pub upload: VecDeque<(Instant, f64)>,
    pub fallback: bool,
}

impl Dashboard {
    pub fn apply(&mut self, event: Event) {
        match event {
            Event::Connection(connection) => self.reading.connection = connection,
            Event::Measure {
                phase,
                progress,
                value,
                jitter_ms,
            } => {
                self.status = Status::Measuring(phase, progress);
                match phase {
                    Phase::Ping => {
                        self.reading.ping_ms = value;
                        self.reading.jitter_ms = jitter_ms;
                    }
                    Phase::Download => {
                        self.reading.download_bytes_per_second = value;
                        record(&mut self.download, value);
                    }
                    Phase::Upload => {
                        self.reading.upload_bytes_per_second = value;
                        record(&mut self.upload, value);
                    }
                }
            }
            Event::Finished(reading) => {
                self.reading = reading;
                self.status = Status::Finished;
            }
            Event::Failed(message) => self.status = Status::Failed(message),
            Event::Fallback => self.fallback = true,
        }
    }

    pub fn result(&self) -> Option<&Reading> {
        matches!(self.status, Status::Finished).then_some(&self.reading)
    }

    pub fn summary(&self) -> Option<String> {
        let result = self.result()?;
        let connection = &result.connection;
        Some(format!(
            "ISP: {}; Server: {}; Ping: {}; Download: {}; Upload: {}; Result: {}",
            known(connection.isp.as_deref()),
            known(connection.server_display().as_deref()),
            ms(result.ping_ms),
            rate(result.download_bytes_per_second),
            rate(result.upload_bytes_per_second),
            known(result.result_url.as_deref()),
        ))
    }
}

fn record(samples: &mut VecDeque<(Instant, f64)>, value: Option<f64>) {
    if let Some(value) = value {
        if samples.len() == SAMPLE_LIMIT {
            samples.pop_front();
        }
        samples.push_back((Instant::now(), value));
    }
}

pub fn known(value: Option<&str>) -> &str {
    value.filter(|value| !value.is_empty()).unwrap_or(UNKNOWN)
}

pub fn ms(value: Option<f64>) -> String {
    value.map_or_else(|| UNKNOWN.into(), |ms| format!("{ms:.1} ms"))
}

pub fn rate_parts(bytes_per_second: Option<f64>) -> (String, &'static str) {
    match bytes_per_second.map(mbps) {
        Some(mbps) if mbps >= 2000.0 => (format!("{:.3}", mbps / 1000.0), "Gbps"),
        Some(mbps) => (format!("{mbps:.2}"), "Mbps"),
        None => (UNKNOWN.into(), ""),
    }
}

/// Display-ready rate parts using an em-dash placeholder before data lands.
pub fn display_rate_parts(bytes_per_second: Option<f64>) -> (String, &'static str) {
    match bytes_per_second.map(mbps) {
        Some(mbps) if mbps >= 2000.0 => (format!("{:.3}", mbps / 1000.0), "Gbps"),
        Some(mbps) => (format!("{mbps:.2}"), "Mbps"),
        None => (DASH.into(), "Mbps"),
    }
}

pub fn display_ms(value: Option<f64>) -> String {
    value.map_or_else(|| DASH.into(), |ms| format!("{ms:.1} ms"))
}

pub fn display_packet_loss(value: Option<f64>) -> String {
    value.map_or_else(|| DASH.into(), |loss| format!("{loss:.1}%"))
}

pub fn display_known(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

pub fn rate(bytes_per_second: Option<f64>) -> String {
    let (value, unit) = rate_parts(bytes_per_second);
    if unit.is_empty() {
        value
    } else {
        format!("{value} {unit}")
    }
}

fn mbps(bytes_per_second: f64) -> f64 {
    bytes_per_second * 8.0 / 1_000_000.0
}

type Thresholds = &'static [(&'static str, f64)];

pub const ACTIVITIES: [(&str, Thresholds); 3] = [
    ("Voice Call", &[("SD", 0.05), ("HD", 0.1)]),
    (
        "Video Call",
        &[("480p", 1.0), ("720p", 3.0), ("1080p", 5.0), ("4K", 20.0)],
    ),
    (
        "Streaming",
        &[("480p", 1.5), ("720p", 5.0), ("1080p", 10.0), ("4K", 25.0)],
    ),
];

/// Both directions must exceed the activity's threshold in Mbps.
pub fn qualities(reading: &Reading, thresholds: Thresholds) -> impl Iterator<Item = &'static str> {
    let bottleneck = mbps(
        reading
            .download_bytes_per_second
            .unwrap_or_default()
            .min(reading.upload_bytes_per_second.unwrap_or_default()),
    );
    thresholds
        .iter()
        .filter_map(move |&(label, minimum)| (bottleneck > minimum).then_some(label))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_latency_and_rates() {
        assert_eq!(ms(Some(12.34)), "12.3 ms");
        assert_eq!(rate(None), "?");
        assert_eq!(rate(Some(0.0)), "0.00 Mbps");
        assert_eq!(rate(Some(125_000.0)), "1.00 Mbps");
        assert_eq!(rate(Some(249_998_750.0)), "1999.99 Mbps");
        assert_eq!(rate(Some(250_000_000.0)), "2.000 Gbps");
    }

    #[test]
    fn qualifies_activities_in_both_directions() {
        let reading = Reading {
            download_bytes_per_second: Some(8_000_000.0),
            upload_bytes_per_second: Some(625_000.0),
            ..Reading::default()
        };
        let labels = |index: usize| qualities(&reading, ACTIVITIES[index].1).collect::<Vec<_>>();
        assert_eq!(labels(0), ["SD", "HD"]);
        assert_eq!(labels(1), ["480p", "720p"]);
        assert_eq!(labels(2), ["480p"]);
        let no_upload = Reading {
            upload_bytes_per_second: Some(0.0),
            ..reading
        };
        assert!(qualities(&no_upload, ACTIVITIES[0].1).next().is_none());
    }

    #[test]
    fn overall_progress_advances_monotonically_across_phases() {
        let stages = [
            Status::Starting,
            Status::Measuring(Phase::Ping, Some(0.0)),
            Status::Measuring(Phase::Ping, Some(1.0)),
            Status::Measuring(Phase::Download, Some(0.0)),
            Status::Measuring(Phase::Download, Some(0.5)),
            Status::Measuring(Phase::Download, Some(1.0)),
            Status::Measuring(Phase::Upload, Some(0.0)),
            Status::Measuring(Phase::Upload, Some(0.5)),
            Status::Measuring(Phase::Upload, Some(1.0)),
            Status::Finished,
        ];
        for pair in stages.windows(2) {
            assert!(pair[0].overall_progress() <= pair[1].overall_progress());
        }
        assert!(Status::Starting.is_running());
        assert!(Status::Measuring(Phase::Download, Some(0.5)).is_running());
        assert!(!Status::Finished.is_running());
        assert!(!Status::Failed("err".into()).is_running());
    }

    #[test]
    fn display_helpers_use_dash_when_missing() {
        assert_eq!(display_ms(None), DASH);
        assert_eq!(display_ms(Some(11.44)), "11.4 ms");
        assert_eq!(display_packet_loss(None), DASH);
        assert_eq!(display_packet_loss(Some(0.0)), "0.0%");
        assert_eq!(display_rate_parts(None), (DASH.into(), "Mbps"));
        assert_eq!(display_known(Some("  ")), None);
        assert_eq!(display_known(Some("Airtel")), Some("Airtel"));
    }
}
