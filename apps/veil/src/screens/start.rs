//! The start screen (`StartScreen.tsx`).

use gpui::{
    canvas, div, point, px, AppContext, Bounds, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, PathBuilder, Pixels, SharedString, StatefulInteractiveElement, Styled, Window,
};
use gpui_component::{
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    tooltip::{ManagedTooltipExt as _, Tooltip},
};

use std::time::Duration;

use gpui::{prelude::FluentBuilder as _, AnimationExt as _};

use crate::{
    keybinds::Keybinds,
    motion::{self, Hover},
    theme::{self, Theme},
    ui::ButtonExt as _,
    ui::{icon, kbd, IconName},
    workspace::{Tab, Workspace},
};

pub struct StartState {
    pub join_open: bool,
    pub busy: bool,
    pub invitation: Entity<InputState>,
    pub name: Entity<InputState>,
}

impl StartState {
    pub fn new(join_open: bool, window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        Self {
            join_open,
            busy: false,
            invitation: cx.new(|cx| InputState::new(window, cx).placeholder("veil://join/…")),
            name: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("e.g. Alex")
                    .default_value(crate::workspace::display_name(cx))
            }),
        }
    }
}

/// The decorative oversized mark: inset from every edge and tinted with the
/// accent, so it reads as part of the theme rather than a cut-off shape.
fn watermark(theme: &Theme) -> impl IntoElement {
    let fill = theme.accent.opacity(if theme.dark { 0.07 } else { 0.09 });
    let mark = canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            let (width, height) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            // viewBox="38 44 180 168", anchored 50px left of centre as in
            // 1.x, scaled to fit inside the padding on every side.
            let pad = (height * 0.045).clamp(24., 40.);
            let anchor = width / 2. - 80.;
            let scale = ((height - 2. * pad) / 168.).min((width - anchor - pad) / 180.);
            if scale <= 0. {
                return;
            }
            let top = (height - 168. * scale) / 2.;
            let at = |x: f32, y: f32| {
                point(
                    bounds.origin.x + px(anchor + scale * (x - 38.)),
                    bounds.origin.y + px(top + scale * (y - 44.)),
                )
            };
            let mut path = PathBuilder::fill();
            path.move_to(at(40.59, 50.5));
            path.curve_to(at(45., 44.), at(38., 44.));
            path.line_to(at(77., 44.));
            path.curve_to(at(86.59, 50.5), at(84., 44.));
            path.line_to(at(148.41, 205.5));
            path.curve_to(at(144., 212.), at(151., 212.));
            path.line_to(at(112., 212.));
            path.curve_to(at(102.41, 205.5), at(105., 212.));
            path.close();
            path.move_to(at(169.41, 50.5));
            path.curve_to(at(179., 44.), at(172., 44.));
            path.line_to(at(211., 44.));
            path.curve_to(at(215.41, 50.5), at(218., 44.));
            path.line_to(at(159.09, 191.71));
            path.curve_to(at(153.91, 191.71), at(156.5, 198.21));
            path.line_to(at(136.09, 147.04));
            path.curve_to(at(136.09, 134.04), at(133.5, 140.54));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, fill);
            }
        },
    )
    .size_full();
    motion::fade_in("watermark", div().absolute().inset_0().child(mark))
}

