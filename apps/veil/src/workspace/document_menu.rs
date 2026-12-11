//! The ⋯ document menu in the title bar (`AutomaticApp.tsx`).

use gpui::{div, px, App, Context, IntoElement, ParentElement, Styled, Window};
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
};

use super::{TabId, Workspace};
use crate::{
    keybinds::Keybinds,
    theme::Theme,
    ui::{icon, kbd, IconName},
};

fn row(
    label: &'static str,
    shortcut: Option<String>,
    color: gpui::Hsla,
    theme: Theme,
) -> impl Fn(&mut Window, &mut App) -> gpui::Div + 'static {
    move |_, _| {
        div()
            .flex()
            .flex_1()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .text_color(color)
            .child(label)
            .children(shortcut.clone().map(|s| kbd(s, &theme)))
    }
}

pub(super) fn render(
    id: TabId,
    title: &str,
    guest: bool,
    theme: &Theme,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    let leave_label = if guest {
        "Leave session"
    } else {
        "Close document"
    };
    let keybinds = cx.try_global::<Keybinds>().cloned().unwrap_or_default();
    let workspace = cx.entity().downgrade();
    let theme = theme.clone();
    let label = format!(
        "Document menu: {}",
        if title.trim().is_empty() {
            "Untitled"
        } else {
            title.trim()
        }
    );
    Button::new("document-menu")
        .ghost()
        .icon(icon(IconName::Ellipsis, 18., theme.fg))
        .tooltip(label)
        .dropdown_menu(move |menu, _, _| {
            let rename = workspace.clone();
            let close = workspace.clone();
            let save = workspace.clone();
            let save_as = workspace.clone();
            menu.item(
                PopupMenuItem::element(row(
                    "Save",
                    Some(keybinds.save_document.clone()),
                    theme.fg,
                    theme.clone(),
                ))
                .icon(gpui_component::Icon::new(IconName::Save))
                .on_click(move |_, window, cx| {
                    let _ = save.update(cx, |w, cx| w.save(id, false, window, cx));
                }),
            )
            .item(
                PopupMenuItem::element(row(
                    "Save As…",
                    Some(keybinds.save_document_as.clone()),
                    theme.fg,
                    theme.clone(),
                ))
                .on_click(move |_, window, cx| {
                    let _ = save_as.update(cx, |w, cx| w.save(id, true, window, cx));
                }),
            )
            .separator()
            .item(
                PopupMenuItem::element(row("Rename", None, theme.fg, theme.clone()))
                    .icon(gpui_component::Icon::new(IconName::Pencil))
                    .on_click(move |_, window, cx| {
                        let _ = rename.update(cx, |w, cx| w.rename(id, window, cx));
                    }),
            )
            .separator()
            .item(
                PopupMenuItem::element(row(
                    leave_label,
                    Some(keybinds.close_document.clone()),
                    theme.danger,
                    theme.clone(),
                ))
                .icon(gpui_component::Icon::new(IconName::X))
                .on_click(move |_, window, cx| {
                    let _ = close.update(cx, |w, cx| w.request_close(id, window, cx));
                }),
            )
        })
}
