use gpui::{
    point, relative, App, Bounds, Element, ElementId, Entity, GlobalElementId, InspectorElementId,
    LayoutId, Pixels, ShapedLine, SharedString, Style, TextAlign, TextRun, Window,
};

use crate::editor::Editor;

/// Paints an [`Editor`]'s document. Render-only stub: every block as one plain
/// line (block layout, wrapping and decorations come with the layout cache).
pub(crate) struct EditorElement {
    editor: Entity<Editor>,
}

impl EditorElement {
    pub(crate) fn new(editor: Entity<Editor>) -> Self {
        Self { editor }
    }
}

pub(crate) struct Prepaint {
    lines: Vec<ShapedLine>,
    line_height: Pixels,
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let editor = self.editor.read(cx);
        let style = &editor.style;
        let font = gpui::font(style.font_family.clone());
        let color = style.text.opacity(style.text_opacity);
        let doc = &editor.doc;
        let lines = doc
            .blocks(0..doc.line_count())
            .into_iter()
            .map(|block| {
                let text: SharedString = block
                    .spans
                    .iter()
                    .map(|span| span.text.as_str())
                    .collect::<String>()
                    .into();
                let run = TextRun {
                    len: text.len(),
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                window
                    .text_system()
                    .shape_line(text, style.font_size, &[run], None)
            })
            .collect();
        Prepaint {
            lines,
            line_height: style.line_height_for(style.font_size),
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let padding = self.editor.read(cx).style.padding;
        let mut y = bounds.top() + padding.top;
        for line in &prepaint.lines {
            let origin = point(bounds.left() + padding.left, y);
            let _ = line.paint(
                origin,
                prepaint.line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            );
            y += prepaint.line_height;
        }
    }
}