#[allow(clippy::too_many_arguments)]
fn card(
    id: &'static str,
    title: &'static str,
    description: &'static str,
    shortcut: String,
    glyph: IconName,
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let hover = Hover::of(id, window, cx);
    let hovered = hover.hovered(cx);
    let t = theme.clone();
    let tile = div()
        .size(px(40.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .with_spring(
            SharedString::from(format!("{id}-tile")),
            motion::toward(hovered),
            move |d, amount: f32| {
                d.bg(t.accent_soft.blend(t.accent.opacity(amount)))
                    .child(icon(
                        glyph,
                        20.,
                        t.accent.blend(t.on_accent.opacity(amount)),
                    ))
            },
        );
    let t = theme.clone();
    let surface = div()
        .id(id)
        .debug_selector(move || format!("start-{id}"))
        .flex()
        .flex_col()
        .gap(px(12.))
        .min_h(px(160.))
        .p(px(16.))
        .rounded(px(8.))
        .border_1()
        .cursor_pointer()
        .on_hover(hover.listener())
        // A press settles the card into the page.
        .active({
            let pressed = theme.surface.blend(theme.accent.opacity(0.1));
            move |s| s.bg(pressed).shadow_none()
        })
        .child(tile)
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(16.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .text_color(theme.fg_muted)
                        .text_size(px(13.))
                        .child(description),
                ),
        )
        .child(div().flex().justify_end().child(kbd(shortcut, theme)));
    div()
        .id(SharedString::from(format!("{id}-slot")))
        .size_full()
        .child(surface.with_spring(
            SharedString::from(format!("{id}-surface")),
            motion::toward(hovered),
            move |d, amount: f32| {
                d.border_color(t.border.blend(t.accent.opacity(0.45 * amount)))
                    .bg(t.surface.blend(t.accent.opacity(0.05 * amount)))
                    .when(amount > 0.01, |d| d.shadow_md())
            },
        ))
}

/// A start card rising into place, one after another.
fn entered(card: gpui::Stateful<gpui::Div>, index: u64) -> impl IntoElement {
    motion::rise_in(
        ("start-card", index as usize),
        card,
        10.,
        Duration::from_millis(40 * (index + 1)),
    )
}

/// The app mark on its tile (the About card's tile).
pub fn brand_tile(size: f32, theme: &Theme) -> gpui::Div {
    div()
        .flex_none()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(size * 0.225))
        .bg(theme.brand_tile)
        .border_1()
        .border_color(theme.brand_tile_border)
        .shadow_sm()
        .child(
            gpui_component::Icon::default()
                .path("veil.svg")
                .size(px(size - 2.))
                .text_color(theme.brand_glyph),
        )
}

fn field(
    label: &'static str,
    hint: Option<&'static str>,
    input: impl IntoElement,
    theme: &Theme,
) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_size(px(13.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(label),
        )
        .child(input)
        .children(hint.map(|hint| {
            div()
                .text_color(theme.fg_muted)
                .text_size(px(12.))
                .child(hint)
        }))
}

