use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    ClipboardItem, Context, Div, FocusHandle, FontWeight, Keystroke, PathBuilder, Rgba, Task,
    canvas, div, point, prelude::*, px, relative, svg,
};
use linows_backend::netspeed::{self, Cancellation, Phase};

use super::{Commands, KeyOutcome};
use crate::launcher::Launcher;
use crate::speed::{self, ACTIVITIES, Dashboard, Status};
use crate::theme::{self, Theme};

pub const ID: &str = "speed";
const EULA: &str = "https://www.speedtest.net/about/eula";

struct Run {
    cancel: Arc<Cancellation>,
    _updates: Task<()>,
}

impl Drop for Run {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub struct Panel {
    pub(super) focus: FocusHandle,
    run: Option<Run>,
    dashboard: Dashboard,
    copied: bool,
}

impl Panel {
    pub fn new(cx: &mut Context<Launcher>) -> Self {
        Self {
            focus: cx.focus_handle(),
            run: None,
            dashboard: Dashboard::default(),
            copied: false,
        }
    }

    pub fn enter(&mut self, cx: &mut Context<Launcher>) {
        self.leave();
        self.dashboard = Dashboard::default();
        self.copied = false;
        let cancel = Arc::new(Cancellation::default());
        let worker_cancel = cancel.clone();
        let (send, receive) = async_channel::bounded(32);
        let worker = crate::bg::blocking(move || {
            netspeed::run(&worker_cancel, |event| {
                let _ = send.send_blocking(event);
            });
        });
        let updates = cx.spawn(async move |this, cx| {
            while let Ok(event) = receive.recv().await {
                if this
                    .update(cx, |this, cx| {
                        this.commands.speed.dashboard.apply(event);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
            worker.get().await;
        });
        self.run = Some(Run {
            cancel,
            _updates: updates,
        });
        cx.notify();
    }

    pub fn leave(&mut self) {
        self.run = None;
    }

    pub fn key(&mut self, ks: &Keystroke, cx: &mut Context<Launcher>) -> KeyOutcome {
        let mods = ks.modifiers;
        if mods.alt || mods.platform || mods.shift {
            return KeyOutcome::Pass;
        }
        // This panel has its own focus handle and contains no text inputs.
        match (mods.control, ks.key.as_str()) {
            (false, "r") => self.enter(cx),
            (true, "c") => {
                if let Some(summary) = self.dashboard.summary() {
                    cx.write_to_clipboard(ClipboardItem::new_string(summary));
                    self.copied = true;
                    cx.notify();
                }
            }
            (false, "enter") => {
                if let Some(url) = self
                    .dashboard
                    .result()
                    .and_then(|result| result.result_url.as_deref())
                {
                    cx.open_url(url);
                }
            }
            _ => return KeyOutcome::Pass,
        }
        KeyOutcome::Consumed
    }
}

pub fn panel(frame: &Commands, th: &Theme) -> Div {
    let state = &frame.speed;
    let view = &state.dashboard;
    div()
        .size_full()
        .flex()
        .flex_col()
        .p(px(theme::CONTENT_PADDING))
        .gap(px(10.0))
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .gap(px(12.0))
                .child(meter(view, th))
                .child(details(view, th)),
        )
        .when(state.copied, |el| {
            el.child(
                div()
                    .text_size(px(th.font_size - 2.0))
                    .text_color(th.success)
                    .child("Summary copied"),
            )
        })
        .when(view.fallback, |el| {
            el.child(
                div()
                    .text_size(px(th.font_size - 2.0))
                    .text_color(th.text_secondary)
                    .child("Using Cloudflare because the Ookla CLI was unavailable."),
            )
        })
        .child(
            div()
                .id("speed-license")
                .text_size(px(th.font_size - 2.0))
                .text_color(th.text_muted)
                .hover(|el| el.text_color(th.accent))
                .cursor_pointer()
                .on_click(|_, _, cx| cx.open_url(EULA))
                .child("© 2026 Ookla"),
        )
}

fn meter(view: &Dashboard, th: &Theme) -> Div {
    let readings = &view.reading;
    let mut meters = div().flex().w_full().justify_center().gap(px(8.0));
    meters = match &view.status {
        Status::Starting => meters.child(metric(
            "Speed test",
            ("?".into(), ""),
            th.font_size * 2.2,
            th,
        )),
        Status::Measuring(Phase::Ping, _) => meters.child(metric(
            "Ping",
            (
                readings
                    .ping_ms
                    .map_or_else(|| "?".into(), |ms| format!("{ms:.1}")),
                "ms",
            ),
            th.font_size * 2.5,
            th,
        )),
        Status::Measuring(Phase::Download, _) => meters.child(
            metric(
                "Download",
                speed::rate_parts(readings.download_bytes_per_second),
                th.font_size * 2.5,
                th,
            )
            .child(sparkline(&view.download, th.success, th)),
        ),
        Status::Measuring(Phase::Upload, _) => meters.child(
            metric(
                "Upload",
                speed::rate_parts(readings.upload_bytes_per_second),
                th.font_size * 2.5,
                th,
            )
            .child(sparkline(&view.upload, th.accent, th)),
        ),
        Status::Finished => meters
            .child(
                metric(
                    "Download",
                    speed::rate_parts(readings.download_bytes_per_second),
                    th.font_size * 1.45,
                    th,
                )
                .child(sparkline(&view.download, th.success, th)),
            )
            .child(
                metric(
                    "Upload",
                    speed::rate_parts(readings.upload_bytes_per_second),
                    th.font_size * 1.45,
                    th,
                )
                .child(sparkline(&view.upload, th.accent, th)),
            ),
        Status::Failed(message) => meters.child(
            div()
                .text_size(px(th.font_size))
                .text_color(th.danger)
                .child(message.clone()),
        ),
    };
    let progress = match view.status {
        Status::Measuring(_, progress) => progress,
        _ => None,
    };
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(12.0))
        .p(px(10.0))
        .rounded(px(th.control_radius()))
        .bg(th.card_face())
        .border_1()
        .border_color(th.border)
        .child(meters)
        .children(progress.map(|progress| {
            div()
                .w_full()
                .h(px(3.0))
                .rounded(px(th.chip_radius()))
                .bg(th.border)
                .child(
                    div()
                        .w(relative(progress.clamp(0.0, 1.0) as f32))
                        .h_full()
                        .rounded(px(th.chip_radius()))
                        .bg(th.accent),
                )
        }))
}

fn metric(label: &str, (value, unit): (String, &str), size: f32, th: &Theme) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(4.0))
        .text_size(px(th.font_size - 2.0))
        .text_color(th.text_secondary)
        .child(label.to_string())
        .child(
            div()
                .font_family(th.mono_family.clone())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(size))
                .text_color(th.text)
                .whitespace_nowrap()
                .child(value),
        )
        .child(div().h(px(th.font_size + 2.0)).child(unit.to_string()))
}

