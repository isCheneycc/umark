//! Inline semantic presentation and native GPUI elements.

use std::collections::HashMap;

use gpui::{
    AnyElement, FontWeight, Hsla, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledImage as _, div, img,
    px,
};
use umark_render_model::{
    BreakText, PlainTextOptions, RawTextPolicy, RenderInline, RenderInlineKind, RenderNodeId,
};
use umark_theme::{Color, UmarkTheme};

use crate::image_renderer::{PreviewImageLoadState, PreviewImagePlaceholder};
use crate::link_handler::PreviewLink;
use crate::preview::NativePreview;

/// A nested inline style retained independently of GPUI.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum PreviewInlineStyle {
    /// Emphasis.
    Emphasis,
    /// Strong emphasis.
    Strong,
    /// Strikethrough.
    Strikethrough,
}

/// Renderer-owned inline presentation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PreviewInline {
    /// Snapshot-local node identity.
    pub id: RenderNodeId,
    /// Semantic inline content.
    pub kind: PreviewInlineKind,
}

/// Every inline semantic supported by the native preview.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PreviewInlineKind {
    /// Literal text, including Unicode and NUL.
    Text(String),
    /// Nested style that preserves its children.
    Styled {
        /// Semantic style.
        style: PreviewInlineStyle,
        /// Nested inline content.
        children: Vec<PreviewInline>,
    },
    /// Literal inline code whose Markdown-like contents stay inert.
    InlineCode(String),
    /// Classified link label.
    Link {
        /// Safe link classification.
        link: PreviewLink,
        /// Rendered label without Markdown markers.
        children: Vec<PreviewInline>,
    },
    /// Inert image placeholder.
    Image(PreviewImagePlaceholder),
    /// A semantic soft break rendered as collapsible spacing.
    SoftBreak,
    /// A semantic hard line break.
    HardBreak,
    /// Escaped raw inline source; never executed.
    RawEscaped(String),
}

/// Projects render-model inlines into renderer-owned semantics without I/O.
#[must_use]
pub fn present_inlines(inlines: &[RenderInline]) -> Vec<PreviewInline> {
    inlines.iter().map(present_inline).collect()
}

fn present_inline(inline: &RenderInline) -> PreviewInline {
    let kind = match &inline.kind {
        RenderInlineKind::Text(text) => PreviewInlineKind::Text(text.clone()),
        RenderInlineKind::Emphasis(children) => PreviewInlineKind::Styled {
            style: PreviewInlineStyle::Emphasis,
            children: present_inlines(children),
        },
        RenderInlineKind::Strong(children) => PreviewInlineKind::Styled {
            style: PreviewInlineStyle::Strong,
            children: present_inlines(children),
        },
        RenderInlineKind::Strikethrough(children) => PreviewInlineKind::Styled {
            style: PreviewInlineStyle::Strikethrough,
            children: present_inlines(children),
        },
        RenderInlineKind::InlineCode(code) => PreviewInlineKind::InlineCode(code.clone()),
        RenderInlineKind::Link(link) => PreviewInlineKind::Link {
            link: PreviewLink::classify(link.destination.clone(), link.title.clone()),
            children: present_inlines(&link.children),
        },
        RenderInlineKind::Image(image) => {
            PreviewInlineKind::Image(PreviewImagePlaceholder::from_model(
                inline.id,
                image,
                PlainTextOptions::new(BreakText::Space, RawTextPolicy::IncludeSource),
                PreviewImageLoadState::AwaitingRequest,
            ))
        }
        RenderInlineKind::SoftBreak => PreviewInlineKind::SoftBreak,
        RenderInlineKind::HardBreak => PreviewInlineKind::HardBreak,
        RenderInlineKind::Raw(raw) => PreviewInlineKind::RawEscaped(raw.source.clone()),
    };
    PreviewInline {
        id: inline.id,
        kind,
    }
}

pub(crate) fn render_inlines(
    inlines: &[RenderInline],
    theme: &UmarkTheme,
    image_states: &HashMap<RenderNodeId, PreviewImageLoadState>,
    cx: &gpui::Context<NativePreview>,
) -> AnyElement {
    let mut line = div().flex().flex_wrap().items_baseline().max_w_full();
    for inline in inlines {
        line = line.child(render_inline(inline, theme, image_states, cx));
    }
    line.into_any_element()
}

