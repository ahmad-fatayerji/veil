//! The search box: the query field, the counter and the grouped list.

use std::time::Duration;

use gpui::{
    div, prelude::FluentBuilder, px, AnimationExt as _, AnyElement, Context, FontWeight,
    HighlightStyle, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    SpringAnimation, StatefulInteractiveElement, Styled, StyledText, Window,
};
use gpui_component::input::Input;

use super::{results::Row, Search, SearchAction};
use crate::{
    keybinds::Keybinds,
    motion,
    theme::{self, Theme},
    ui::{icon, kbd, IconName},
};

/// Row and group label heights, used to place the selection highlight.
pub(super) const ROW_HEIGHT: f32 = 32.;
pub(super) const LABEL_HEIGHT: f32 = 26.;
/// Space above the first group inside the list.
pub(super) const LIST_PAD: f32 = 6.;

impl Search {
    fn label_of(&self, tab: u64) -> &str {
        self.labels.get(&tab).map_or("Untitled", String::as_str)
    }

    /// A snippet with the match in the text colour and semibold, the
    /// context muted.
    fn snippet_text(
        prefix: Option<String>,
        snippet: &super::matcher::Snippet,
        theme: &Theme,
    ) -> StyledText {
        let prefix = prefix.map(|p| format!("{p} · ")).unwrap_or_default();
        let start = prefix.len() + snippet.before.len();
        let text = format!("{prefix}{}{}{}", snippet.before, snippet.hit, snippet.after);
        let end = start + snippet.hit.len();
        StyledText::new(SharedString::from(text)).with_highlights([(
            start..end,
            HighlightStyle {
                color: Some(theme.fg),
                font_weight: Some(FontWeight::SEMIBOLD),
                ..Default::default()
            },
        )])
    }

    fn row_content(&self, row: &Row, theme: &Theme) -> AnyElement {
        let current = self.results.current_tab;
        let text = |s: String| div().truncate().child(s).into_any_element();
        let styled = |t: StyledText| div().truncate().child(t).into_any_element();
        let (glyph, content) = match row {
            Row::Title { tab } => (
                IconName::Pencil,
                text(format!("Title · {}", self.label_of(*tab))),
            ),
            Row::Section { snippet, .. } => (
                IconName::List,
                styled(Self::snippet_text(None, snippet, theme)),
            ),
            Row::Match {
                tab,
                heading,
                snippet,
                ..
            } => {
                let prefix = if Some(*tab) == current {
                    heading.clone()
                } else {
                    Some(self.label_of(*tab).to_owned())
                };
                (
                    IconName::FileCode,
                    styled(Self::snippet_text(prefix, snippet, theme)),
                )
            }
            Row::More { tab, count } => (
                IconName::Ellipsis,
                text(format!("{count} more in {}", self.label_of(*tab))),
            ),
            Row::Tab { tab } => (IconName::House, text(self.label_of(*tab).to_owned())),
            Row::Action(action) => (IconName::ChevronRight, text(action.label().to_owned())),
        };
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(10.))
            .child(icon(glyph, 14., theme.fg_muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(theme.fg_muted)
                    .child(content),
            )
            .into_any_element()
    }

