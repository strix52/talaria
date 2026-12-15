use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    App, Bounds, CaretPosition, ClipboardItem, ContentMask, Element, ElementInputHandler, Entity,
    GlobalElementId, InspectorElementId, IntoElement, LayoutId, MouseButton, PaintQuad, Pixels,
    Point, ShapedText, TextAlign, TextBoundary, TextDirection, TextRun, UnderlineStyle, Window,
    div, point, prelude::*, px, size,
};

use crate::search::SearchInput;
use crate::theme;

use super::storage;

#[derive(Default)]
struct Viewport {
    layout: RefCell<Option<Geometry>>,
    scroll: Cell<Pixels>,
    affinity: Cell<Option<CaretPosition>>,
    column: Cell<Option<Pixels>>,
    dragging: Cell<bool>,
}

struct Geometry {
    text: Rc<ShapedText>,
    bounds: Bounds<Pixels>,
    origin: Point<Pixels>,
    line_height: Pixels,
    cursor: usize,
}

impl Geometry {
    fn index_at(&self, point: Point<Pixels>) -> CaretPosition {
        self.text
            .closest_caret_for_pixel_point(point - self.origin, self.line_height)
            .unwrap_or_else(|edge| edge)
    }
}

pub struct Editor {
    pub input: Entity<SearchInput>,
    viewport: Rc<Viewport>,
}

impl Editor {
    pub fn new(input: Entity<SearchInput>) -> Self {
        Self {
            input,
            viewport: Rc::default(),
        }
    }

    pub fn reset(&mut self, text: &str, cx: &mut App) {
        self.viewport = Rc::default();
        self.input.update(cx, |input, cx| {
            input.set_text(text, cx);
            input.home(false, cx);
        });
    }

    pub fn key(&self, ks: &gpui::Keystroke, cx: &mut App) -> bool {
        let ctrl = ks.modifiers.control;
        let shift = ks.modifiers.shift;
        if ks.modifiers.alt || ks.modifiers.platform || self.input.read(cx).marked_range().is_some()
        {
            return false;
        }
        let key = ks.key.as_str();
        let direction = match key {
            "up" | "pageup" => Some(TextDirection::Up),
            "down" | "pagedown" => Some(TextDirection::Down),
            "home" if !ctrl => Some(TextDirection::Start),
            "end" if !ctrl => Some(TextDirection::End),
            _ => None,
        };
        if let Some(direction) = direction {
            self.move_visual(direction, matches!(key, "pageup" | "pagedown"), shift, cx);
            return true;
        }
        self.viewport.column.set(None);
        self.viewport.affinity.set(None);
        self.input.update(cx, |input, cx| {
            match key {
                "enter" if !ctrl => input.insert("\n", cx),
                "backspace" if ctrl => input.delete_word_back(cx),
                "backspace" => input.backspace(cx),
                "delete" if !ctrl => input.delete(cx),
                "left" if ctrl => input.word_left(shift, cx),
                "right" if ctrl => input.word_right(shift, cx),
                "left" => input.left(shift, cx),
                "right" => input.right(shift, cx),
                "home" => input.home(shift, cx),
                "end" => input.end(shift, cx),
                "a" if ctrl => input.select_all(cx),
                "c" | "x" if ctrl => {
                    if let Some(text) = input.selected_text() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        if key == "x" {
                            input.delete(cx);
                        }
                    }
                }
                "v" if ctrl => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        input.insert(&storage::normalize(&text), cx);
                    }
                }
                _ => return false,
            }
            true
        })
    }

    fn move_visual(&self, direction: TextDirection, page: bool, select: bool, cx: &mut App) {
        let layout = self.viewport.layout.borrow();
        let Some(layout) = layout.as_ref() else {
            return;
        };
        let cursor = self.input.read(cx).cursor();
        let mut caret = self
            .viewport
            .affinity
            .get()
            .filter(|caret| caret.index == cursor)
            .unwrap_or_else(|| CaretPosition::attached_to_next_cluster(cursor));
        let mut column = self.viewport.column.get();
        let lines = if page {
            ((layout.bounds.size.height / layout.line_height).floor() as usize)
                .saturating_sub(1)
                .max(1)
        } else {
            1
        };
        for _ in 0..lines {
            let movement = layout.text.caret_movement(
                caret,
                direction.with_boundary(TextBoundary::VisualLine),
                column,
            );
            caret = movement.result;
            column = movement.vertical_navigation_x;
        }
        self.viewport.affinity.set(Some(caret));
        self.viewport.column.set(column);
        self.input
            .update(cx, |input, cx| input.move_to(caret.index, select, cx));
    }

    pub fn render(&self, th: &theme::Theme) -> impl IntoElement {
        let field = Field {
            input: self.input.clone(),
            viewport: self.viewport.clone(),
        };
        let down = field.clone();
        let drag = field.clone();
        let up = field.clone();
        let up_outside = field.clone();
        let wheel = field.clone();
        div()
            .id("note-editor")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .p(px(8.0))
            .rounded(px(th.bar_radius()))
            .bg(th.control_fill)
            .cursor_text()
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                let focus = down.input.read(cx).focus_handle.clone();
                window.focus(&focus, cx);
                down.viewport.dragging.set(true);
                down.place(event.position, event.modifiers.shift, cx);
            })
            .on_mouse_move(move |event, _, cx| {
                if event.dragging() && drag.viewport.dragging.get() {
                    drag.place(event.position, true, cx);
                }
            })
            .on_mouse_up(MouseButton::Left, move |_, _, _| {
                up.viewport.dragging.set(false)
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, _| {
                up_outside.viewport.dragging.set(false)
            })
            .on_scroll_wheel(move |event, _, cx| {
                let layout = wheel.viewport.layout.borrow();
                if let Some(layout) = layout.as_ref() {
                    let scroll =
                        wheel.viewport.scroll.get() - event.delta.pixel_delta(layout.line_height).y;
                    wheel.viewport.scroll.set(scroll);
                    wheel.input.update(cx, |_, cx| cx.notify());
                    cx.stop_propagation();
                }
            })
            .child(field)
    }
}

