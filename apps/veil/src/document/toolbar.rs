//! The formatting toolbar (`EditorToolbar` in packages/editor).

use gpui::{
    div, prelude::FluentBuilder, px, App, Entity, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window,
};
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::{DropdownMenu, PopupMenuItem},
    Sizable as _,
};
use veil_doc::{BlockKind, Mark};
use veil_editor::{Command, Editor, EditorMode};

use crate::{
    theme::Theme,
    ui::{icon, kbd, separator, IconName},
};

pub(crate) struct ToolCommand {
    pub(crate) label: &'static str,
    pub(crate) shortcut: Option<&'static str>,
    pub(crate) icon: IconName,
    pub(crate) command: fn() -> Command,
}

pub(crate) const INLINE: [ToolCommand; 4] = [
    ToolCommand {
        label: "Bold",
        shortcut: Some("Ctrl+B"),
        icon: IconName::Bold,
        command: || Command::ToggleMark(Mark::Bold),
    },
    ToolCommand {
        label: "Italic",
        shortcut: Some("Ctrl+I"),
        icon: IconName::Italic,
        command: || Command::ToggleMark(Mark::Italic),
    },
    ToolCommand {
        label: "Strikethrough",
        shortcut: Some("Ctrl+Shift+X"),
        icon: IconName::Strikethrough,
        command: || Command::ToggleMark(Mark::Strike),
    },
    ToolCommand {
        label: "Inline code",
        shortcut: Some("Ctrl+E"),
        icon: IconName::Code,
        command: || Command::ToggleMark(Mark::Code),
    },
];

pub(crate) const BLOCK: [ToolCommand; 6] = [
    ToolCommand {
        label: "Bulleted list",
        shortcut: Some("Ctrl+Shift+8"),
        icon: IconName::List,
        command: || Command::SetBlock(BlockKind::Bullet),
    },
    ToolCommand {
        label: "Numbered list",
        shortcut: Some("Ctrl+Shift+7"),
        icon: IconName::ListOrdered,
        command: || Command::SetBlock(BlockKind::Ordered),
    },
    ToolCommand {
        label: "Checklist",
        shortcut: Some("Ctrl+Shift+9"),
        icon: IconName::ListTodo,
        command: || Command::SetBlock(BlockKind::Task { checked: false }),
    },
    ToolCommand {
        label: "Quote",
        shortcut: Some("Ctrl+Shift+B"),
        icon: IconName::Quote,
        command: || Command::ToggleQuote,
    },
    ToolCommand {
        label: "Code block",
        shortcut: Some("Ctrl+Alt+C"),
        icon: IconName::SquareCode,
        command: || {
            Command::SetBlock(BlockKind::CodeBlock {
                language: String::new(),
            })
        },
    },
    ToolCommand {
        label: "Divider",
        shortcut: None,
        icon: IconName::Minus,
        command: || Command::InsertRule,
    },
];

pub(crate) const TEXT_STYLES: [(u8, &str, &str); 4] = [
    (0, "Text", "Ctrl+Alt+0"),
    (1, "Heading 1", "Ctrl+Alt+1"),
    (2, "Heading 2", "Ctrl+Alt+2"),
    (3, "Heading 3", "Ctrl+Alt+3"),
];

/// What the formatting toolbar shows.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolbarState {
    pub style: &'static str,
    pub pressed: Vec<&'static str>,
    pub markdown: bool,
}

impl ToolbarState {
    pub fn is_pressed(&self, label: &str) -> bool {
        self.pressed.contains(&label)
    }

    pub(crate) fn level(&self) -> u8 {
        TEXT_STYLES
            .iter()
            .find(|(_, label, _)| *label == self.style)
            .map_or(0, |(level, _, _)| *level)
    }

    pub fn of(editor: &Editor) -> Self {
        // The Markdown view has no rich state; don't show stale state.
        if editor.mode() == EditorMode::Markdown {
            return Self {
                style: "Text",
                pressed: Vec::new(),
                markdown: true,
            };
        }
        let format = editor.active_format();
        let mut pressed = Vec::new();
        let marks = format.marks;
        for (on, label) in [
            (marks.bold, "Bold"),
            (marks.italic, "Italic"),
            (marks.strike, "Strikethrough"),
            (marks.code, "Inline code"),
        ] {
            if on {
                pressed.push(label);
            }
        }
        let block = &format.block;
        match block.kind {
            BlockKind::Bullet => pressed.push("Bulleted list"),
            BlockKind::Ordered => pressed.push("Numbered list"),
            BlockKind::Task { .. } => pressed.push("Checklist"),
            BlockKind::CodeBlock { .. } => pressed.push("Code block"),
            _ => {}
        }
        if block.quote {
            pressed.push("Quote");
        }
        let style = match block.kind {
            BlockKind::Heading(level @ 1..=3) => TEXT_STYLES[level as usize].1,
            _ => "Text",
        };
        Self {
            style,
            pressed,
            markdown: false,
        }
    }
}

