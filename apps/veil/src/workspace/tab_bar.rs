//! Title bar tabs (`TabStrip` in apps/desktop/src/workspace.tsx).

use gpui::{
    div, prelude::FluentBuilder, px, Context, InteractiveElement, IntoElement, MouseButton,
    ParentElement, SharedString, StatefulInteractiveElement, Styled,
};
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
    tooltip::Tooltip,
    Sizable as _,
};

use super::{Connection, Tab, TabKind, Workspace};
use crate::{
    keybinds::Keybinds,
    theme::Theme,
    ui::{icon, kbd, IconName},
};

/// Reserve the same outline on every tab so selection never shifts the label.
fn tab_frame(active: bool, theme: &Theme) -> gpui::Div {
    div()
        .h(px(32.))
        .rounded_t(px(8.))
        .border_t_1()
        .border_l_1()
        .border_r_1()
        .border_color(theme.accent.opacity(0.85))
        .bg(theme.bg)
        .text_color(theme.fg)
        .when(active, |d| {
            d.bg(theme.accent)
                .border_color(theme.accent)
                .text_color(theme.on_accent)
        })
        .when(!active, |d| {
            d.hover(|s| {
                s.bg(theme.bg.blend(theme.accent.opacity(0.1)))
                    .border_color(theme.accent)
            })
        })
}