#[derive(Clone)]
struct Field {
    input: Entity<SearchInput>,
    viewport: Rc<Viewport>,
}

impl Field {
    fn place(&self, position: Point<Pixels>, select: bool, cx: &mut App) {
        let layout = self.viewport.layout.borrow();
        if let Some(layout) = layout.as_ref() {
            let caret = layout.index_at(position);
            self.viewport.affinity.set(Some(caret));
            self.viewport.column.set(None);
            self.input
                .update(cx, |input, cx| input.move_to(caret.index, select, cx));
        }
    }
}

struct Prepaint {
    text: Rc<ShapedText>,
    origin: Point<Pixels>,
    line_height: Pixels,
    caret: Bounds<Pixels>,
    selection: Vec<Bounds<Pixels>>,
    show_caret: bool,
}

impl IntoElement for Field {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Field {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.flex_grow = 1.0;
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepaint {
        let th = theme::get();
        let input = self.input.read(cx);
        let style = window.text_style();
        let line_height = window.line_height();
        let cursor = input.cursor();
        let selection = input.selection();
        let focus = input.focus_handle.is_focused(window);
        let mut runs = Vec::new();
        let run = |len, underline| TextRun {
            len,
            font: style.font(),
            color: style.color,
            background_color: None,
            underline,
            strikethrough: None,
            letter_spacing: None,
        };
        if let Some(marked) = input.marked_range() {
            let underline = UnderlineStyle {
                thickness: px(1.0),
                color: Some(theme::hsla_of(th.accent)),
                wavy: false,
            };
            runs.extend(
                [
                    run(marked.start, None),
                    run(marked.len(), Some(underline)),
                    run(input.text().len() - marked.end, None),
                ]
                .into_iter()
                .filter(|run| run.len > 0),
            );
        } else {
            runs.push(run(input.text().len(), None));
        }
        let text = Rc::new(
            window
                .text_system()
                .shape_text(
                    gpui::SharedString::new(input.text()),
                    style.font_size.to_pixels(window.rem_size()),
                    &runs,
                    Some((bounds.size.width - px(2.0)).max(px(1.0))),
                    None,
                )
                .expect("gpui text shaping"),
        );
        let prior = self.viewport.layout.borrow();
        let changed = prior
            .as_ref()
            .is_none_or(|prior| prior.text.text != text.text);
        if changed {
            self.viewport.affinity.set(None);
            self.viewport.column.set(None);
        }
        let affinity = self
            .viewport
            .affinity
            .get()
            .filter(|caret| caret.index == cursor)
            .unwrap_or_else(|| CaretPosition::attached_to_next_cluster(cursor));
        let at = text
            .visual_position_for_caret(affinity, line_height)
            .unwrap_or_default();
        let max_scroll = (text.size(line_height).height - bounds.size.height).max(px(0.0));
        let mut scroll = self.viewport.scroll.get();
        if changed
            || prior
                .as_ref()
                .is_none_or(|prior| prior.cursor != cursor || prior.bounds.size != bounds.size)
        {
            scroll = scroll
                .min(at.y)
                .max(at.y + line_height - bounds.size.height);
        }
        scroll = scroll.clamp(px(0.0), max_scroll);
        self.viewport.scroll.set(scroll);
        let origin = bounds.origin - point(px(0.0), scroll);
        let selection = selection.map_or_else(Vec::new, |range| {
            text.selection_bounds(range, line_height)
                .into_iter()
                .map(|mut rect| {
                    rect.origin += origin;
                    rect
                })
                .collect()
        });
        let caret = Bounds::new(origin + at, size(px(theme::CARET_WIDTH), line_height));
        drop(prior);
        self.viewport.layout.replace(Some(Geometry {
            text: text.clone(),
            origin,
            bounds,
            line_height,
            cursor,
        }));
        let show_caret = self
            .input
            .update(cx, |input, cx| input.paint_caret(caret, focus, cx));
        Prepaint {
            text,
            origin,
            line_height,
            caret,
            selection,
            show_caret,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut Prepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let th = theme::get();
        let focus = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        window.with_content_mask(
            Some(ContentMask {
                bounds,
                fade_out: Default::default(),
            }),
            |window| {
                for rect in &prepaint.selection {
                    window.paint_quad(
                        PaintQuad::new(*rect).background(theme::hsla_of(th.selection_fill)),
                    );
                }
                prepaint
                    .text
                    .paint(
                        prepaint.origin,
                        prepaint.line_height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    )
                    .ok();
                if prepaint.show_caret {
                    window.paint_quad(
                        PaintQuad::new(prepaint.caret).background(theme::hsla_of(th.accent)),
                    );
                }
            },
        );
    }
}
