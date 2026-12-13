use std::sync::Arc;

use gpui::{
    fill, point, px, quad, relative, size, App, BorderStyle, Bounds, ContentMask, DispatchPhase,
    Element, ElementId, ElementInputHandler, Entity, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, ScrollEvent, ShapedLine, SharedString, Style, TextAlign, TextRun, Window,
};

use crate::{
    caret::{pulse_alpha, CaretFrame, Glide, SmoothCaret},
    editor::Editor,
    layout::{BlockLayout, DocumentLayout, Marker, CODE_PAD_X, QUOTE_BAR},
    motion::Drag,
    style::EditorStyle,
};

/// Paints an [`Editor`]'s document: only the laid-out window, scrolled.
pub(crate) struct EditorElement {
    editor: Entity<Editor>,
}

impl EditorElement {
    pub(crate) fn new(editor: Entity<Editor>) -> Self {
        Self { editor }
    }
}

/// A shaped glyph run and where to paint it.
type Label = (Point<Pixels>, ShapedLine, Pixels);

/// A collaborator's selection, caret and name label (document.css:310).
struct RemotePaint {
    color: Hsla,
    rects: Vec<Bounds<Pixels>>,
    caret: Bounds<Pixels>,
    label: Option<(Bounds<Pixels>, ShapedLine)>,
}

pub(crate) struct Prepaint {
    layout: Arc<DocumentLayout>,
    selection: Vec<Bounds<Pixels>>,
    /// Search match rows on screen, with their fill.
    search: Vec<(Bounds<Pixels>, Hsla)>,
    /// IME composition rows, underlined.
    marked: Vec<Bounds<Pixels>>,
    /// The caret's frame and opacity.
    caret: Option<(CaretFrame, f32)>,
    remote: Vec<RemotePaint>,
    scroll_top: Pixels,
    markers: Vec<Label>,
    checks: Vec<Label>,
    hitbox: Hitbox,
    style: EditorStyle,
}