/// `connectionStates`: the label and tone of a tab's connection.
pub(crate) fn connection(workspace: &Workspace, tab: &Tab) -> Option<(&'static str, Tone)> {
    Some(match workspace.connection(tab.id) {
        Connection::Local => return None,
        Connection::Sharing => ("Sharing", Tone::Neutral),
        Connection::Connected => ("Connected", Tone::Success),
        Connection::Connecting => ("Connecting…", Tone::Warning),
        Connection::Disconnected => ("Disconnected", Tone::Danger),
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    Neutral,
    Success,
    Warning,
    Danger,
}

fn tab_icon(workspace: &Workspace, tab: &Tab, theme: &Theme) -> Option<gpui::AnyElement> {
    let active = tab.id == workspace.selected;
    let ink = if active {
        theme.on_accent
    } else {
        theme.fg_muted
    };
    if tab.kind != TabKind::Document {
        return Some(icon(IconName::Link2, 14., ink).into_any_element());
    }
    let (_, tone) = connection(workspace, tab)?;
    if tone == Tone::Neutral {
        // `TabIcon`: a link while sharing.
        return Some(icon(IconName::Link2, 14., ink).into_any_element());
    }
    let color = match tone {
        Tone::Neutral => theme.fg_muted,
        Tone::Success => theme.success,
        Tone::Warning => theme.warning,
        Tone::Danger => theme.danger,
    };
    Some(
        div()
            .flex_shrink_0()
            .size(px(7.))
            .rounded_full()
            .when(active, |d| d.border_1().border_color(theme.on_accent))
            .bg(color)
            .into_any_element(),
    )
}

pub(super) fn render(
    workspace: &Workspace,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let home = workspace.tabs[0].id;
    let active_home = workspace.selected == home;
    let keybinds = cx.try_global::<Keybinds>().cloned().unwrap_or_default();
    let tabs = workspace.tabs[1..].iter().enumerate().map(|(index, tab)| {
        let id = tab.id;
        let active = id == workspace.selected;
        let ink = if active {
            theme.on_accent
        } else {
            theme.fg_muted
        };
        let dirty = tab.display_dirty();
        let label: SharedString = tab.label().into();
        let mut details: Vec<SharedString> = Vec::new();
        if let Some(path) = &tab.file {
            details.push(path.display().to_string().into());
        }
        if let Some((status, _)) = connection(workspace, tab) {
            details.push(status.into());
        }
        if dirty {
            details.push("Unsaved changes".into());
        }
        let group: SharedString = format!("tab-{}", id.0).into();
        let tooltip_label = label.clone();
        let tooltip_theme = theme.clone();
        let close_slot = {
            div()
                .id(("tab-close", id.0))
                .debug_selector(move || format!("tab-close-{index}"))
                .relative()
                .flex_shrink_0()
                .size(px(20.))
                .mr(px(6.))
                .rounded_full()
                .cursor_pointer()
                .hover({
                    let fill = ink.opacity(0.14);
                    move |s| s.bg(fill)
                })
                .active({
                    let fill = ink.opacity(0.23);
                    move |s| s.bg(fill)
                })
                .child(
                    // ● for unsaved changes, replaced by × on hover.
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(dirty, |d| {
                            d.child(div().size(px(7.)).rounded_full().bg(ink))
                        })
                        .group_hover(group.clone(), |s| s.opacity(0.)),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(if active && !dirty { 1. } else { 0. })
                        .group_hover(group.clone(), |s| s.opacity(1.))
                        .child(icon(IconName::X, 12., ink)),
                )
                .on_click(cx.listener(move |w, _, window, cx| {
                    cx.stop_propagation();
                    w.request_close(id, window, cx)
                }))
        };
        tab_frame(active, theme)
            .id(("tab", id.0))
            .debug_selector(move || format!("tab-{index}"))
            .group(group.clone())
            .relative()
            .flex()
            .items_center()
            // flex: 0 1 200px (a width, so the strip's intrinsic size counts it).
            .w(px(200.))
            .flex_shrink(1.)
            .min_w(px(96.))
            .when(active, |d| d.flex_shrink_0())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .gap(px(8.))
                    .pl(px(12.))
                    .pr(px(4.))
                    .text_size(px(12.))
                    .when(active, |d| d.font_weight(gpui::FontWeight::MEDIUM))
                    .children(tab_icon(workspace, tab, theme))
                    .child(div().flex_1().min_w_0().truncate().child(label)),
            )
            .child(close_slot)
            .managed_tooltip(move |window, cx| {
                let theme = tooltip_theme.clone();
                let label = tooltip_label.clone();
                let details = details.clone();
                Tooltip::element(move |_, _| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .max_w(px(360.))
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(label.clone()),
                        )
                        .children(
                            details
                                .iter()
                                .map(|d| div().text_color(theme.fg_muted).child(d.clone())),
                        )
                })
                .build(window, cx)
            })
            .on_click(cx.listener(move |w, _, window, cx| {
                w.select(id, cx);
                w.focus_selected(window, cx);
            }))
            // Middle-click closes the tab.
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |w, _, window, cx| {
                    w.request_close(id, window, cx);
                }),
            )
    });
    let entity = cx.entity().downgrade();
    let join_shortcut = keybinds.join_document.clone();
    let open_shortcut = keybinds.open_document.clone();
    let menu_theme = theme.clone();
    div()
        .flex()
        .items_end()
        .min_w_0()
        .flex_shrink(1.)
        .child(
            tab_frame(active_home, theme)
                .rounded_tl(px(0.))
                .id("home-tab")
                .debug_selector(|| "home-tab".into())
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .w(px(40.))
                .mr(px(2.))
                .when(!active_home, |d| d.cursor_pointer())
                .child(icon(
                    IconName::House,
                    16.,
                    if active_home {
                        theme.on_accent
                    } else {
                        theme.accent
                    },
                ))
                .managed_tooltip(|window, cx| Tooltip::new("Home").build(window, cx))
                .on_click(cx.listener(move |w, _, window, cx| {
                    w.select(home, cx);
                    w.focus_selected(window, cx);
                })),
        )
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(2.))
                .min_w_0()
                .id("tab-strip")
                .overflow_x_scroll()
                .track_scroll(&workspace.tab_scroll)
                .on_scroll(cx.listener(|w, event: &gpui::ScrollEvent, _, cx| {
                    let delta = event.delta.pixel_delta(px(36.));
                    if delta.x == px(0.) && delta.y != px(0.) {
                        let scroll = &w.tab_scroll;
                        let x = (scroll.offset().x + delta.y).clamp(-scroll.max_offset().x, px(0.));
                        scroll.set_offset(gpui::point(x, px(0.)));
                        cx.notify();
                    }
                }))
                .children(tabs),
        )
        .child(
            // + creates a document; the chevron offers Open and Join.
            div()
                .flex()
                .items_center()
                .h(px(32.))
                .flex_shrink_0()
                .gap(px(2.))
                .ml(px(6.))
                .child(
                    crate::ui::IconButton::new("new-document", IconName::Plus)
                        .small()
                        .tooltip(format!("New document ({})", keybinds.new_document))
                        .turn_on_hover(std::f32::consts::FRAC_PI_2)
                        .on_click(cx.listener(|w, _, window, cx| {
                            w.new_document(window, cx);
                        })),
                )
                .child(
                    Button::new("open-or-join")
                        .ghost()
                        .small()
                        .icon(icon(IconName::ChevronDown, 14., theme.fg_muted))
                        .tooltip("Open or join")
                        .dropdown_menu(move |menu, _, _| {
                            let join = entity.clone();
                            let open = entity.clone();
                            let row = |label: &'static str, shortcut: String, theme: Theme| {
                                move |_: &mut gpui::Window, _: &mut gpui::App| {
                                    div()
                                        .flex()
                                        .flex_1()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(16.))
                                        .child(label)
                                        .child(kbd(shortcut.clone(), &theme))
                                }
                            };
                            menu.item(
                                PopupMenuItem::element(row(
                                    "Open file…",
                                    open_shortcut.clone(),
                                    menu_theme.clone(),
                                ))
                                .icon(gpui_component::Icon::new(IconName::FolderOpen))
                                .on_click(move |_, window, cx| {
                                    let _ = open.update(cx, |w, cx| w.open(window, cx));
                                }),
                            )
                            .item(
                                PopupMenuItem::element(row(
                                    "Join with link…",
                                    join_shortcut.clone(),
                                    menu_theme.clone(),
                                ))
                                .icon(gpui_component::Icon::new(IconName::Link2))
                                .on_click(move |_, window, cx| {
                                    let _ = join.update(cx, |w, cx| {
                                        w.join_tab(window, cx);
                                    });
                                }),
                            )
                        }),
                ),
        )
}