fn recent_files(
    paths: &[std::path::PathBuf],
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> gpui::Div {
    let rows = paths.iter().enumerate().map(|(index, path)| {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let folder = path
            .parent()
            .map(crate::files::display_path)
            .unwrap_or_default();
        let full = crate::files::display_path(path);
        let path = path.clone();
        div()
            .id(("recent-file", index))
            .debug_selector(move || format!("recent-file-{index}"))
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(36.))
            .px(px(10.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(theme.hover_fill(1.)))
            .child(icon(IconName::FileCode, 16., theme.fg_muted))
            .child(
                div()
                    .min_w_0()
                    .max_w(gpui::relative(0.6))
                    .truncate()
                    .text_size(px(14.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(name),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_right()
                    .text_size(px(12.))
                    .text_color(theme.fg_muted)
                    .child(folder),
            )
            .managed_tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx))
            .on_click(cx.listener(move |w, _, window, cx| {
                let _ = w.open_path(&path, window, cx);
            }))
    });
    div()
        .mt(px(24.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .mb(px(4.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child("Recent files"),
                )
                .child(
                    Button::new("clear-recent")
                        .debug_selector(|| "clear-recent".into())
                        .ghost()
                        .slim()
                        .label("Clear list")
                        .tooltip("Remove these shortcuts. Your files stay on disk.")
                        .on_click(cx.listener(|w, _, _, cx| w.clear_recent(cx))),
                ),
        )
        .child(
            div()
                .p(px(4.))
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.surface)
                .children(rows),
        )
}

pub fn render(
    tab: &Tab,
    recent: &[std::path::PathBuf],
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let id = tab.id;
    let keybinds = cx.try_global::<Keybinds>().cloned().unwrap_or_default();
    let busy = tab.start.busy;
    let content = if !tab.start.join_open {
        div()
            .grid()
            .grid_cols(if window.viewport_size().width <= px(700.) {
                1
            } else {
                3
            })
            .gap(px(16.))
            .child(entered(
                card(
                    "new",
                    "New document",
                    "Start writing now and share when ready",
                    keybinds.new_document.clone(),
                    IconName::FilePlusCorner,
                    theme,
                    window,
                    cx,
                )
                .on_click(cx.listener(|w, _, window, cx| {
                    w.new_document(window, cx);
                })),
                0,
            ))
            .child(entered(
                card(
                    "open",
                    "Open document",
                    "Open a Markdown file from your computer",
                    keybinds.open_document.clone(),
                    IconName::FolderOpen,
                    theme,
                    window,
                    cx,
                )
                .on_click(cx.listener(|w, _, window, cx| w.open(window, cx))),
                1,
            ))
            .child(entered(
                card(
                    "join",
                    "Join with a link",
                    "Paste an invitation from the host",
                    keybinds.join_document.clone(),
                    IconName::Link2,
                    theme,
                    window,
                    cx,
                )
                .on_click(cx.listener(|w, _, window, cx| {
                    w.join_tab(window, cx);
                })),
                2,
            ))
            .into_any_element()
    } else {
        let can_join = !tab.start.name.read(cx).value().trim().is_empty()
            && !tab.start.invitation.read(cx).value().trim().is_empty();
        let form = div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div().flex().child(
                    div()
                        .id("join-back")
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(px(28.))
                        .px(px(8.))
                        .ml(px(-8.))
                        .rounded(px(6.))
                        .text_color(theme.fg_muted)
                        .text_size(px(13.))
                        .hover(|s| s.bg(theme.hover_fill(1.)).text_color(theme.fg))
                        .child(icon(IconName::ArrowLeft, 16., theme.fg_muted))
                        .child("Back")
                        .on_click(
                            cx.listener(move |w, _, window, cx| w.cancel_join_tab(id, window, cx)),
                        ),
                ),
            )
            .child(field(
                "Invite link",
                None,
                Input::new(&tab.start.invitation).disabled(busy),
                theme,
            ))
            .child(field(
                "Your name",
                Some("Shown to the host and everyone in the document."),
                Input::new(&tab.start.name).disabled(busy),
                theme,
            ))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        Button::new("join-cancel")
                            .sized()
                            .label("Cancel")
                            .off(busy, theme)
                            .on_click(cx.listener(move |w, _, window, cx| {
                                w.cancel_join_tab(id, window, cx)
                            })),
                    )
                    .child(
                        Button::new("join-submit")
                            .sized()
                            .primary()
                            .label(SharedString::from(if busy {
                                "Connecting…"
                            } else {
                                "Join session"
                            }))
                            .off(!can_join || busy, theme)
                            .on_click(cx.listener(move |w, _, window, cx| w.join(id, window, cx))),
                    ),
            );
        motion::rise_in("join-form", form, 8., Duration::ZERO).into_any_element()
    };
    // The watermark sits beside the scroller, not in it: gpui counts an
    // absolute child in a scroller's content size, so an `inset_0` child plus
    // the padding made the page scroll by the padding when nothing overflowed.
    let scroller = div()
        .id("start-scroll")
        .size_full()
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|w, _, window, cx| w.release_field(window, cx)),
        )
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .items_center()
        .px(px(20.))
        .pt(px(24.))
        .pb(px(16.))
        .child(
            div()
                .w_full()
                .flex_none()
                .my_auto()
                .max_w(px(640.))
                .child(motion::rise_in(
                    "start-header",
                    div()
                        .mb(px(24.))
                        .font_family(theme::FONT_DISPLAY)
                        .text_size(px(22.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .line_height(gpui::relative(1.3))
                        .child("Shared notes with a private overlay."),
                    6.,
                    Duration::ZERO,
                ))
                .child(content)
                .when(!tab.start.join_open && !recent.is_empty(), |d| {
                    d.child(recent_files(recent, theme, cx))
                }),
        );
    div()
        .relative()
        .size_full()
        .child(watermark(theme))
        .child(scroller)
}