fn sparkline(samples: &VecDeque<(Instant, f64)>, color: Rgba, th: &Theme) -> impl IntoElement {
    let samples = samples.clone();
    let line = theme::hsla_of(color);
    let baseline = theme::hsla_of(th.border);
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let mut track = PathBuilder::stroke(px(1.0));
            track.move_to(bounds.bottom_left() - point(px(0.0), px(1.0)));
            track.line_to(bounds.bottom_right() - point(px(0.0), px(1.0)));
            if let Ok(path) = track.build() {
                window.paint_path(path, baseline);
            }
            let (Some(&(first, _)), Some(&(last, _))) = (samples.front(), samples.back()) else {
                return;
            };
            let span = last.duration_since(first).as_secs_f32();
            if span == 0.0 {
                return;
            }
            let max = samples.iter().map(|(_, value)| *value).fold(1.0, f64::max);
            let mut path = PathBuilder::stroke(px(1.5));
            for (i, (time, value)) in samples.iter().enumerate() {
                let x = time.duration_since(first).as_secs_f32() / span;
                let y = (*value / max) as f32;
                let p = bounds.origin
                    + point(
                        px(1.0) + (bounds.size.width - px(2.0)) * x,
                        px(2.0) + (bounds.size.height - px(4.0)) * (1.0 - y),
                    );
                if i == 0 {
                    path.move_to(p);
                } else {
                    path.line_to(p);
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, line);
            }
        },
    )
    .w_full()
    .h(px(44.0))
    .mt(px(10.0))
}

