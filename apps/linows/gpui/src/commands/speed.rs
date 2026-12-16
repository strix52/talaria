use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, Div, Entity, FocusHandle, Global, Keystroke,
    PaintQuad, PathBuilder, Rgba, SharedString, Task, canvas, div, point, prelude::*, px, relative,
    size, svg,
};
use linows_backend::netspeed::{self, Cancellation, Phase};

use super::{Commands, KeyOutcome};
use crate::controls;
use crate::elide::middle_elided;
use crate::glyphs;
use crate::launcher::Launcher;
use crate::speed::{self, ACTIVITIES, Dashboard, Status};
use crate::theme::{self, Theme};

pub const ID: &str = "speed";
const EULA: &str = "https://www.speedtest.net/about/eula";
const COPIED_CLEAR_MS: u64 = 1800;
const PANEL_PADDING_Y: f32 = 12.0;
const SECTION_GAP: f32 = 10.0;
const CARD_GAP: f32 = 10.0;
const STAT_GAP: f32 = 8.0;
const SPARKLINE_H: f32 = 34.0;
const SPARKLINE_FILL_ALPHA: f32 = 0.14;
const ACTIVE_BORDER_ALPHA: f32 = 0.48;
const LIVE_DOT: f32 = 6.0;
const DETAIL_LABEL_W: f32 = 96.0;

struct Run {
    cancel: Arc<Cancellation>,
    _updates: Task<()>,
}

impl Drop for Run {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// Process-lived speed test state so switching commands or hiding the launcher
/// lets a test keep running and preserves its last result.
#[derive(Default)]
struct SpeedSession {
    dashboard: Dashboard,
    run: Option<Run>,
    started: bool,
    generation: u64,
}

impl SpeedSession {
    fn is_running(&self) -> bool {
        self.run.is_some() && self.dashboard.status.is_running()
    }

    fn ensure_started(&mut self, cx: &mut Context<Self>) {
        if !self.started {
            self.start(cx);
        }
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.stop();
        self.started = true;
        let generation = self.generation;
        self.dashboard = Dashboard::default();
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
                    .update(cx, |session, cx| {
                        if session.generation != generation {
                            return;
                        }
                        session.dashboard.apply(event);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
            worker.get().await;
            let _ = this.update(cx, |session, cx| {
                if session.generation == generation {
                    session.run = None;
                    cx.notify();
                }
            });
        });
        self.run = Some(Run {
            cancel,
            _updates: updates,
        });
        cx.notify();
    }

    fn stop(&mut self) {
        self.generation += 1;
        self.run = None;
    }
}

struct SpeedGlobal(Entity<SpeedSession>);

impl Global for SpeedGlobal {}

fn global_session(cx: &mut App) -> Entity<SpeedSession> {
    if let Some(global) = cx.try_global::<SpeedGlobal>() {
        return global.0.clone();
    }
    let session = cx.new(|_| SpeedSession::default());
    cx.set_global(SpeedGlobal(session.clone()));
    session
}

/// Stop any active speed test worker before the process exits.
pub fn shutdown(cx: &mut App) {
    let Some(session) = cx.try_global::<SpeedGlobal>().map(|g| g.0.clone()) else {
        return;
    };
    session.update(cx, |session, _| session.stop());
}

pub struct Panel {
    pub(super) focus: FocusHandle,
    session: Entity<SpeedSession>,
    copied: bool,
    _copied_clear: Option<Task<()>>,
}

impl Panel {
    pub fn new(cx: &mut Context<Launcher>) -> Self {
        let session = global_session(cx);
        cx.observe(&session, |_, _, cx| cx.notify()).detach();
        Self {
            focus: cx.focus_handle(),
            session,
            copied: false,
            _copied_clear: None,
        }
    }

    pub fn is_running(&self, cx: &App) -> bool {
        self.session.read(cx).is_running()
    }

    pub fn enter(&mut self, cx: &mut Context<Launcher>) {
        self.copied = false;
        self._copied_clear = None;
        self.session
            .update(cx, |session, cx| session.ensure_started(cx));
        cx.notify();
    }

    pub fn rerun(&mut self, cx: &mut Context<Launcher>) {
        self.copied = false;
        self._copied_clear = None;
        self.session.update(cx, |session, cx| session.start(cx));
        cx.notify();
    }

