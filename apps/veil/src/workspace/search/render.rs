//! The search box: the query field, the counter and the grouped list.

use gpui::{
    div, prelude::FluentBuilder, px, AnyElement, Context, FontWeight, HighlightStyle,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, StyledText, Window,
};
use gpui_component::input::Input;

use super::{results::Row, Search};
use crate::{
    theme::{self, Theme},
    ui::{icon, IconName},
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
                        .when(selected, |d| d.bg(theme.surface_selected))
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
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .max_h(max_height)
            .pt(px(LIST_PAD))
            .pb(px(6.))
            .border_t_1()
            .border_color(theme.border)
            .children(children)
            .into_any_element()
    }

    /// The right-hand side of a row (an action's shortcut).
    fn row_trailing(
        &self,
        _row: &Row,
        _theme: &Theme,
        _cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        None
    }
}

impl Render for Search {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let query_empty = self.query(cx).trim().is_empty();
        div()
            .id("search-box")
            .debug_selector(|| "search-box".into())
            .occlude()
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
                    .when(!query_empty, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_size(px(12.))
                                .text_color(theme.fg_muted)
                                .debug_selector(|| "search-counter".into())
                                .child(self.counter()),
                        )
                    }),
            )
            .when(!self.results.rows.is_empty(), |d| {
                d.child(self.render_list(&theme, window, cx))
            })
    }
}
