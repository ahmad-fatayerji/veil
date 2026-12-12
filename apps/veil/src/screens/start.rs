//! The start screen (`StartScreen.tsx`).

use gpui::{
    canvas, div, point, px, AppContext, Bounds, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, PathBuilder, Pixels, SharedString, StatefulInteractiveElement, Styled, Window,
};
use gpui_component::{
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    Disableable,
};

use crate::{
    keybinds::Keybinds,
    theme::{self, Theme},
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

/// The decorative oversized mark, clipped by the launcher.
fn watermark(theme: &Theme) -> impl IntoElement {
    let fill = theme.brand_watermark;
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            // viewBox="38 44 180 168", full height, left at 50% - 50px.
            let scale = f32::from(bounds.size.height) / 168.;
            let left = bounds.origin.x + bounds.size.width / 2. - px(50.);
            let at = |x: f32, y: f32| {
                point(
                    left + px(scale * (x - 38.)),
                    bounds.origin.y + px(scale * (y - 44.)),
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
    .absolute()
    .inset_0()
}

struct CardHover {
    start: std::time::Instant,
    from: f32,
    target: f32,
}

impl CardHover {
    fn amount(&self) -> f32 {
        let t = (self.start.elapsed().as_secs_f32() / 0.12).min(1.);
        self.target + (self.from - self.target) * (1. - t).powi(3)
    }
}

fn card_surface(
    id: &'static str,
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> gpui::Stateful<gpui::Div> {
    let hover = window.use_keyed_state(id, cx, |_, _| CardHover {
        start: std::time::Instant::now(),
        from: 0.,
        target: 0.,
    });
    let state = hover.read(cx);
    let amount = state.amount();
    if amount != state.target {
        window.request_animation_frame();
    }
    div()
        .id(id)
        .debug_selector(move || format!("start-{id}"))
        .border_1()
        .border_color(theme.border.blend(theme.border_strong.opacity(amount)))
        .bg(theme.surface.blend(theme.accent.opacity(0.04 * amount)))
        .on_hover(move |inside, _, cx| {
            hover.update(cx, |state, cx| {
                state.from = state.amount();
                state.target = if *inside { 1. } else { 0. };
                state.start = std::time::Instant::now();
                cx.notify();
            });
        })
}

fn card(
    surface: gpui::Stateful<gpui::Div>,
    title: &'static str,
    description: &'static str,
    shortcut: String,
    glyph: IconName,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    surface
        .flex()
        .flex_col()
        .gap(px(12.))
        .min_h(px(160.))
        .p(px(16.))
        .rounded(px(8.))
        .child(
            div()
                .size(px(40.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .bg(theme.accent_soft)
                .child(icon(glyph, 20., theme.accent)),
        )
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
        .child(div().flex().justify_end().child(kbd(shortcut, theme)))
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

pub fn render(
    tab: &Tab,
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
                2
            })
            .gap(px(16.))
            .child(
                card(
                    card_surface("new", theme, window, cx),
                    "New document",
                    "Start writing now and share when ready",
                    keybinds.new_document.clone(),
                    IconName::FilePlusCorner,
                    theme,
                )
                .on_click(cx.listener(move |w, _, window, cx| w.start_document(id, window, cx))),
            )
            .child(
                card(
                    card_surface("open", theme, window, cx),
                    "Open document",
                    "Open a Markdown file from your computer",
                    keybinds.open_document.clone(),
                    IconName::FolderOpen,
                    theme,
                )
                .on_click(cx.listener(|w, _, window, cx| w.open(window, cx))),
            )
            .child(
                card(
                    card_surface("join", theme, window, cx),
                    "Join with a link",
                    "Paste an invitation from the host",
                    keybinds.join_document.clone(),
                    IconName::Link2,
                    theme,
                )
                .on_click(cx.listener(move |w, _, _, cx| w.set_join_open(id, true, cx))),
            )
            .into_any_element()
    } else {
        let can_join = !tab.start.name.read(cx).value().trim().is_empty()
            && !tab.start.invitation.read(cx).value().trim().is_empty();
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .id("join-back")
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_color(theme.fg_muted)
                    .text_size(px(13.))
                    .child(icon(IconName::ArrowLeft, 16., theme.fg_muted))
                    .child("Back")
                    .on_click(cx.listener(move |w, _, _, cx| w.set_join_open(id, false, cx))),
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
                            .label("Cancel")
                            .disabled(busy)
                            .on_click(
                                cx.listener(move |w, _, _, cx| w.set_join_open(id, false, cx)),
                            ),
                    )
                    .child(
                        Button::new("join-submit")
                            .primary()
                            .label(SharedString::from(if busy {
                                "Connecting…"
                            } else {
                                "Join session"
                            }))
                            .disabled(!can_join || busy)
                            .on_click(cx.listener(move |w, _, window, cx| w.join(id, window, cx))),
                    ),
            )
            .into_any_element()
    };
    div()
        .relative()
        .size_full()
        .id("start-scroll")
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .items_center()
        .px(px(20.))
        .pt(px(24.))
        .pb(px(16.))
        .child(watermark(theme))
        .child(
            div()
                .w_full()
                .flex_none()
                .my_auto()
                .max_w(px(640.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .mb(px(24.))
                        .child(
                            div()
                                .font_family(theme::FONT_DISPLAY)
                                .text_size(px(28.))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .line_height(gpui::relative(1.2))
                                .child("Veil"),
                        )
                        .child(
                            div()
                                .text_color(theme.fg_muted)
                                .text_size(px(16.))
                                .child("Shared notes with a private overlay."),
                        ),
                )
                .child(content),
        )
}
