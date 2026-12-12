//! The overlay header's participant strip and live people list.

use gpui::{div, prelude::*, px, AnyElement};
use veil_net::{Activity, Participant};

use crate::{sharing::people, theme::Theme};

/// `summary` in OverlayWindow.tsx.
pub fn summary(others: &[&Participant]) -> String {
    let typing = others
        .iter()
        .filter(|p| p.activity == Activity::Typing)
        .count();
    let selecting = others
        .iter()
        .filter(|p| p.activity == Activity::Selecting)
        .count();
    match others {
        [one] => one.name.clone(),
        _ if typing > 0 => format!("{typing} typing"),
        _ if selecting > 0 => format!("{selecting} selecting"),
        _ => format!("{} others", others.len()),
    }
}

/// Nothing when nobody else is in the document. `on_open_change` hears the
/// people list open and close.
pub fn render(
    people: &[Participant],
    local: u64,
    theme: &Theme,
    interactive: bool,
    on_open_change: impl Fn(&bool, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Option<AnyElement> {
    let others: Vec<&Participant> = people.iter().filter(|p| p.peer_id != local).collect();
    if others.is_empty() {
        return None;
    }
    let activity = (others.len() == 1).then(|| {
        let a = others[0].activity;
        div()
            .text_size(px(12.))
            .text_color(if a == Activity::Typing {
                theme.accent
            } else {
                theme.fg_muted
            })
            .child(people::activity_label(a))
    });
    let preview = div()
        .id("overlay-people")
        .debug_selector(|| "overlay-people".into())
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(6.))
        .h(px(22.))
        .min_w_0()
        .text_size(px(12.))
        .child(
            div()
                .flex()
                .children(others.iter().take(2).enumerate().map(|(i, p)| {
                    people::avatar(p, true, theme)
                        .size(px(20.))
                        .when(i > 0, |d| d.ml(px(-6.)))
                        .border_1()
                        .border_color(theme.surface)
                })),
        )
        .child(div().truncate().child(summary(&others)))
        .children(activity);
    if !interactive {
        return Some(preview.into_any_element());
    }
    use gpui_component::{
        button::{Button, ButtonVariants},
        popover::Popover,
    };
    let mut participants = people.to_vec();
    participants.sort_by_key(|p| p.peer_id == local);
    let theme = theme.clone();
    Some(
        div()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                Popover::new("presence-popover")
                    .on_open_change(on_open_change)
                    .trigger(
                        Button::new("show-overlay-people")
                            .ghost()
                            .tooltip("People in this document")
                            .child(preview),
                    )
                    .content(move |_, window, _| {
                        div()
                            .id("presence-list")
                            .debug_selector(|| "overlay-participants".into())
                            .w(px(224.))
                            .max_h((window.viewport_size().height - px(64.)).min(px(300.)))
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(10.))
                            .p(px(8.))
                            .text_color(theme.fg)
                            .text_size(px(13.))
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(format!("In this document ({})", participants.len())),
                            )
                            .children(participants.iter().map(|person| {
                                div()
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(people::avatar(person, true, &theme))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .child(div().truncate().child(person.name.clone()))
                                            .child(
                                                div()
                                                    .text_size(px(12.))
                                                    .text_color(theme.fg_muted)
                                                    .child(people::activity_label(person.activity)),
                                            ),
                                    )
                                    .when(person.peer_id == local, |d| d.child("You"))
                            }))
                    }),
            )
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(id: u64, name: &str, activity: Activity) -> Participant {
        Participant {
            peer_id: id,
            name: name.into(),
            color: "#2563eb".into(),
            activity,
            cursor: None,
            markdown: None,
            is_host: false,
        }
    }

    #[test]
    fn summary_matches_1x() {
        let a = person(1, "Ana", Activity::Document);
        let b = person(2, "Bo", Activity::Typing);
        let c = person(3, "Cy", Activity::Selecting);
        let d = person(4, "Di", Activity::Away);
        assert_eq!(summary(&[&a]), "Ana");
        assert_eq!(summary(&[&a, &b, &c]), "1 typing");
        assert_eq!(summary(&[&a, &c]), "1 selecting");
        assert_eq!(summary(&[&a, &d]), "2 others");
    }
}