fn render_inline(
    inline: &RenderInline,
    theme: &UmarkTheme,
    image_states: &HashMap<RenderNodeId, PreviewImageLoadState>,
    cx: &gpui::Context<NativePreview>,
) -> AnyElement {
    match &inline.kind {
        RenderInlineKind::Text(text) => text_fragment(text.clone()).into_any_element(),
        RenderInlineKind::Emphasis(children) => render_children(children, theme, image_states, cx)
            .italic()
            .into_any_element(),
        RenderInlineKind::Strong(children) => render_children(children, theme, image_states, cx)
            .font_weight(FontWeight::BOLD)
            .into_any_element(),
        RenderInlineKind::Strikethrough(children) => {
            render_children(children, theme, image_states, cx)
                .line_through()
                .into_any_element()
        }
        RenderInlineKind::InlineCode(code) => div()
            .max_w_full()
            .px(px(4.0))
            .rounded(px(4.0))
            .bg(color_to_hsla(theme.markdown.inline_code_background))
            .text_color(color_to_hsla(theme.markdown.inline_code_text))
            .font_family("Menlo")
            .child(code.clone())
            .into_any_element(),
        RenderInlineKind::Link(link) => {
            let event_link = PreviewLink::classify(link.destination.clone(), link.title.clone());
            let keyboard_link = event_link.clone();
            div()
                .id(("preview-link", inline.id.get()))
                .role(gpui::accesskit::Role::Link)
                .aria_label(link_label(link))
                .focusable()
                .tab_stop(true)
                .cursor_pointer()
                .text_color(color_to_hsla(theme.markdown.link))
                .on_click(cx.listener(move |preview, _, _, cx| {
                    preview.activate_link(event_link.clone(), cx);
                }))
                .on_key_down(
                    cx.listener(move |preview, event: &gpui::KeyDownEvent, _, cx| {
                        if event.keystroke.key == "enter" {
                            preview.activate_link(keyboard_link.clone(), cx);
                            cx.stop_propagation();
                        }
                    }),
                )
                .child(render_children(&link.children, theme, image_states, cx))
                .into_any_element()
        }
        RenderInlineKind::Image(image) => {
            let state = image_states
                .get(&inline.id)
                .cloned()
                .unwrap_or(PreviewImageLoadState::AwaitingRequest);
            let placeholder = PreviewImagePlaceholder::from_model(
                inline.id,
                image,
                PlainTextOptions::new(BreakText::Space, RawTextPolicy::IncludeSource),
                state,
            );
            let label = image_state_label(&placeholder);
            let request_id = inline.id;
            let keyboard_request_id = inline.id;
            let reveal_id = inline.id;
            if let PreviewImageLoadState::Loaded(image) = &placeholder.state {
                return div()
                    .id(("preview-image", inline.id.get()))
                    .role(gpui::accesskit::Role::Image)
                    .aria_label(label)
                    .max_w(px(640.0))
                    .max_h(px(480.0))
                    .overflow_hidden()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |preview, _, _, cx| {
                            preview.request_image_reveal(reveal_id, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        img(image.clone())
                            .max_w_full()
                            .max_h(px(480.0))
                            .object_fit(gpui::ObjectFit::Contain),
                    )
                    .into_any_element();
            }
            div()
                .id(("preview-image", inline.id.get()))
                .role(gpui::accesskit::Role::Image)
                .aria_label(label.clone())
                .max_w(px(640.0))
                .min_w(px(180.0))
                .p(px(12.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(color_to_hsla(theme.markdown.image_placeholder))
                .text_color(color_to_hsla(theme.chrome.text_muted))
                .cursor_pointer()
                .focusable()
                .tab_stop(true)
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |preview, _, _, cx| {
                        preview.request_image_reveal(reveal_id, cx);
                        cx.stop_propagation();
                    }),
                )
                .on_click(cx.listener(move |preview, _, _, cx| {
                    preview.request_image_resource(request_id, cx);
                }))
                .on_key_down(
                    cx.listener(move |preview, event: &gpui::KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            preview.request_image_resource(keyboard_request_id, cx);
                            cx.stop_propagation();
                        }
                    }),
                )
                .child(label)
                .into_any_element()
        }
        RenderInlineKind::SoftBreak => div().child(" ").into_any_element(),
        RenderInlineKind::HardBreak => div().w_full().h(px(0.0)).into_any_element(),
        RenderInlineKind::Raw(raw) => div()
            .max_w_full()
            .text_color(color_to_hsla(theme.markdown.raw_text))
            .child(raw.source.clone())
            .into_any_element(),
    }
}

fn render_children(
    children: &[RenderInline],
    theme: &UmarkTheme,
    image_states: &HashMap<RenderNodeId, PreviewImageLoadState>,
    cx: &gpui::Context<NativePreview>,
) -> gpui::Div {
    let mut parent = div().flex().flex_wrap().items_baseline().max_w_full();
    for child in children {
        parent = parent.child(render_inline(child, theme, image_states, cx));
    }
    parent
}

