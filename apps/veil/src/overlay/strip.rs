//! The overlay header's compact participant strip (`OverlayPeople`, static
//! form): up to two avatars, a summary and one person's activity.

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

/// Nothing when nobody else is in the document.
pub fn render(people: &[Participant], local: u64, theme: &Theme) -> Option<AnyElement> {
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
    Some(
        div()
            .id("overlay-people")
            .debug_selector(|| "overlay-people".into())
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(6.))
            .h(px(26.))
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
            .children(activity)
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
