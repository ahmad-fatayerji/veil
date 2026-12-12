//! The document screen: title, toolbar, editor and status bar
//! (`DocumentScreen.tsx` and `AutomaticApp.tsx`).

use gpui::{div, px, Context, InteractiveElement, IntoElement, ParentElement, Styled, Window};
use gpui_component::{input::Input, menu::ContextMenuExt};

use crate::{
    document::{context_menu, toolbar},
    theme::{self, Theme},
    workspace::{Tab, Workspace},
};

/// The status bar note for a document (`fileName` / dirty in AutomaticApp).
pub fn note(tab: &Tab) -> String {
    let file_name = tab
        .file
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned());
    if tab.display_dirty() {
        "Unsaved changes".to_string()
    } else if let Some(name) = file_name {
        format!("Saved · {name}")
    } else {
        "Not saved to a file".to_string()
    }
}

/// `aside` (join requests) sits between the toolbar and the title, as the
/// editor's `aside` did in 1.x.
pub fn render(
    tab: &Tab,
    aside: Option<gpui::AnyElement>,
    theme: &Theme,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) -> impl IntoElement {
    div().size_full().flex().flex_col().child(
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(theme.bg)
            .child(toolbar::render(&tab.editor, theme, window, cx))
            .children(aside)
            .child(
                div()
                    .flex_shrink_0()
                    .pt(px(32.))
                    .px(px(48.))
                    .pb(px(16.))
                    .child(
                        // `.doc-title`: 28px, line-height 1.25, no inset.
                        Input::new(&tab.title_input)
                            .appearance(false)
                            .px(px(0.))
                            .py(px(0.))
                            .h(px(35.))
                            .line_height(px(35.))
                            .font_family(theme::FONT_DISPLAY)
                            .text_size(px(28.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(theme.fg),
                    ),
            )
            .child({
                let editor = tab.editor.clone();
                div()
                    .id("document-editor")
                    .flex_1()
                    .min_h_0()
                    .child(tab.editor.clone())
                    .context_menu(move |menu, window, cx| {
                        context_menu::build(menu, Some(&editor), window, cx)
                    })
            }),
    )
}