pub(crate) fn run(editor: &Entity<Editor>, command: Command, window: &mut Window, cx: &mut App) {
    editor.update(cx, |e, cx| e.run(command, window, cx));
    let handle = gpui::Focusable::focus_handle(editor.read(cx), cx);
    window.focus(&handle, cx);
}

fn tool_button(
    tool: &'static ToolCommand,
    pressed: bool,
    editor: &Entity<Editor>,
    theme: &Theme,
    small: bool,
) -> impl IntoElement {
    let editor = editor.clone();
    let (bg, fg) = if pressed {
        (theme.accent_soft, theme.accent)
    } else {
        (gpui::transparent_black(), theme.fg_muted)
    };
    let tooltip: SharedString = match tool.shortcut {
        Some(shortcut) => format!("{} ({shortcut})", tool.label).into(),
        None => tool.label.into(),
    };
    let hover = theme.hover;
    div()
        .id(tool.label)
        .debug_selector(|| format!("toolbar-{}", tool.label))
        .flex_shrink_0()
        .size(px(if small { 26. } else { 32. }))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .bg(bg)
        .when(!pressed, |d| d.hover(move |s| s.bg(hover)))
        .child(icon(tool.icon, 16., fg))
        .managed_tooltip(move |window, cx| {
            gpui_component::tooltip::Tooltip::new(tooltip.clone()).build(window, cx)
        })
        // Keep the document selection while using the toolbar.
        .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
            window.prevent_default()
        })
        .on_click(move |_, window, cx| run(&editor, (tool.command)(), window, cx))
}

/// Narrow toolbars fold the block
/// commands into the ⋯ menu.
const COMPACT_WIDTH: f32 = 720.;