    pub fn leave(&mut self) {
        self.copied = false;
        self._copied_clear = None;
    }

    pub fn key(&mut self, ks: &Keystroke, cx: &mut Context<Launcher>) -> KeyOutcome {
        let mods = ks.modifiers;
        if mods.alt || mods.platform || mods.shift {
            return KeyOutcome::Pass;
        }
        // This panel has its own focus handle and contains no text inputs.
        match (mods.control, ks.key.as_str()) {
            (false, "r") => self.rerun(cx),
            (true, "c") => {
                if let Some(summary) = self.session.read(cx).dashboard.summary() {
                    cx.write_to_clipboard(ClipboardItem::new_string(summary));
                    self.copied = true;
                    self._copied_clear = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(COPIED_CLEAR_MS))
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            this.commands.speed.copied = false;
                            cx.notify();
                        });
                    }));
                    cx.notify();
                }
            }
            (false, "enter") => {
                if let Some(url) = self
                    .session
                    .read(cx)
                    .dashboard
                    .result()
                    .and_then(|result| result.result_url.clone())
                {
                    cx.open_url(&url);
                }
            }
            _ => return KeyOutcome::Pass,
        }
        KeyOutcome::Consumed
    }
}

pub fn panel(frame: &Commands, th: &Theme, cx: &App) -> Div {
    let state = &frame.speed;
    let view = &state.session.read(cx).dashboard;
    let failure = match &view.status {
        Status::Failed(message) => Some(message.as_str()),
        _ => None,
    };
    div()
        .size_full()
        .flex()
        .flex_col()
        .px(px(theme::CONTENT_PADDING))
        .py(px(PANEL_PADDING_Y))
        .gap(px(SECTION_GAP))
        .child(header(view, state.copied, th))
        .when_some(failure, |el, message| el.child(failure_banner(message, th)))
        .when(view.fallback, |el| el.child(fallback_notice(th)))
        .child(hero_pair(view, th))
        .child(latency_strip(view, th))
        .child(details_card(view, th))
}

fn header(view: &Dashboard, copied: bool, th: &Theme) -> Div {
    let (glyph, status_color) = match &view.status {
        Status::Finished => (glyphs::CHECK, th.success),
        Status::Failed(_) => (glyphs::X_CIRCLE, th.danger),
        Status::Starting => (glyphs::CLOCK, th.accent),
        Status::Measuring(Phase::Download, _) => (glyphs::ACTIVITY, th.success),
        Status::Measuring(_, _) => (glyphs::ACTIVITY, th.accent),
    };
    let progress_color = match &view.status {
        Status::Finished => th.success,
        Status::Failed(_) => th.danger,
        Status::Measuring(Phase::Download, _) => th.success,
        _ => th.accent,
    };
    let result_url = view.result().and_then(|result| result.result_url.clone());

    let top_row = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    svg()
                        .path(glyph)
                        .size(px(14.0))
                        .flex_shrink_0()
                        .text_color(status_color),
                )
                .child(
                    div()
                        .text_size(px(th.font_size - 1.0))
                        .line_height(px((th.font_size - 1.0) * theme::LABEL_LINE_HEIGHT))
                        .text_color(status_color)
                        .whitespace_nowrap()
                        .child(view.status.label()),
                )
                .when(copied, |el| {
                    el.child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(th.chip_radius()))
                            .bg(theme::veil(th.success, 0.14))
                            .border_1()
                            .border_color(theme::veil(th.success, 0.32))
                            .text_size(px(th.font_size - 3.0))
                            .line_height(px((th.font_size - 3.0) * theme::LABEL_LINE_HEIGHT))
                            .text_color(th.success)
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .child("Copied"),
                    )
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.0))
                .when_some(result_url, |el, url| {
                    el.child(
                        div()
                            .id("speed-result-link")
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(th.chip_radius()))
                            .bg(th.control_fill)
                            .border_1()
                            .border_color(th.border)
                            .cursor_pointer()
                            .text_size(px(th.font_size - 2.0))
                            .line_height(px((th.font_size - 2.0) * theme::LABEL_LINE_HEIGHT))
                            .text_color(th.accent)
                            .hover(|s| s.bg(th.selection_fill).text_color(th.text))
                            .on_click(move |_, _, cx| cx.open_url(&url))
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .whitespace_nowrap()
                            .child("Open result")
                            .child(svg().path(glyphs::EXTERNAL_LINK).size(px(11.0))),
                    )
                })
                .child(
                    div()
                        .id("speed-license")
                        .text_size(px(th.font_size - 2.0))
                        .line_height(px((th.font_size - 2.0) * theme::LABEL_LINE_HEIGHT))
                        .text_color(th.text_muted)
                        .hover(|el| el.text_color(th.accent))
                        .cursor_pointer()
                        .whitespace_nowrap()
                        .on_click(|_, _, cx| cx.open_url(EULA))
                        .child("© 2026 Ookla"),
                ),
        );

    let progress = div()
        .w_full()
        .h(px(2.0))
        .rounded_full()
        .bg(th.border)
        .overflow_hidden()
        .child(
            div()
                .w(relative(view.status.overall_progress()))
                .h_full()
                .rounded_full()
                .bg(progress_color),
        );

    div()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(top_row)
        .child(progress)
}