fn shape(
    window: &Window,
    text: &str,
    family: SharedString,
    size: Pixels,
    color: Hsla,
) -> ShapedLine {
    let run = TextRun {
        len: text.len(),
        font: gpui::font(family),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(SharedString::from(text.to_owned()), size, &[run], None)
}

/// document.css:224 markers use the muted color; nested bullets alternate
/// disc, circle and square like the browser default.
fn marker_text(marker: &Marker) -> Option<String> {
    match marker {
        Marker::Bullet(level) => Some(["•", "◦", "▪"][usize::from(*level) % 3].to_owned()),
        Marker::Number(n) => Some(format!("{n}.")),
        _ => None,
    }
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let text_system = window.text_system().clone();
        let focused = self.editor.read(cx).focus_handle.is_focused(window);
        let viewport = bounds.size.height;
        let smooth = !cx.reduce_motion() && cx.try_global::<SmoothCaret>().is_none_or(|s| s.0);
        let now = std::time::Instant::now();
        let mut animating = false;
        let (layout, scroll_top, style, selection, marked, caret) =
            self.editor.update(cx, |editor, _| {
                let requested = editor.scroll.take_request();
                let top = editor.layout_state.scroll_top();
                let wheel = editor.wheel.as_mut().and_then(|wheel| {
                    if requested.is_some() || editor.autoscroll || editor.pending_reveal.is_some() {
                        wheel.cancel();
                        return None;
                    }
                    wheel.step(top, window)
                });
                if let Some(top) = requested.or(wheel) {
                    editor.layout_state.scroll_to(top, viewport);
                }
                let lay_out = |editor: &mut Editor| {
                    Arc::new(editor.layout_state.layout(
                        &editor.doc,
                        &editor.view_style(),
                        bounds.size.width,
                        viewport,
                        &text_system,
                    ))
                };
                let mut layout = lay_out(editor);
                let current = editor.selection();
                if std::mem::take(&mut editor.autoscroll) {
                    if !layout.contains(current.head) {
                        // A far jump: bring its line in, then lay out there.
                        let line = editor.doc.line_of(current.head);
                        editor.layout_state.scroll_to_line(line);
                        layout = lay_out(editor);
                    }
                    let caret = layout.caret_bounds(current.head);
                    let top = editor.layout_state.scroll_top();
                    let margin = caret.size.height;
                    if caret.top() - margin < top {
                        editor
                            .layout_state
                            .scroll_to(caret.top() - margin, viewport);
                    } else if caret.bottom() + margin > top + viewport {
                        editor
                            .layout_state
                            .scroll_to(caret.bottom() + margin - viewport, viewport);
                    }
                }
                if let Some(at) = editor.pending_reveal.take() {
                    if !layout.contains(at) {
                        let line = editor.doc.line_of(at);
                        editor.layout_state.scroll_to_line(line);
                        layout = lay_out(editor);
                    }
                    let target = layout.caret_bounds(at);
                    let top = editor.layout_state.scroll_top();
                    if target.top() < top || target.bottom() > top + viewport {
                        let centred = target.top() - (viewport - target.size.height) / 2.;
                        editor.layout_state.scroll_to(centred, viewport);
                        layout = lay_out(editor);
                    }
                }
                editor.last_layout = layout.clone();
                editor.last_bounds = Some(bounds);
                editor.scroll.publish(
                    bounds,
                    editor.layout_state.scroll_top(),
                    editor.layout_state.content_height(),
                );
                let selection = layout.selection_rects(current.range());
                let marked = editor
                    .marked_range()
                    .map(|range| layout.selection_rects(range))
                    .unwrap_or_default();
                let caret = if focused {
                    let target = layout.caret_bar(current.head);
                    // A drag selection keeps the caret on the pointer.
                    let frame = if smooth && matches!(editor.drag, Drag::None) {
                        editor
                            .caret_glide
                            .get_or_insert_with(|| Glide::at(target))
                            .step(target, now)
                    } else {
                        editor.caret_glide = Some(Glide::at(target));
                        CaretFrame {
                            bar: target,
                            moving: false,
                        }
                    };
                    let alpha = if smooth {
                        let idle = now.saturating_duration_since(editor.last_activity);
                        // Pulsing needs every frame; while held lit, the
                        // blink timer wakes the editor to start it.
                        animating |= idle >= crate::caret::HOLD;
                        pulse_alpha(idle)
                    } else {
                        f32::from(u8::from(editor.caret_visible))
                    };
                    animating |= frame.moving;
                    Some((frame, alpha))
                } else {
                    // The next focus starts where the caret is, not where it was.
                    editor.caret_glide = None;
                    None
                };
                (
                    layout,
                    editor.layout_state.scroll_top(),
                    editor.view_style(),
                    selection,
                    marked,
                    caret,
                )
            });

        let muted = style.muted.opacity(style.text_opacity);
        let mut markers = Vec::new();
        let mut checks = Vec::new();
        // Paint the hint without inserting it into the document or its selection.
        if let [block] = layout.blocks.as_slice() {
            let editor = self.editor.read(cx);
            if editor.mode() == crate::EditorMode::Rich
                && block.block.start == block.block.end
                && editor.doc().line_count() == 1
                && block.block.attrs == veil_doc::BlockAttrs::default()
            {
                let hint = shape(
                    window,
                    "Start writing\u{2026}",
                    style.font_family.clone(),
                    block.font_size,
                    muted,
                );
                markers.push((block.text_origin, hint, block.line_height));
            }
        }
        for block in &layout.blocks {
            let Some(area) = block.marker_bounds else {
                continue;
            };
            if let Some(text) = marker_text(&block.marker) {
                let line = shape(
                    window,
                    &text,
                    style.font_family.clone(),
                    block.font_size,
                    muted,
                );
                // Right-aligned against the text, like an outside list marker.
                let x = area.right() - line.width() - px(6.);
                markers.push((point(x, area.top()), line, block.line_height));
            }
            if block.marker == Marker::Checkbox(true) {
                let line = shape(
                    window,
                    "✓",
                    style.font_family.clone(),
                    area.size.height * 0.8,
                    gpui::white(),
                );
                let x = area.left() + (area.size.width - line.width()) / 2.;
                checks.push((point(x, area.top()), line, area.size.height));
            }
        }
        let cursors = self.editor.update(cx, |editor, _| {
            let cursors = editor.remote_to_paint();
            editor
                .remote_glides
                .retain(|peer, _| cursors.iter().any(|c| c.peer_id == *peer));
            cursors
                .into_iter()
                .map(|cursor| {
                    let target = layout.caret_bar(cursor.head);
                    let caret = if smooth {
                        let frame = editor
                            .remote_glides
                            .entry(cursor.peer_id)
                            .or_insert_with(|| Glide::at(target))
                            .step(target, now);
                        animating |= frame.moving;
                        frame.bar
                    } else {
                        target
                    };
                    (cursor, caret)
                })
                .collect::<Vec<_>>()
        });
        if animating {
            window.request_animation_frame();
        }
        let remote = cursors
            .into_iter()
            .map(|(cursor, caret)| {
                let label = cursor.label.then(|| {
                    let line = shape(
                        window,
                        &cursor.name,
                        style.font_family.clone(),
                        px(11.),
                        gpui::white(),
                    );
                    // 6 px side padding, 16 px line, 2 px above the caret,
                    // at most 160 px wide.
                    let width = (line.width() + px(12.)).min(px(160.));
                    let top = (caret.top() - px(18.)).max(px(0.));
                    let left = caret.left() - px(2.);
                    (Bounds::new(point(left, top), size(width, px(16.))), line)
                });
                RemotePaint {
                    color: cursor.color,
                    rects: layout.selection_rects(cursor.range),
                    caret,
                    label,
                }
            })
            .collect();
        let search = self.editor.update(cx, |editor, cx| {
            let rects = search_rects(&editor.search_highlights(), &layout);
            search_paint(editor, rects, scroll_top, viewport, &style, window, cx)
        });
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        Prepaint {
            layout,
            selection,
            search,
            marked,
            caret,
            remote,
            scroll_top,
            markers,
            checks,
            hitbox,
            style,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let editor = self.editor.clone();
        let hitbox = prepaint.hitbox.clone();
        let line_height = prepaint.style.line_height_for(prepaint.style.font_size);
        let viewport = bounds.size.height;
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            // Not `is_hovered`: that is false after typing, which left the
            // wheel dead until the mouse moved.
            if phase == DispatchPhase::Bubble && hitbox.should_handle_scroll(window) {
                let dy = event.delta.pixel_delta(line_height).y;
                editor.update(cx, |editor, cx| {
                    let top = editor.layout_state.scroll_top();
                    let max_top = editor.layout_state.content_height() - viewport;
                    let handled = editor
                        .wheel
                        .as_mut()
                        .is_some_and(|wheel| wheel.wheel(event, line_height, top, max_top, cx));
                    if !handled {
                        editor.layout_state.scroll_to(top - dy, viewport);
                    }
                    cx.notify();
                });
            }
        });

        let focus_handle = self.editor.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );
        let down = self.editor.clone();
        let hitbox = prepaint.hitbox.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble
                && event.button == MouseButton::Left
                && hitbox.is_hovered(window)
            {
                down.update(cx, |editor, cx| {
                    editor.mouse_down(
                        event.position,
                        event.click_count,
                        event.modifiers.shift,
                        window,
                        cx,
                    )
                });
            }
        });
        let context = self.editor.clone();
        let hitbox = prepaint.hitbox.clone();
        // Before the context menu around the editor opens (it listens
        // outside, so later in the bubble phase); the press goes on to it.
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble
                && event.button == MouseButton::Right
                && hitbox.is_hovered(window)
            {
                context.update(cx, |editor, cx| {
                    editor.context_click(event.position, window, cx)
                });
            }
        });
        let drag = self.editor.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble && event.pressed_button == Some(MouseButton::Left) {
                drag.update(cx, |editor, cx| {
                    editor.mouse_drag(event.position, window, cx)
                });
            }
        });
        let up = self.editor.clone();
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble {
                up.update(cx, |editor, _| editor.mouse_up());
            }
        });

        let origin = bounds.origin - point(px(0.), prepaint.scroll_top);
        let at = |p: Point<Pixels>| p + origin;
        let style = &prepaint.style;
        let layout = &prepaint.layout;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            paint_groups(layout, style, &at, window);
            for (rect, color) in &prepaint.search {
                window.paint_quad(fill(Bounds::new(at(rect.origin), rect.size), *color));
            }
            for cursor in &prepaint.remote {
                // index.tsx selectionRender: 22 % of the collaborator's color.
                for rect in &cursor.rects {
                    let color = cursor.color.opacity(0.22);
                    window.paint_quad(fill(Bounds::new(at(rect.origin), rect.size), color));
                }
            }
            for rect in &prepaint.selection {
                window.paint_quad(fill(
                    Bounds::new(at(rect.origin), rect.size),
                    style.selection,
                ));
            }
            for (point, line, height) in &prepaint.markers {
                let _ = line.paint(at(*point), *height, TextAlign::Left, None, window, cx);
            }
            for block in &layout.blocks {
                paint_block_decoration(block, style, &at, window);
            }
            for (point, line, height) in &prepaint.checks {
                let _ = line.paint(at(*point), *height, TextAlign::Left, None, window, cx);
            }
            for block in &layout.blocks {
                for (k, line) in block.lines.iter().enumerate() {
                    let top = at(point(block.text_origin.x, block.segment_top(k)));
                    let lh = block.line_height;
                    let _ = line.paint_background(top, lh, TextAlign::Left, None, window, cx);
                    let _ = line.paint(top, lh, TextAlign::Left, None, window, cx);
                }
            }
            for cursor in &prepaint.remote {
                window.paint_quad(fill(
                    Bounds::new(at(cursor.caret.origin), cursor.caret.size),
                    cursor.color,
                ));
                if let Some((bounds, line)) = &cursor.label {
                    let bounds = Bounds::new(at(bounds.origin), bounds.size);
                    window.paint_quad(fill(bounds, cursor.color).corner_radii(gpui::Corners {
                        top_left: px(3.),
                        top_right: px(3.),
                        bottom_right: px(3.),
                        bottom_left: px(0.),
                    }));
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        let origin = bounds.origin + point(px(6.), px(0.));
                        let _ = line.paint(origin, px(16.), TextAlign::Left, None, window, cx);
                    });
                }
            }
            for rect in &prepaint.marked {
                let underline = Bounds::new(
                    at(point(rect.left(), rect.bottom() - px(2.))),
                    size(rect.size.width, px(1.)),
                );
                window.paint_quad(fill(underline, style.text));
            }
            if let Some((frame, alpha)) = &prepaint.caret {
                crate::paint_document_caret(
                    window,
                    Bounds::new(at(frame.bar.origin), frame.bar.size),
                    style.text,
                    *alpha,
                );
            }
        });
    }
}