fn image_state_label(placeholder: &PreviewImagePlaceholder) -> String {
    let alt = if placeholder.alt_text.is_empty() {
        "Markdown image"
    } else {
        &placeholder.alt_text
    };
    match &placeholder.state {
        PreviewImageLoadState::AwaitingRequest => alt.to_owned(),
        PreviewImageLoadState::Loading => format!("Loading image: {alt}"),
        PreviewImageLoadState::Loaded(_) => alt.to_owned(),
        PreviewImageLoadState::Failed(message) => {
            format!("Image unavailable: {alt}. {message}")
        }
    }
}

fn text_fragment(text: String) -> gpui::Div {
    div().min_w_0().max_w_full().whitespace_normal().child(text)
}

fn link_label(link: &umark_render_model::LinkInline) -> String {
    let mut label = String::new();
    let options = PlainTextOptions::new(BreakText::Space, RawTextPolicy::IncludeSource);
    for child in &link.children {
        child.append_plain_text(&mut label, options);
    }
    if label.is_empty() {
        link.destination.clone()
    } else {
        label
    }
}

pub(crate) fn color_to_hsla(color: Color) -> Hsla {
    Hsla::from(gpui::Rgba {
        r: f32::from(color.red) / 255.0,
        g: f32::from(color.green) / 255.0,
        b: f32::from(color.blue) / 255.0,
        a: f32::from(color.alpha) / 255.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use umark_render_model::{ImageInline, LinkInline, RawInline, RawInlineKind};

    fn id(value: u64) -> RenderNodeId {
        match RenderNodeId::try_new(value) {
            Ok(node_id) => node_id,
            Err(error) => panic!("valid test node ID required: {error}"),
        }
    }

    fn node(value: u64, kind: RenderInlineKind) -> RenderInline {
        RenderInline {
            id: id(value),
            kind,
        }
    }

    #[test]
    fn preserves_nested_styles_breaks_links_images_raw_unicode_and_nul() {
        let inlines = vec![
            node(
                1,
                RenderInlineKind::Emphasis(vec![node(
                    2,
                    RenderInlineKind::Strong(vec![node(
                        3,
                        RenderInlineKind::Strikethrough(vec![node(
                            4,
                            RenderInlineKind::Text("中文 😀\0".to_owned()),
                        )]),
                    )]),
                )]),
            ),
            node(5, RenderInlineKind::SoftBreak),
            node(6, RenderInlineKind::HardBreak),
            node(7, RenderInlineKind::InlineCode("**literal**".to_owned())),
            node(
                8,
                RenderInlineKind::Link(LinkInline {
                    destination: "https://example.com".to_owned(),
                    title: "Example".to_owned(),
                    children: vec![node(9, RenderInlineKind::Text("label".to_owned()))],
                    autolink: false,
                }),
            ),
            node(
                10,
                RenderInlineKind::Image(ImageInline {
                    destination: "photo.png".to_owned(),
                    title: String::new(),
                    alt: vec![node(11, RenderInlineKind::Text("替代 😀".to_owned()))],
                }),
            ),
            node(
                12,
                RenderInlineKind::Raw(RawInline {
                    kind: RawInlineKind::Html,
                    source: "<script>never()</script>".to_owned(),
                }),
            ),
        ];

        let presented = present_inlines(&inlines);
        assert_eq!(presented.len(), 7);
        assert!(matches!(
            presented[0].kind,
            PreviewInlineKind::Styled { .. }
        ));
        assert!(matches!(presented[1].kind, PreviewInlineKind::SoftBreak));
        assert!(matches!(presented[2].kind, PreviewInlineKind::HardBreak));
        assert!(matches!(
            presented[3].kind,
            PreviewInlineKind::InlineCode(_)
        ));
        assert!(matches!(presented[4].kind, PreviewInlineKind::Link { .. }));
        assert!(matches!(presented[5].kind, PreviewInlineKind::Image(_)));
        assert!(matches!(
            presented[6].kind,
            PreviewInlineKind::RawEscaped(_)
        ));
    }

    #[test]
    fn image_labels_reflect_awaiting_loading_and_failed_state() {
        let base = PreviewImagePlaceholder {
            node_id: id(1),
            alt_text: "示意图".to_owned(),
            destination: "image.png".to_owned(),
            title: String::new(),
            state: PreviewImageLoadState::AwaitingRequest,
        };
        assert_eq!(image_state_label(&base), "示意图");

        let mut loading = base.clone();
        loading.state = PreviewImageLoadState::Loading;
        assert_eq!(image_state_label(&loading), "Loading image: 示意图");

        let mut failed = base;
        failed.state = PreviewImageLoadState::Failed("not found".to_owned());
        assert_eq!(
            image_state_label(&failed),
            "Image unavailable: 示意图. not found"
        );
    }
}