fn failure_banner(message: &str, th: &Theme) -> Div {
    div()
        .flex_shrink_0()
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(th.chip_radius()))
        .bg(theme::veil(th.danger, 0.10))
        .border_1()
        .border_color(theme::veil(th.danger, 0.35))
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(
            svg()
                .path(glyphs::X_CIRCLE)
                .size(px(14.0))
                .flex_shrink_0()
                .text_color(th.danger),
        )
        .child(
            div()
                .id("speed-failure-message")
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_size(px(th.font_size - 2.0))
                .line_height(px((th.font_size - 2.0) * theme::LABEL_LINE_HEIGHT))
                .text_color(th.text)
                .tooltip(controls::tooltip(SharedString::from(message.to_owned())))
                .child(middle_elided(message.to_owned())),
        )
}

fn fallback_notice(th: &Theme) -> Div {
    const FALLBACK_TEXT: &str = "Using Cloudflare because the Ookla CLI was unavailable.";
    div()
        .flex_shrink_0()
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(th.chip_radius()))
        .bg(th.control_fill)
        .border_1()
        .border_color(th.border)
        .text_size(px(th.font_size - 2.0))
        .line_height(px((th.font_size - 2.0) * theme::LABEL_LINE_HEIGHT))
        .text_color(th.text_muted)
        .overflow_hidden()
        .child(middle_elided(FALLBACK_TEXT))
}

fn hero_pair(view: &Dashboard, th: &Theme) -> Div {
    let reading = &view.reading;
    let download_active = matches!(view.status, Status::Measuring(Phase::Download, _));
    let upload_active = matches!(view.status, Status::Measuring(Phase::Upload, _));
    div()
        .flex_shrink_0()
        .w_full()
        .flex()
        .gap(px(CARD_GAP))
        .child(speed_card(
            "Download",
            glyphs::ARROW_DOWN,
            reading.download_bytes_per_second,
            &view.download,
            th.success,
            download_active,
            th,
        ))
        .child(speed_card(
            "Upload",
            glyphs::ARROW_UP,
            reading.upload_bytes_per_second,
            &view.upload,
            th.accent,
            upload_active,
            th,
        ))
}

fn speed_card(
    label: &'static str,
    glyph: &'static str,
    bytes_per_second: Option<f64>,
    samples: &VecDeque<(Instant, f64)>,
    color: Rgba,
    active: bool,
    th: &Theme,
) -> Div {
    let (value, unit) = speed::display_rate_parts(bytes_per_second);
    let has_value = bytes_per_second.is_some();
    let border = if active {
        theme::veil(color, ACTIVE_BORDER_ALPHA)
    } else {
        th.border
    };
    div()
        .flex_1()
        .min_w_0()
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(th.control_radius()))
        .bg(th.control_fill)
        .border_1()
        .border_color(border)
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            svg()
                                .path(glyph)
                                .size(px(13.0))
                                .flex_shrink_0()
                                .text_color(color),
                        )
                        .child(
                            div()
                                .text_size(px(th.font_size - 2.0))
                                .line_height(px((th.font_size - 2.0) * theme::LABEL_LINE_HEIGHT))
                                .text_color(if active { th.text } else { th.text_secondary })
                                .whitespace_nowrap()
                                .child(label),
                        ),
                )
                .when(active, |el| {
                    el.child(
                        div()
                            .size(px(LIVE_DOT))
                            .flex_shrink_0()
                            .rounded_full()
                            .bg(color),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(5.0))
                .min_w_0()
                .overflow_hidden()
                .child(
                    div()
                        .font_family(th.mono_family.clone())
                        .text_size(px(th.font_size * 1.65))
                        .line_height(px(th.font_size * 1.85))
                        .text_color(if has_value { th.text } else { th.text_muted })
                        .whitespace_nowrap()
                        .child(value),
                )
                .child(
                    div()
                        .font_family(th.mono_family.clone())
                        .text_size(px(th.font_size - 2.0))
                        .line_height(px((th.font_size - 2.0) * theme::LABEL_LINE_HEIGHT))
                        .text_color(th.text_muted)
                        .whitespace_nowrap()
                        .child(unit),
                ),
        )
        .child(sparkline(samples, color, active, th))
}