/// How long the current match's highlight takes to glide or fade in.
const GLIDE: std::time::Duration = std::time::Duration::from_millis(150);

/// The fills for the search rects. While the current match changes, its
/// highlight glides from the old match's place when that was on screen, and
/// otherwise fades in; frames are requested only while it moves.
fn search_paint(
    editor: &mut Editor,
    rects: Vec<(Bounds<Pixels>, bool)>,
    scroll_top: Pixels,
    viewport: Pixels,
    style: &EditorStyle,
    window: &mut Window,
    cx: &App,
) -> Vec<(Bounds<Pixels>, Hsla)> {
    let target = rects.iter().find(|(_, current)| *current).map(|(r, _)| *r);
    let glide = editor
        .search_glide
        .filter(|_| !cx.reduce_motion() && target.is_some());
    let progress = glide.map(|g| (g.started.elapsed().as_secs_f32() / GLIDE.as_secs_f32()).min(1.));
    let mut paint: Vec<(Bounds<Pixels>, Hsla)> = Vec::with_capacity(rects.len() + 1);
    match (glide, progress, target) {
        (Some(glide), Some(t), Some(to)) if t < 1. => {
            window.request_animation_frame();
            let eased = 1. - (1. - t).powi(3);
            let visible =
                |r: &Bounds<Pixels>| r.bottom() > scroll_top && r.top() < scroll_top + viewport;
            match glide.from.filter(visible) {
                Some(from) => {
                    // The other matches stay plain; one rect travels.
                    paint.extend(rects.iter().map(|(r, _)| (*r, style.search_match)));
                    let lerp = |a: Pixels, b: Pixels| a + (b - a) * eased;
                    let moving = Bounds::from_corners(
                        point(lerp(from.left(), to.left()), lerp(from.top(), to.top())),
                        point(
                            lerp(from.right(), to.right()),
                            lerp(from.bottom(), to.bottom()),
                        ),
                    );
                    paint.push((moving, style.search_current));
                }
                None => {
                    let (low, high) = (style.search_match.a, style.search_current.a);
                    let current = Hsla {
                        a: low + (high - low) * eased,
                        ..style.search_current
                    };
                    paint.extend(rects.iter().map(|(r, is_current)| {
                        (
                            *r,
                            if *is_current {
                                current
                            } else {
                                style.search_match
                            },
                        )
                    }));
                }
            }
        }
        _ => {
            editor.search_glide = None;
            paint.extend(rects.iter().map(|(r, is_current)| {
                let color = if *is_current {
                    style.search_current
                } else {
                    style.search_match
                };
                (*r, color)
            }));
        }
    }
    editor.last_current_rect = target;
    paint
}