fn details(view: &Dashboard, th: &Theme) -> impl IntoElement {
    let reading = &view.reading;
    let connection = &reading.connection;
    let (glyph, color) = match &view.status {
        Status::Finished => (crate::glyphs::CHECK, th.success),
        Status::Failed(_) => (crate::glyphs::X_CIRCLE, th.danger),
        _ => (crate::glyphs::CLOCK, th.accent),
    };
    let status = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .text_color(color)
        .child(svg().path(glyph).size(px(14.0)).text_color(color))
        .child(view.status.label());
    let result = view.result();
    let url = result.and_then(|result| result.result_url.clone());
    let link = match url {
        Some(url) => div()
            .id("speed-result-link")
            .cursor_pointer()
            .text_color(th.accent)
            .hover(|el| el.text_color(th.text))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .child("Open result")
                    .child(svg().path(crate::glyphs::EXTERNAL_LINK).size(px(12.0))),
            )
            .on_click(move |_, _, cx| cx.open_url(&url))
            .into_any_element(),
        None => div().child("?").into_any_element(),
    };
    div()
        .id("speed-details")
        .flex_1()
        .min_w_0()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .text_size(px(th.font_size - 2.0))
        .child(row("Status", status, th))
        .child(separator(th))
        .children(ACTIVITIES.map(|(label, thresholds)| {
            let tags: Vec<_> = result
                .into_iter()
                .flat_map(|reading| speed::qualities(reading, thresholds))
                .collect();
            let value = if tags.is_empty() {
                div().child(if result.is_some() {
                    "Not enough bandwidth"
                } else {
                    "?"
                })
            } else {
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(3.0))
                    .children(tags.into_iter().map(|tag| {
                        div()
                            .px(px(5.0))
                            .rounded(px(th.chip_radius()))
                            .bg(th.card_face())
                            .text_color(th.accent)
                            .child(tag)
                    }))
            };
            row(label, value, th)
        }))
        .child(separator(th))
        .children(
            [
                ("ISP", speed::known(connection.isp.as_deref()).to_owned()),
                (
                    "Server",
                    speed::known(connection.server_display().as_deref()).to_owned(),
                ),
                ("Ping", speed::ms(reading.ping_ms)),
                ("Jitter", speed::ms(reading.jitter_ms)),
                (
                    "Packet loss",
                    reading
                        .packet_loss
                        .map_or_else(|| "?".into(), |loss| format!("{loss:.1}%")),
                ),
                ("Download", speed::rate(reading.download_bytes_per_second)),
                ("Upload", speed::rate(reading.upload_bytes_per_second)),
                (
                    "External IP",
                    speed::known(connection.external_ip.as_deref()).to_owned(),
                ),
            ]
            .map(|(label, value)| row(label, div().child(value), th)),
        )
        .child(row("Result link", link, th))
}

fn row(label: &'static str, value: impl IntoElement, th: &Theme) -> Div {
    div()
        .flex()
        .gap(px(6.0))
        .child(
            div()
                .w(px(76.0))
                .flex_shrink_0()
                .text_color(th.text_secondary)
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(value))
}

fn separator(th: &Theme) -> Div {
    div().h(px(1.0)).flex_shrink_0().my(px(4.0)).bg(th.border)
}
