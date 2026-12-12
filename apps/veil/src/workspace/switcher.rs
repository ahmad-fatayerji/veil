use super::*;
use crate::ui::{icon, kbd, IconName};

/// Keep the order fixed while Ctrl is held. Only committing changes recency.
pub(super) struct Switcher {
    order: Vec<usize>,
    cursor: usize,
    scroll: gpui::ScrollHandle,
}

impl Workspace {
    pub(super) fn begin_switch(
        &mut self,
        reverse: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut order: Vec<_> = (1..self.tabs.len()).collect();
        if order.is_empty() {
            return;
        }
        self.close_search(true, window, cx);
        self.search_closing = None;
        order.sort_by_key(|&i| {
            (
                self.tabs[i].id != self.selected,
                std::cmp::Reverse(self.tabs[i].last_active),
            )
        });
        let cursor = if reverse {
            order.len() - 1
        } else {
            usize::from(order.len() > 1 && self.tabs[order[0]].id == self.selected)
        };
        let scroll = gpui::ScrollHandle::new();
        scroll.scroll_to_item(cursor);
        self.switcher = Some(Switcher {
            order,
            cursor,
            scroll,
        });
        cx.notify();
    }

    pub(super) fn switch_modifiers(
        &mut self,
        event: &gpui::ModifiersChangedEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.modifiers.control && self.switcher.is_some() {
            self.commit_switch(window, cx);
        }
    }

    fn commit_switch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.switcher.take() {
            self.select_index(menu.order[menu.cursor], window, cx);
        }
    }

    pub(super) fn switcher_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &mut self.switcher else {
            return;
        };
        let reverse = match event.keystroke.key.as_str() {
            "escape" => {
                self.switcher = None;
                cx.notify();
                return;
            }
            "enter" => return self.commit_switch(window, cx),
            "tab" => event.keystroke.modifiers.shift,
            "up" | "left" => true,
            "down" | "right" => false,
            _ => return,
        };
        let len = menu.order.len();
        menu.cursor = (menu.cursor + if reverse { len - 1 } else { 1 }) % len;
        menu.scroll.scroll_to_item(menu.cursor);
        cx.notify();
    }

    pub(super) fn render_switcher(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let menu = self.switcher.as_ref()?;
        let rows = menu.order.iter().enumerate().map(|(position, &index)| {
            let tab = &self.tabs[index];
            let active = position == menu.cursor;
            let glyph = if tab.kind == TabKind::Join {
                IconName::Link2
            } else {
                IconName::FileCode
            };
            let detail = tab.file.as_deref().map(|path| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                match path.parent() {
                    Some(folder) => format!("{name}  /  {}", files::display_path(folder)),
                    None => name.into_owned(),
                }
            });
            div()
                .id(("switch-tab", index))
                .debug_selector(move || format!("switch-tab-{index}"))
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(38.))
                .px(px(10.))
                .rounded(px(6.))
                .cursor_pointer()
                .when(active, |d| d.bg(theme.hover))
                .when(!active, |d| d.hover(|s| s.bg(theme.hover_fill(0.65))))
                .child(icon(
                    glyph,
                    16.,
                    if active { theme.accent } else { theme.fg_muted },
                ))
                .child(
                    div()
                        .min_w_0()
                        .max_w(gpui::relative(0.55))
                        .truncate()
                        .child(tab.label()),
                )
                .when(tab.display_dirty(), |d| {
                    d.child(
                        div()
                            .flex_none()
                            .size(px(6.))
                            .rounded_full()
                            .bg(theme.accent),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.))
                        .text_color(theme.fg_muted)
                        .truncate()
                        .child(detail.unwrap_or_default()),
                )
                .when(tab.id == self.selected, |d| {
                    d.child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.fg_muted)
                            .child("Current"),
                    )
                })
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.fg_muted)
                        .child(format!("Tab {index}")),
                )
                .on_click(cx.listener(move |w, _, window, cx| {
                    w.switcher = None;
                    w.select_index(index, window, cx);
                }))
        });
        let panel = div()
            .id("tab-switcher")
            .debug_selector(|| "tab-switcher".into())
            .occlude()
            .w(px(560.))
            .max_w_full()
            .rounded(px(8.))
            .bg(theme.surface_raised)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .h(px(44.))
                    .px(px(14.))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .flex_1()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Switch tabs"),
                    )
                    .child(kbd("Ctrl", theme))
                    .child(kbd("Tab", theme)),
            )
            .child(
                div().p(px(6.)).child(
                    div()
                        .id("switcher-list")
                        .track_scroll(&menu.scroll)
                        .max_h((window.viewport_size().height - px(200.)).clamp(px(38.), px(304.)))
                        .overflow_y_scroll()
                        .children(rows),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(14.))
                    .h(px(36.))
                    .border_t_1()
                    .border_color(theme.border)
                    .text_size(px(12.))
                    .text_color(theme.fg_muted)
                    .child(div().flex_1().child("Release Ctrl to switch"))
                    .child(kbd("Esc", theme))
                    .child("Cancel"),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .pt(px(72.))
                .px(px(16.))
                .flex()
                .justify_center()
                .items_start()
                .child(
                    div()
                        .id("switcher-dismiss")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|w, _, _, cx| {
                                w.switcher = None;
                                cx.notify();
                            }),
                        ),
                )
                .child(crate::motion::rise_in(
                    "switcher-enter",
                    panel,
                    4.,
                    Duration::ZERO,
                ))
                .into_any_element(),
        )
    }
}