/// Rects of the search matches that fall in the laid-out blocks. The matches
/// are in document order, so only the visible slice is measured.
fn search_rects(
    (ranges, current): &(&[std::ops::Range<usize>], Option<usize>),
    layout: &DocumentLayout,
) -> Vec<(Bounds<Pixels>, bool)> {
    let (Some(first), Some(last)) = (layout.blocks.first(), layout.blocks.last()) else {
        return Vec::new();
    };
    let (low, high) = (first.block.start, last.block.end);
    let from = ranges.partition_point(|range| range.end < low);
    ranges[from..]
        .iter()
        .enumerate()
        .take_while(|(_, range)| range.start <= high)
        .flat_map(|(i, range)| {
            let is_current = *current == Some(from + i);
            layout
                .selection_rects(range.clone())
                .into_iter()
                .map(move |rect| (rect, is_current))
        })
        .collect()
}

/// Backgrounds of code groups and bars of quote runs, joined across the gaps
/// between consecutive blocks of the same group.
fn paint_groups(
    layout: &DocumentLayout,
    style: &EditorStyle,
    at: &impl Fn(Point<Pixels>) -> Point<Pixels>,
    window: &mut Window,
) {
    let mut code: Option<Bounds<Pixels>> = None;
    let mut quote: Option<Bounds<Pixels>> = None;
    for block in &layout.blocks {
        let bottom = block.origin_y + block.height;
        match (&mut code, block.code) {
            (Some(group), Some(edges)) if !edges.first => {
                group.size.height = bottom - group.top();
            }
            (group, Some(_)) => {
                if let Some(group) = group.take() {
                    paint_code(group, style, at, window);
                }
                let left = block.text_origin.x - px(CODE_PAD_X);
                let right = block.text_origin.x + block.wrap_width + px(CODE_PAD_X);
                code = Some(Bounds::from_corners(
                    point(left, block.origin_y),
                    point(right, bottom),
                ));
            }
            (group, None) => {
                if let Some(group) = group.take() {
                    paint_code(group, style, at, window);
                }
            }
        }
        match (&mut quote, block.block.attrs.quote) {
            (Some(bar), true) => bar.size.height = bottom - bar.top(),
            (_, true) => {
                quote = Some(Bounds::new(
                    point(style.padding.left, block.origin_y),
                    size(px(QUOTE_BAR), block.height),
                ));
            }
            (bar, false) => {
                if let Some(bar) = bar.take() {
                    paint_bar(bar, style, at, window);
                }
            }
        }
    }
    if let Some(group) = code {
        paint_code(group, style, at, window);
    }
    if let Some(bar) = quote {
        paint_bar(bar, style, at, window);
    }
}