pub fn render(
    editor: &Entity<Editor>,
    theme: &Theme,
    window: &Window,
    cx: &App,
) -> impl IntoElement {
    let width = f32::from(window.viewport_size().width);
    let compact = width <= COMPACT_WIDTH;
    let narrow = width < 560.;
    let state = ToolbarState::of(editor.read(cx));
    let level = state.level();
    let mode = editor.read(cx).mode();
    let style_editor = editor.clone();
    let more_editor = editor.clone();
    let menu_theme = theme.clone();
    let style_button = Button::new("text-style")
        .ghost()
        .w(px(if narrow { 84. } else { 128. }))
        .justify_between()
        .text_size(px(13.))
        .label(if narrow && level != 0 {
            format!("H{level}")
        } else {
            state.style.to_owned()
        })
        .dropdown_caret(true)
        .dropdown_menu(move |mut menu, _, _| {
            for (value, label, shortcut) in TEXT_STYLES {
                let editor = style_editor.clone();
                let current = value == level;
                let theme = menu_theme.clone();
                menu = menu.item(
                    // The current style is checked; the others show their shortcut.
                    PopupMenuItem::element(move |_, _| {
                        div()
                            .flex()
                            .flex_1()
                            .items_center()
                            .justify_between()
                            .gap(px(16.))
                            .child(label)
                            .when(!current, |d| d.child(kbd(shortcut, &theme)))
                    })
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
        });
    let pressed = state.pressed.clone();
    let more = Button::new("more-formatting")
        .ghost()
        .icon(icon(IconName::Ellipsis, 16., theme.fg_muted))
        .tooltip("More formatting")
        .dropdown_menu(move |mut menu, _, _| {
            for tool in &BLOCK {
                let editor = more_editor.clone();
                menu = menu.item(
                    PopupMenuItem::new(tool.label)
                        .icon(gpui_component::Icon::new(tool.icon))
                        .checked(pressed.contains(&tool.label))
                        .on_click(move |_, window, cx| run(&editor, (tool.command)(), window, cx)),
                );
            }
            menu
        });
    let mode_switch = div()
        .flex()
        .flex_shrink_0()
        .gap(px(2.))
        .ml(px(8.))
        .p(px(2.))
        .rounded(px(6.))
        .bg(theme.surface_sunken)
        .children(
            [
                (EditorMode::Rich, "Rich text", "rich"),
                (EditorMode::Markdown, "Markdown", "markdown"),
            ]
            .map(|(value, label, id)| {
                let editor = editor.clone();
                let on = mode == value;
                div()
                    .id(id)
                    .debug_selector(|| format!("editor-mode-{id}"))
                    .h(px(26.))
                    .px(px(if narrow { 5. } else { 12. }))
                    .flex()
                    .items_center()
                    .rounded(px(4.))
                    .text_size(px(12.))
                    .text_color(if on { theme.fg } else { theme.fg_muted })
                    .when(on, |d| d.bg(theme.surface_raised).shadow_xs())
                    .child(label)
                    .on_click(move |_, _, cx| {
                        if !on {
                            editor.update(cx, |e, cx| e.set_mode(value, cx));
                        }
                    })
            }),
        );
    div()
        .flex_shrink_0()
        .min_h(px(44.))
        .py(px(6.))
        .px(px(12.))
        .border_b_1()
        .border_color(theme.border)
        .bg(theme.surface)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .justify_center()
                .child(style_button)
                .when(!narrow, |d| d.child(separator(theme, 20.)))
                .children(INLINE.iter().map(|tool| {
                    tool_button(tool, state.is_pressed(tool.label), editor, theme, false)
                }))
                .when(!compact, |d| {
                    d.child(separator(theme, 20.))
                        .children(BLOCK.iter().map(|tool| {
                            tool_button(tool, state.is_pressed(tool.label), editor, theme, false)
                        }))
                })
                .when(compact, |d| d.child(div().ml_auto().child(more)))
                .child(mode_switch),
        )
}

/// The bubble's width, for centring it on the selection.
const BUBBLE_WIDTH: f32 = 148.;
/// The bubble's height.
const BUBBLE_HEIGHT: f32 = 34.;

/// Selection actions float above the text and stay inside the overlay.
/// `top` is the window y where the editor's view starts.
pub(crate) fn bubble(
    editor: &Entity<Editor>,
    top: gpui::Pixels,
    theme: &Theme,
    window: &Window,
    cx: &App,
) -> Option<gpui::AnyElement> {
    let e = editor.read(cx);
    let selection = e.selection();
    if selection.is_caret() || e.mode() == EditorMode::Markdown {
        return None;
    }
    let start = e.window_point_for_offset(selection.range().start);
    let end = e.window_point_for_offset(selection.range().end);
    // Hidden once the selection has scrolled out of view above.
    if end.y < top || start.y > window.viewport_size().height {
        return None;
    }
    // Below the selection when there is no room for the bubble above it.
    let below = start.y < top + px(BUBBLE_HEIGHT + 8.);
    let x = if start.y == end.y {
        (start.x + end.x) / 2.
    } else {
        start.x
    };
    let y = if below {
        end.y + e.style().font_size * 1.6
    } else {
        start.y - px(6.)
    };
    let state = ToolbarState::of(e);
    let level = state.level();
    let pressed = state.pressed.clone();
    let more_editor = editor.clone();
    let menu_theme = theme.clone();
    // Headings and the block commands, so the bubble stays small enough
    // for the smallest overlay.
    let more = div()
        .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .child(
            Button::new("selection-more")
                .ghost()
                .xsmall()
                .icon(icon(IconName::Ellipsis, 14., theme.fg_muted))
                .tooltip("More formatting")
                .dropdown_menu(move |mut menu, _, _| {
                    for (value, label, shortcut) in TEXT_STYLES {
                        let editor = more_editor.clone();
                        let current = value == level;
                        let theme = menu_theme.clone();
                        menu = menu.item(
                            PopupMenuItem::element(move |_, _| {
                                div()
                                    .flex()
                                    .flex_1()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(16.))
                                    .child(label)
                                    .when(!current, |d| d.child(kbd(shortcut, &theme)))
                            })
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
                    menu = menu.separator();
                    for tool in &BLOCK {
                        let editor = more_editor.clone();
                        menu = menu.item(
                            PopupMenuItem::new(tool.label)
                                .icon(gpui_component::Icon::new(tool.icon))
                                .checked(pressed.contains(&tool.label))
                                .on_click(move |_, window, cx| {
                                    run(&editor, (tool.command)(), window, cx)
                                }),
                        );
                    }
                    menu
                }),
        )
        .debug_selector(|| "selection-more".into());
    let buttons = div()
        .id("selection-toolbar")
        .debug_selector(|| "selection-toolbar".into())
        .occlude()
        .flex()
        .items_center()
        .gap(px(1.))
        .p(px(3.))
        .rounded(px(8.))
        .shadow_md()
        .bg(theme.surface_raised)
        .border_1()
        .border_color(theme.border)
        .children(
            INLINE
                .iter()
                .map(|t| tool_button(t, state.is_pressed(t.label), editor, theme, true)),
        )
        .child(separator(theme, 16.))
        .child(more);
    // About as wide as the four marks, the separator and ⋯.
    let half = px(BUBBLE_WIDTH / 2.);
    let x = (x - half)
        .max(px(4.))
        .min(window.viewport_size().width - half * 2. - px(4.));
    Some(
        gpui::deferred(
            gpui::anchored()
                .position(gpui::point(x, y))
                .anchor(if below {
                    gpui::Anchor::TopLeft
                } else {
                    gpui::Anchor::BottomLeft
                })
                .snap_to_window()
                .child(buttons),
        )
        .into_any_element(),
    )
}