    fn render_list(&self, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let max_height = window.viewport_size().height * 0.6;
        let mut children: Vec<AnyElement> = Vec::new();
        for (group, rows) in &self.results.groups {
            children.push(
                div()
                    .h(px(LABEL_HEIGHT))
                    .px(px(14.))
                    .pt(px(8.))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.fg_muted)
                    .child(group.label().to_uppercase())
                    .into_any_element(),
            );
            for index in rows.clone() {
                let row = &self.results.rows[index];
                let selected = self.selected == Some(index);
                children.push(
                    div()
                        .id(("search-row", index))
                        .debug_selector(move || format!("search-row-{index}"))
                        .h(px(ROW_HEIGHT))
                        .mx(px(6.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .when(!selected, |d| d.hover(|d| d.bg(theme.hover)))
                        .child(self.row_content(row, theme))
                        .children(self.row_trailing(row, theme, cx))
                        .on_click(cx.listener(move |search, _, _, cx| search.activate(index, cx)))
                        .into_any_element(),
                );
            }
        }
        div()
            .id("search-list")
            .relative()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .max_h(max_height)
            .pt(px(LIST_PAD))
            .pb(px(6.))
            .border_t_1()
            .border_color(theme.border)
            .children(self.selection_bar(theme))
            .children(children)
            .into_any_element()
    }

    /// The counter; a new value fades up instead of snapping.
    fn render_counter(&self, theme: &Theme) -> AnyElement {
        let text = self.counter();
        let id = SharedString::from(format!("search-counter-{text}"));
        div()
            .id(id.clone())
            .flex_none()
            .text_size(px(12.))
            .text_color(theme.fg_muted)
            .debug_selector(|| "search-counter".into())
            .child(text)
            .with_animation(id, motion::enter(motion::FAST, Duration::ZERO), |d, t| {
                d.opacity(0.4 + 0.6 * t)
            })
            .into_any_element()
    }

    /// The list's height follows its content with a critically damped
    /// spring, so the box grows and shrinks smoothly as results change. The
    /// rows themselves update in the same frame as the keystroke.
    fn render_list_frame(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows = self.results.rows.len();
        let max = f32::from(window.viewport_size().height) * 0.6;
        let content = if rows == 0 {
            0.
        } else {
            // Top and bottom padding, the top border, labels and rows.
            LIST_PAD
                + 6.
                + 1.
                + self.results.groups.len() as f32 * LABEL_HEIGHT
                + rows as f32 * ROW_HEIGHT
        };
        div()
            .id("search-list-frame")
            .overflow_hidden()
            .when(rows > 0, |d| d.child(self.render_list(theme, window, cx)))
            .with_spring(
                "search-list-height",
                SpringAnimation::new(motion::LEAD).to(content.min(max)),
                |d, height: f32| d.h(px(height.max(0.))),
            )
            .into_any_element()
    }

    /// One highlight behind the selected row that slides from row to row:
    /// its top and bottom edges follow separate springs, the leading edge
    /// first, like the Settings nav bar.
    fn selection_bar(&self, theme: &Theme) -> Option<AnyElement> {
        let row = self.selected?;
        let labels = self
            .results
            .groups
            .iter()
            .filter(|(_, rows)| rows.start <= row)
            .count();
        let top = LIST_PAD + labels as f32 * LABEL_HEIGHT + row as f32 * ROW_HEIGHT;
        let bottom = top + ROW_HEIGHT;
        let (top_spring, bottom_spring) = if self.downward {
            (motion::TRAIL, motion::LEAD)
        } else {
            (motion::LEAD, motion::TRAIL)
        };
        let fill = theme.accent_soft;
        Some(
            div()
                .absolute()
                .inset_0()
                .with_spring(
                    "search-selection-top",
                    SpringAnimation::new(top_spring).to(top),
                    move |d, top: f32| {
                        d.child(
                            div()
                                .absolute()
                                .left(px(6.))
                                .right(px(6.))
                                .rounded(px(6.))
                                .bg(fill)
                                .with_spring(
                                    "search-selection-bottom",
                                    SpringAnimation::new(bottom_spring).to(bottom),
                                    move |d, bottom: f32| {
                                        d.top(px(top)).h(px((bottom - top).max(4.)))
                                    },
                                ),
                        )
                    },
                )
                .into_any_element(),
        )
    }

    /// The right-hand side of a row: an action's current shortcut.
    fn row_trailing(&self, row: &Row, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Row::Action(action) = row else {
            return None;
        };
        let binds = cx.try_global::<Keybinds>()?;
        let shortcut = match action {
            SearchAction::NewDocument => &binds.new_document,
            SearchAction::OpenDocument => &binds.open_document,
            SearchAction::JoinDocument => &binds.join_document,
            SearchAction::SaveDocument => &binds.save_document,
            SearchAction::SaveDocumentAs => &binds.save_document_as,
            SearchAction::CopyInvite => &binds.copy_invite,
            SearchAction::CloseDocument => &binds.close_document,
            SearchAction::ToggleOverlay => &binds.toggle_overlay,
            SearchAction::Share | SearchAction::People | SearchAction::Settings => return None,
        };
        let name = format!("search-shortcut-{action:?}");
        Some(
            kbd(shortcut.clone(), theme)
                .debug_selector(move || name.clone())
                .into_any_element(),
        )
    }
}

impl Render for Search {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let query_empty = self.query(cx).trim().is_empty();
        let box_ = div()
            .id("search-box")
            .debug_selector(|| "search-box".into())
            .when(!self.closing, |d| d.occlude())
            .w(px(560.))
            .max_w_full()
            .flex()
            .flex_col()
            .rounded(px(8.))
            .bg(theme.surface_raised)
            .border_1()
            .border_color(theme.border)
            .shadow_lg()
            .overflow_hidden()
            .font_family(theme::FONT_UI)
            .text_size(px(14.))
            .child(
                div()
                    .h(px(44.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(icon(IconName::Search, 16., theme.fg_muted))
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.input).appearance(false)),
                    )
                    .when(!query_empty, |d| d.child(self.render_counter(&theme))),
            )
            .child(self.render_list_frame(&theme, window, cx))
            .into_any_element();
        // Opens with a short rise and leaves with a short fall. gpui has no
        // unmount hook, so the workspace keeps a closing box for one fade
        // (see `Workspace::dismiss_search`). Reduced motion shows end states.
        if self.closing {
            div()
                .id("search-box-exit")
                .child(box_)
                .with_animation(
                    "search-box-exit",
                    motion::enter(motion::FAST, Duration::ZERO),
                    |d, t| d.relative().top(px(4. * t)).opacity(1. - t),
                )
                .into_any_element()
        } else {
            div()
                .id("search-box-enter")
                .child(box_)
                .with_animation(
                    "search-box-enter",
                    motion::enter(motion::FAST, Duration::ZERO),
                    |d, t| d.relative().top(px(4. * (1. - t))).opacity(t),
                )
                .into_any_element()
        }
    }
}
