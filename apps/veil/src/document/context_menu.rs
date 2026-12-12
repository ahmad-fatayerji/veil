//! The right-click menu over a document, in the main window and the
//! overlay: the clipboard, the toolbar's formatting, and showing or hiding
//! the overlay. Built when it opens, so its checks follow the selection.

use gpui::{
    div, px, App, Context, Entity, InteractiveElement, ParentElement, SharedString, Styled, Window,
};
use gpui_component::{
    menu::{PopupMenu, PopupMenuItem},
    Icon,
};
use veil_doc::BlockKind;
use veil_editor::{Command, Editor};

use super::toolbar::{run, ToolCommand, ToolbarState, BLOCK, INLINE, TEXT_STYLES};
use crate::{
    keybinds::Keybinds,
    overlay::Overlay,
    theme::Theme,
    ui::{kbd, IconName},
};

/// A label with its shortcut at the end, as in the ⋯ document menu.
fn row(
    label: &'static str,
    shortcut: Option<SharedString>,
    theme: &Theme,
) -> impl Fn(&mut Window, &mut App) -> gpui::Div + 'static {
    let theme = theme.clone();
    move |_, _| {
        div()
            .flex()
            .flex_1()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .child(label)
            .children(shortcut.clone().map(|s| kbd(s, &theme)))
    }
}

fn item(label: &'static str, shortcut: Option<&'static str>, theme: &Theme) -> PopupMenuItem {
    PopupMenuItem::element(row(label, shortcut.map(Into::into), theme)).accessibility_label(label)
}

fn focus(editor: &Entity<Editor>, window: &mut Window, cx: &mut App) {
    let handle = gpui::Focusable::focus_handle(editor.read(cx), cx);
    window.focus(&handle, cx);
}

/// Adds the menu's rows; `editor` is the document under the pointer, if
/// one is open.
pub fn build(
    menu: PopupMenu,
    editor: Option<&Entity<Editor>>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let theme = cx.global::<Theme>().clone();
    // A small overlay is shorter than the menu: it scrolls inside the window.
    let menu = menu
        .scrollable(true)
        .max_h(window.viewport_size().height - px(16.));
    let menu = match editor {
        Some(editor) => editing(menu, editor, &theme, window, cx),
        None => menu,
    };
    overlay_toggle(menu, &theme, cx)
}

fn editing(
    menu: PopupMenu,
    editor: &Entity<Editor>,
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let (selected, state) = {
        let e = editor.read(cx);
        (!e.selection().is_caret(), ToolbarState::of(e))
    };
    let can_paste = cx
        .read_from_clipboard()
        .is_some_and(|item| item.text().is_some());
    let clipboard = |label,
                     shortcut,
                     icon: Option<IconName>,
                     enabled: bool,
                     act: fn(&mut Editor, &mut Context<Editor>)| {
        let editor = editor.clone();
        let mut row = item(label, Some(shortcut), theme);
        if let Some(icon) = icon {
            row = row.icon(Icon::new(icon));
        }
        row.disabled(!enabled).on_click(move |_, window, cx| {
            editor.update(cx, act);
            focus(&editor, window, cx);
        })
    };
    let mut menu = menu
        .item(clipboard(
            "Cut",
            "Ctrl+X",
            Some(IconName::Scissors),
            selected,
            Editor::cut_selection,
        ))
        .item(clipboard(
            "Copy",
            "Ctrl+C",
            Some(IconName::Copy),
            selected,
            Editor::copy_to_clipboard,
        ))
        .item(clipboard(
            "Paste",
            "Ctrl+V",
            Some(IconName::ClipboardPaste),
            can_paste,
            Editor::paste_clipboard,
        ))
        .item(clipboard(
            "Select all",
            "Ctrl+A",
            None,
            true,
            Editor::select_everything,
        ))
        .separator();
    for tool in &INLINE {
        menu = menu.item(tool_item(tool, state.is_pressed(tool.label), editor, theme));
    }
    let level = state.level();
    let styles_editor = editor.clone();
    let styles_theme = theme.clone();
    let blocks_editor = editor.clone();
    let blocks_theme = theme.clone();
    let pressed = state.pressed.clone();
    menu.separator()
        .submenu_with_icon(
            Some(Icon::new(IconName::Heading)),
            "Text style",
            window,
            cx,
            move |mut menu, _, _| {
                for (value, label, shortcut) in TEXT_STYLES {
                    let editor = styles_editor.clone();
                    let current = value == level;
                    // The current style is checked; the others show their shortcut.
                    let shortcut = (!current).then_some(shortcut);
                    menu = menu.item(
                        item(label, shortcut, &styles_theme)
                            .checked(current)
                            .on_click(move |_, window, cx| {
                                let kind = if value == 0 {
                                    BlockKind::Paragraph
                                } else {
                                    BlockKind::Heading(value)
                                };
                                run(&editor, Command::SetBlock(kind), window, cx)
                            }),
                    );
                }
                menu
            },
        )
        .submenu_with_icon(
            Some(Icon::new(IconName::LayoutList)),
            "Lists and blocks",
            window,
            cx,
            move |mut menu, _, _| {
                for tool in &BLOCK {
                    let on = pressed.contains(&tool.label);
                    menu = menu.item(tool_item(tool, on, &blocks_editor, &blocks_theme));
                }
                menu
            },
        )
}

fn tool_item(
    tool: &'static ToolCommand,
    checked: bool,
    editor: &Entity<Editor>,
    theme: &Theme,
) -> PopupMenuItem {
    let editor = editor.clone();
    item(tool.label, tool.shortcut, theme)
        .icon(Icon::new(tool.icon))
        .checked(checked)
        .on_click(move |_, window, cx| run(&editor, (tool.command)(), window, cx))
}

/// Show overlay or Hide overlay, whichever it is not; in the overlay itself
/// that is always Hide overlay.
fn overlay_toggle(menu: PopupMenu, theme: &Theme, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Some(overlay) = Overlay::global(cx) else {
        return menu;
    };
    let (visible, toggle_available) = {
        let o = overlay.read(cx);
        (o.settings().visible, o.toggle_available())
    };
    let label = if visible {
        "Hide overlay"
    } else {
        "Show overlay"
    };
    let shortcut: Option<SharedString> = toggle_available.then(|| {
        cx.try_global::<Keybinds>()
            .cloned()
            .unwrap_or_default()
            .toggle_overlay
            .into()
    });
    let row = row(label, shortcut, theme);
    menu.separator().item(
        PopupMenuItem::element(move |window, cx| {
            row(window, cx).debug_selector(|| "overlay-visibility-toggle".into())
        })
        .accessibility_label(label)
        .icon(Icon::new(if visible {
            IconName::EyeOff
        } else {
            IconName::Eye
        }))
        .on_click(move |_, _, cx| {
            overlay.update(cx, |o, cx| o.set_visible(!visible, cx));
        }),
    )
}