fn paint_bar(
    bar: Bounds<Pixels>,
    style: &EditorStyle,
    at: &impl Fn(Point<Pixels>) -> Point<Pixels>,
    window: &mut Window,
) {
    window.paint_quad(fill(Bounds::new(at(bar.origin), bar.size), style.quote_bar));
}

/// document.css:273 `border-radius: var(--radius-md)` (6 px).
fn paint_code(
    group: Bounds<Pixels>,
    style: &EditorStyle,
    at: &impl Fn(Point<Pixels>) -> Point<Pixels>,
    window: &mut Window,
) {
    window.paint_quad(quad(
        Bounds::new(at(group.origin), group.size),
        px(6.),
        style.code_background,
        px(0.),
        gpui::transparent_black(),
        BorderStyle::default(),
    ));
}

fn paint_block_decoration(
    block: &BlockLayout,
    style: &EditorStyle,
    at: &impl Fn(Point<Pixels>) -> Point<Pixels>,
    window: &mut Window,
) {
    match block.marker {
        Marker::Rule => {
            // document.css:293 a 1 px `--border-strong` line centered in the band.
            let y = block.origin_y + block.height / 2.;
            window.paint_quad(fill(
                Bounds::new(
                    at(point(block.text_origin.x, y)),
                    size(block.wrap_width, px(1.)),
                ),
                style.quote_bar,
            ));
        }
        Marker::Checkbox(checked) => {
            let Some(square) = block.marker_bounds else {
                return;
            };
            let bounds = Bounds::new(at(square.origin), square.size);
            let (background, border) = if checked {
                (style.accent, style.accent)
            } else {
                (gpui::transparent_black(), style.muted)
            };
            window.paint_quad(quad(
                bounds,
                px(3.),
                background,
                px(1.5),
                border,
                BorderStyle::default(),
            ));
        }
        _ => {}
    }
}