fn sparkline(
    samples: &VecDeque<(Instant, f64)>,
    color: Rgba,
    active: bool,
    th: &Theme,
) -> impl IntoElement {
    let samples = samples.clone();
    let line = theme::hsla_of(color);
    let fill = theme::hsla_of(theme::veil(color, SPARKLINE_FILL_ALPHA));
    let baseline = theme::hsla_of(th.border);
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let bottom_y = bounds.bottom() - px(1.0);
            let mut track = PathBuilder::stroke(px(1.0));
            track.move_to(point(bounds.left(), bottom_y));
            track.line_to(point(bounds.right(), bottom_y));
            if let Ok(path) = track.build() {
                window.paint_path(path, baseline);
            }
            let (Some(&(first, first_val)), Some(&(last, _))) = (samples.front(), samples.back())
            else {
                return;
            };
            let span = last.duration_since(first).as_secs_f32();
            let top_pad = px(3.0);
            let usable_h = (bounds.size.height - px(5.0)).max(px(1.0));
            let usable_w = (bounds.size.width - px(4.0)).max(px(1.0));

            let points: Vec<_> = if span == 0.0 {
                if first_val <= 0.0 {
                    return;
                }
                let y = bounds.origin.y + top_pad + usable_h * 0.45;
                vec![
                    point(bounds.left() + px(2.0), y),
                    point(bounds.right() - px(2.0), y),
                ]
            } else {
                let max = samples.iter().map(|(_, value)| *value).fold(1.0, f64::max);
                samples
                    .iter()
                    .map(|(time, value)| {
                        let x = time.duration_since(first).as_secs_f32() / span;
                        let y = (*value / max).clamp(0.0, 1.0) as f32;
                        point(
                            bounds.origin.x + px(2.0) + usable_w * x,
                            bounds.origin.y + top_pad + usable_h * (1.0 - y),
                        )
                    })
                    .collect()
            };

            if let (Some(&start), Some(&end)) = (points.first(), points.last()) {
                let mut area = PathBuilder::fill();
                area.move_to(point(start.x, bottom_y));
                for &p in &points {
                    area.line_to(p);
                }
                area.line_to(point(end.x, bottom_y));
                area.close();
                if let Ok(path) = area.build() {
                    window.paint_path(path, fill);
                }

                let mut stroke = PathBuilder::stroke(px(1.5));
                stroke.move_to(start);
                for &p in &points[1..] {
                    stroke.line_to(p);
                }
                if let Ok(path) = stroke.build() {
                    window.paint_path(path, line);
                }

                if active {
                    let dot = px(4.0);
                    let mut quad = PaintQuad::new(Bounds::new(
                        point(end.x - dot / 2.0, end.y - dot / 2.0),
                        size(dot, dot),
                    ))
                    .background(line);
                    quad.corner_radii = gpui::Corners::all(dot / 2.0);
                    window.paint_quad(quad);
                }
            }
        },
    )
    .w_full()
    .h(px(SPARKLINE_H))
}

