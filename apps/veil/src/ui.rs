//! Small shared pieces: icons, icon buttons, links, disclosures, chips,
//! callouts and keyboard hints (packages/ui/src/styles/components.css).

use gpui::{
    div, prelude::FluentBuilder as _, px, AnimationExt as _, AnyElement, App, ClickEvent, Div,
    ElementId, Hsla, InteractiveElement, IntoElement, ParentElement, Radians, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window,
};
use gpui_component::tooltip::ManagedTooltipExt as _;
use gpui_component::{tooltip::Tooltip, Icon};
pub use gpui_kit_assets::IconName;

use crate::{
    motion::{self, Hover},
    theme::Theme,
};

pub fn icon(name: IconName, size: f32, color: Hsla) -> Icon {
    Icon::new(name).size(px(size)).text_color(color)
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// `.icon-btn`: a square, borderless button showing one glyph. Muted at rest,
/// it lifts to the text colour on a hover that fades in.
#[derive(IntoElement)]
pub struct IconButton {
    id: ElementId,
    glyph: IconName,
    selector: Option<&'static str>,
    tooltip: Option<SharedString>,
    color: Option<Hsla>,
    pressed: bool,
    danger: bool,
    small: bool,
    disabled: bool,
    /// How far the glyph turns while hovered, in radians.
    turn: f32,
    children: Vec<AnyElement>,
    on_click: Option<ClickHandler>,
}

impl IconButton {
    pub fn new(id: impl Into<ElementId>, glyph: IconName) -> Self {
        Self {
            id: id.into(),
            glyph,
            selector: None,
            tooltip: None,
            color: None,
            pressed: false,
            danger: false,
            small: false,
            disabled: false,
            // Close buttons twist a quarter turn as the pointer arrives.
            turn: if glyph == IconName::X {
                std::f32::consts::FRAC_PI_2
            } else {
                0.
            },
            children: Vec::new(),
            on_click: None,
        }
    }

    /// The `debug_selector` tests find it by.
    pub fn selector(mut self, selector: &'static str) -> Self {
        self.selector = Some(selector);
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    /// A fixed glyph colour (for example the accent while sharing).
    pub fn color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    /// `aria-pressed`: an accent-tinted fill and glyph.
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = pressed;
        self
    }

    /// A danger-coloured glyph, for a state that needs attention.
    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }

    /// `.icon-btn-sm`: 24px with a 14px glyph.
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    /// Turns the glyph by `radians` while hovered (the gear turns, for
    /// example). It eases back when the pointer leaves.
    pub fn turn_on_hover(mut self, radians: f32) -> Self {
        self.turn = radians;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl ParentElement for IconButton {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let hover = Hover::of(self.id.clone(), window, cx);
        let spring = motion::toward(hover.hovered(cx) && !self.disabled);
        let (size, glyph_size) = if self.small { (24., 14.) } else { (32., 16.) };
        let rest = self.color.unwrap_or(if self.danger {
            theme.danger
        } else if self.pressed {
            theme.accent
        } else {
            theme.fg_muted
        });
        let lifted = if self.color.is_some() || self.danger || self.pressed {
            rest
        } else {
            theme.fg
        };
        let fill = if self.pressed {
            theme.accent_soft
        } else {
            theme.accent_soft.opacity(0.)
        };
        let glyph = self.glyph;
        let selector = self.selector;
        let tooltip = self.tooltip;
        let disabled = self.disabled;
        let turn = self.turn;
        let on_click = self.on_click;
        div()
            .id(self.id.clone())
            .when_some(selector, |d, s| d.debug_selector(move || s.into()))
            .relative()
            .flex_none()
            .size(px(size))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(if self.small { 4. } else { 6. }))
            .when(disabled, |d| d.opacity(0.4))
            // A press darkens the fill a step past hover.
            .when(!disabled, |d| {
                let press = fill
                    .blend(theme.hover_fill(1.))
                    .blend(theme.fg.opacity(0.06));
                d.active(move |s| s.bg(press))
            })
            .map(|d| match tooltip {
                Some(text) => {
                    d.managed_tooltip_with_hover(None, None, hover.listener(), move |window, cx| {
                        Tooltip::new(text.clone()).build(window, cx)
                    })
                }
                None => d.on_hover(hover.listener()),
            })
            .when_some(on_click.filter(|_| !disabled), |d, handler| {
                d.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .children(self.children)
            .with_spring(self.id, spring, move |d, t: f32| {
                let glyph = icon(glyph, glyph_size, rest.blend(lifted.opacity(t)));
                d.bg(fill.blend(theme.hover_fill(t))).child(if turn == 0. {
                    glyph
                } else {
                    glyph.rotate(Radians(turn * t))
                })
            })
    }
}

/// An inline text link: accent, underlined on hover.
pub fn link(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    theme: &Theme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> gpui::Stateful<Div> {
    let hover = theme.accent_hover;
    div()
        .id(id)
        .text_color(theme.accent)
        .cursor_pointer()
        .hover(move |s| s.text_color(hover).underline())
        .child(text.into())
        .on_click(on_click)
}

/// A `<details>` summary row: a chevron that turns as it opens, the label,
/// and optional trailing content.
#[derive(IntoElement)]
pub struct Disclosure {
    id: ElementId,
    label: SharedString,
    open: bool,
    trailing: Option<AnyElement>,
    on_toggle: Option<ClickHandler>,
}

impl Disclosure {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, open: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            open,
            trailing: None,
            on_toggle: None,
        }
    }

    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing = Some(element.into_any_element());
        self
    }

    pub fn on_toggle(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Disclosure {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.global::<Theme>();
        let hover = theme.hover_fill(1.);
        let fg = theme.fg;
        let chevron = icon(IconName::ChevronRight, 14., theme.fg_muted).with_spring(
            "chevron",
            motion::toward(self.open),
            |icon, t: f32| icon.rotate(Radians(t * std::f32::consts::FRAC_PI_2)),
        );
        div()
            .id(self.id)
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(28.))
            .px(px(6.))
            .mx(px(-6.))
            .rounded(px(4.))
            .text_size(px(13.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(theme.fg_muted)
            .hover(move |s| s.bg(hover).text_color(fg))
            .child(chevron)
            .child(div().flex_1().child(self.label))
            .children(self.trailing)
            .when_some(self.on_toggle, |d, handler| {
                d.on_click(move |event, window, cx| handler(event, window, cx))
            })
    }
}

/// A small rounded label (a scope, "You", a channel).
pub fn chip(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .flex_none()
        .h(px(18.))
        .px(px(6.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .bg(theme.surface_sunken)
        .border_1()
        .border_color(theme.border)
        .text_color(theme.fg_muted)
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .child(text.into())
}

/// The tone of a callout, pill or status dot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Accent,
    Success,
    Warning,
    Danger,
    Neutral,
}

impl Tone {
    pub fn color(self, theme: &Theme) -> Hsla {
        match self {
            Tone::Accent => theme.accent,
            Tone::Success => theme.success,
            Tone::Warning => theme.warning,
            Tone::Danger => theme.danger,
            Tone::Neutral => theme.fg_muted,
        }
    }

    fn glyph(self) -> IconName {
        match self {
            Tone::Success => IconName::CircleCheck,
            Tone::Warning | Tone::Danger => IconName::CircleAlert,
            Tone::Accent | Tone::Neutral => IconName::Info,
        }
    }
}

/// An inline message with a tone icon: tinted fill, tinted border.
pub fn callout(tone: Tone, content: impl IntoElement, theme: &Theme) -> Div {
    let color = tone.color(theme);
    div()
        .flex()
        .items_start()
        .gap(px(10.))
        .py(px(10.))
        .px(px(12.))
        .rounded(px(8.))
        .border_1()
        .border_color(color.opacity(0.3))
        .bg(theme.surface.blend(color.opacity(0.08)))
        .text_size(px(13.))
        .line_height(px(20.))
        .child(div().pt(px(2.)).child(icon(tone.glyph(), 16., color)))
        .child(div().flex_1().min_w_0().child(content))
}

/// A status dot (`.status-indicator`).
pub fn dot(color: Hsla, size: f32) -> Div {
    div().flex_none().size(px(size)).rounded_full().bg(color)
}

/// `.kbd`: a keyboard shortcut hint.
pub fn kbd(text: impl Into<SharedString>, theme: &Theme) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .h(px(20.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .border_1()
        .border_b_2()
        .border_color(theme.border_strong)
        .bg(theme.surface)
        .text_color(theme.fg_muted)
        .text_size(px(11.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .child(text.into())
}

pub fn separator(theme: &Theme, height: f32) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .w(px(1.))
        .h(px(height))
        .mx(px(6.))
        .bg(theme.border)
}

/// `.btn` on top of gpui-component's `Button`, which keeps its focus ring,
/// keyboard handling and accessibility: Veil's metrics, and a neutral
/// disabled look instead of a faded accent.
pub trait ButtonExt: Sized {
    /// `.btn`: 32px tall with 14px sides and a 6px radius.
    fn sized(self) -> Self;
    /// `.btn-sm`: 28px tall with 10px sides. (Not `compact`: Button has an
    /// inherent method by that name, which would win.)
    fn slim(self) -> Self;
    /// Disables a filled (primary or secondary) button. It turns a quiet
    /// neutral rather than a muddy tint of its colour.
    fn off(self, disabled: bool, theme: &Theme) -> Self;
}

impl ButtonExt for gpui_component::button::Button {
    fn sized(self) -> Self {
        self.rounded(px(6.))
            .h(px(32.))
            .px(px(14.))
            .font_weight(gpui::FontWeight::MEDIUM)
    }

    fn slim(self) -> Self {
        use gpui_component::Sizable as _;
        self.small()
            .rounded(px(6.))
            .h(px(28.))
            .px(px(10.))
            .font_weight(gpui::FontWeight::MEDIUM)
    }

    fn off(self, disabled: bool, theme: &Theme) -> Self {
        use gpui_component::Disableable as _;
        let (fill, border, fg) = (
            theme.fg.opacity(if theme.dark { 0.06 } else { 0.05 }),
            theme.border.opacity(0.6),
            theme.fg.opacity(0.38),
        );
        self.disabled(disabled)
            .when(disabled, |b| b.bg(fill).border_color(border).text_color(fg))
    }
}

/// A row of dialog or form actions, right-aligned with room between them.
pub fn actions() -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(10.))
        .pt(px(4.))
}

/// Where a segmented control's options sit, measured after layout, and
/// which way the selection last moved.
#[derive(Default)]
struct Track {
    edges: Vec<(f32, f32)>,
    last: Option<usize>,
    rightward: bool,
}

/// A segmented control whose selection morphs between options: one raised
/// thumb whose edges follow two springs. The leading edge runs ahead and the
/// trailing one catches up, so the thumb stretches toward its new option
/// and settles to its width. Until the options are measured (the first
/// frame), the selected option carries its own fill.
///
/// `segments` are the options with their ids, selectors and click handlers;
/// this styles them.
pub fn segmented(
    key: &'static str,
    selected: usize,
    segments: Vec<gpui::Stateful<Div>>,
    theme: &Theme,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    use gpui::SpringAnimation;
    let n = segments.len();
    let track = window.use_keyed_state(SharedString::from(format!("{key}-track")), cx, |_, _| {
        Track::default()
    });
    track.update(cx, |t, _| {
        if t.last != Some(selected) {
            if let Some(last) = t.last {
                t.rightward = selected > last;
            }
            t.last = Some(selected);
        }
    });
    let (edges, rightward) = {
        let t = track.read(cx);
        (t.edges.clone(), t.rightward)
    };
    let measured = edges.len() == n && selected < n;
    let raised = theme.surface_raised;
    let thumb = measured.then(|| {
        let total = edges[n - 1].1;
        let (left, right) = edges[selected];
        let (left_spring, right_spring) = if rightward {
            (motion::TRAIL, motion::LEAD)
        } else {
            (motion::LEAD, motion::TRAIL)
        };
        let fill = div().size_full().rounded(px(4.)).bg(raised).shadow_sm();
        let right_edge = div().size_full().child(fill).with_spring(
            SharedString::from(format!("{key}-right")),
            SpringAnimation::new(right_spring).to(total - right),
            |d, v: f32| d.pr(px(v.max(0.))),
        );
        div()
            .absolute()
            .inset_0()
            .flex()
            .child(right_edge)
            .with_spring(
                SharedString::from(format!("{key}-left")),
                SpringAnimation::new(left_spring).to(left),
                |d, v: f32| d.pl(px(v.max(0.))),
            )
    });
    let (fg, muted) = (theme.fg, theme.fg_muted);
    let segments = segments
        .into_iter()
        .enumerate()
        .map(move |(index, segment)| {
            let on = index == selected;
            segment
                .h(px(28.))
                .px(px(12.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .text_size(px(13.))
                .cursor_pointer()
                .when(on, |d| {
                    d.text_color(fg)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .when(!measured, |d| d.bg(raised).shadow_sm())
                })
                .when(!on, |d| {
                    d.text_color(muted).hover(move |s| s.text_color(fg))
                })
        });
    let store = track.clone();
    div()
        .flex()
        .p(px(2.))
        .rounded(px(6.))
        .bg(theme.surface_sunken)
        .child(
            div()
                .relative()
                .flex()
                .flex_1()
                .gap(px(2.))
                .children(thumb)
                .children(segments)
                .on_children_prepainted(move |bounds, _, cx| {
                    let Some(segs) = bounds.get(bounds.len().saturating_sub(n)..) else {
                        return;
                    };
                    let Some(first) = segs.first() else {
                        return;
                    };
                    let origin = f32::from(first.origin.x);
                    let edges: Vec<(f32, f32)> = segs
                        .iter()
                        .map(|b| (f32::from(b.left()) - origin, f32::from(b.right()) - origin))
                        .collect();
                    store.update(cx, |t, cx| {
                        let moved = t.edges.len() != edges.len()
                            || t.edges
                                .iter()
                                .zip(&edges)
                                .any(|(a, b)| (a.0 - b.0).abs() > 0.5 || (a.1 - b.1).abs() > 0.5);
                        if moved {
                            t.edges = edges;
                            cx.notify();
                        }
                    });
                }),
        )
}
