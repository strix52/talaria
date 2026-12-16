//! The confirm bar: one question over the bottom edge, answered with Y or N,
//! Escape, the two buttons, or Enter on the focused one (arrows and Tab move
//! the focus). While it is up it owns the keys, over any screen. Every
//! question Talaria asks goes through it: power commands, emptying the trash,
//! hiding an app, a fresh config, deleting a note, and the Ctrl+K actions
//! and connector plans that ask first. Focus starts on No.

use gpui::{Animation, AnimationExt, Context, div, prelude::*, px, svg};

use crate::launcher::Launcher;
use crate::motion;
use crate::theme::{self, Theme};

const PADDING_X: f32 = 14.0;
const PADDING_Y: f32 = 10.0;
const GAP: f32 = 14.0;
const ICON: f32 = 26.0;
const BUTTON_GAP: f32 = 6.0;
const BUTTON_PADDING_X: f32 = 16.0;
const BUTTON_PADDING_Y: f32 = 6.0;
/// The focus ring round the button Enter presses.
const RING: f32 = 1.5;
pub const YES_LABEL: &str = "Y / Yes";
pub const NO_LABEL: &str = "N / No";
/// The question when an action asks for one without wording it.
pub const CONFIRM_FALLBACK: &str = "Confirm?";

/// What runs on yes; the bar is gone by then.
pub type OnYes = Box<dyn FnOnce(&mut Launcher, &mut Context<Launcher>)>;

pub struct Confirm {
    pub title: String,
    pub detail: String,
    pub glyph: Option<&'static str>,
    pub on_yes: Option<OnYes>,
}

impl Confirm {
    /// The bar as a card at the bottom of the window, rising in; `seq`
    /// keys the entrance to this asking.
    pub fn render(
        &self,
        seq: u64,
        yes_focused: bool,
        th: &Theme,
        cx: &mut Context<Launcher>,
    ) -> impl IntoElement {
        let button = |id: &'static str, label: &'static str, yes: bool| {
            let focused = yes == yes_focused;
            div()
                .id(id)
                .px(px(BUTTON_PADDING_X))
                .py(px(BUTTON_PADDING_Y))
                .rounded(px(th.chip_radius()))
                .text_size(px(th.font_size - 1.0))
                .cursor_pointer()
                .border(px(RING))
                .text_color(if yes { th.danger } else { th.text })
                .map(|el| {
                    if focused {
                        el.bg(th.selection_fill).border_color(th.accent)
                    } else {
                        el.bg(th.control_fill)
                            .border_color(gpui::transparent_black())
                    }
                })
                .hover(|s| s.bg(th.selection_fill))
                .on_click(cx.listener(move |this, _, _, cx| this.settle_confirm(yes, cx)))
                .child(label)
        };
        div()
            .absolute()
            .left(px(theme::CONTENT_PADDING))
            .right(px(theme::CONTENT_PADDING))
            .bottom(px(theme::CONTENT_PADDING))
            .px(px(PADDING_X))
            .py(px(PADDING_Y))
            .rounded(px(th.control_radius()))
            // Solid: the bar sits over the footer, which must not show through.
            .bg(theme::over(th.card_face(), opaque(th.tint)))
            .border(px(th.border_thickness))
            .border_color(th.border)
            .shadow(th.card_shadow())
            .flex()
            .items_center()
            .gap(px(GAP))
            .when_some(self.glyph, |el, glyph| {
                el.child(svg().path(glyph).size(px(ICON)).text_color(th.danger))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().child(self.title.clone()))
                    .when(!self.detail.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(th.font_size - 2.0))
                                .text_color(th.text_muted)
                                .child(self.detail.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .gap(px(BUTTON_GAP))
                    .child(button("confirm-yes", YES_LABEL, true))
                    .child(button("confirm-no", NO_LABEL, false)),
            )
            .with_animation(
                ("confirm-in", seq),
                Animation::new(motion::dur(motion::CONFIRM_MS)),
                |bar, t| {
                    let t = motion::curve(t);
                    bar.opacity(t).bottom(px(motion::rise(
                        theme::CONTENT_PADDING,
                        -motion::CONFIRM_RISE,
                        t,
                    )))
                },
            )
    }
}

/// The colour at full alpha.
fn opaque(color: gpui::Rgba) -> gpui::Rgba {
    gpui::Rgba {
        alpha: 1.0,
        ..color
    }
}