fn latency_strip(view: &Dashboard, th: &Theme) -> Div {
    let reading = &view.reading;
    let ping_active = matches!(view.status, Status::Measuring(Phase::Ping, _));
    div()
        .flex_shrink_0()
        .w_full()
        .flex()
        .gap(px(STAT_GAP))
        .child(stat_tile(
            "Ping",
            speed::display_ms(reading.ping_ms),
            reading.ping_ms.is_some(),
            ping_active,
            th,
        ))
        .child(stat_tile(
            "Jitter",
            speed::display_ms(reading.jitter_ms),
            reading.jitter_ms.is_some(),
            ping_active,
            th,
        ))
        .child(stat_tile(
            "Packet loss",
            speed::display_packet_loss(reading.packet_loss),
            reading.packet_loss.is_some(),
            false,
            th,
        ))
}

fn stat_tile(label: &'static str, value: String, known: bool, active: bool, th: &Theme) -> Div {
    let label_size = th.font_size - 2.5;
    let value_size = th.font_size - 0.5;
    div()
        .flex_1()
        .min_w_0()
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(th.chip_radius()))
        .bg(th.control_fill)
        .border_1()
        .border_color(if active {
            th.declared_ring()
        } else {
            th.border
        })
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .text_size(px(label_size))
                .line_height(px(label_size * theme::LABEL_LINE_HEIGHT))
                .text_color(th.text_muted)
                .whitespace_nowrap()
                .child(label),
        )
        .child(
            div()
                .font_family(th.mono_family.clone())
                .text_size(px(value_size))
                .line_height(px(value_size * theme::LABEL_LINE_HEIGHT))
                .text_color(if known { th.text } else { th.text_muted })
                .whitespace_nowrap()
                .child(value),
        )
}

fn details_card(view: &Dashboard, th: &Theme) -> impl IntoElement {
    let reading = &view.reading;
    let connection = &reading.connection;
    let result = view.result();
    let row_text = th.font_size - 2.0;
    let chip_text = th.font_size - 3.0;

    div()
        .id("speed-details")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(12.0))
        .py(px(9.0))
        .rounded(px(th.control_radius()))
        .bg(th.control_fill)
        .border_1()
        .border_color(th.border)
        .flex()
        .flex_col()
        .gap(px(5.0))
        .text_size(px(row_text))
        .line_height(px(row_text * theme::LABEL_LINE_HEIGHT))
        .children(ACTIVITIES.map(|(label, thresholds)| {
            let tags: Vec<_> = result
                .into_iter()
                .flat_map(|reading| speed::qualities(reading, thresholds))
                .collect();
            let value = if tags.is_empty() {
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(th.text_muted)
                    .whitespace_nowrap()
                    .child(if result.is_some() {
                        "Not enough bandwidth"
                    } else {
                        speed::DASH
                    })
            } else {
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .children(tags.into_iter().map(|tag| {
                        th.declared(div())
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(th.chip_radius()))
                            .text_size(px(chip_text))
                            .line_height(px(chip_text * theme::LABEL_LINE_HEIGHT))
                            .text_color(th.accent)
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .child(tag)
                    }))
            };
            detail_row(label, value, th)
        }))
        .child(
            div()
                .h(px(1.0))
                .flex_shrink_0()
                .my(px(3.0))
                .bg(th.divider()),
        )
        .child(connection_row(
            "speed-isp",
            "ISP",
            connection.isp.as_deref(),
            th,
        ))
        .child(connection_row(
            "speed-server",
            "Server",
            connection.server_display().as_deref(),
            th,
        ))
        .child(connection_row(
            "speed-external-ip",
            "External IP",
            connection.external_ip.as_deref(),
            th,
        ))
}

fn connection_row(id: &'static str, label: &'static str, raw: Option<&str>, th: &Theme) -> Div {
    let known = speed::display_known(raw);
    let text = known.unwrap_or(speed::DASH).to_owned();
    let tooltip_text = known.map(|s| SharedString::from(s.to_owned()));
    let value = div()
        .id(id)
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .text_color(if known.is_some() {
            th.text
        } else {
            th.text_muted
        })
        .when_some(tooltip_text, |el, full| el.tooltip(controls::tooltip(full)))
        .child(middle_elided(text));
    detail_row(label, value, th)
}

fn detail_row(label: &'static str, value: impl IntoElement, th: &Theme) -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .w(px(DETAIL_LABEL_W))
                .flex_shrink_0()
                .text_color(th.text_secondary)
                .whitespace_nowrap()
                .child(label),
        )
        .child(value)
}
