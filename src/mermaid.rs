use gpui_kit::component::{
    ActiveTheme as _,
    text::{MarkdownNode, MarkdownParseContext, MarkdownPlugin, TextView, markdown_ast::Node},
};
use gpui_kit::{App, RenderImage, SharedString, Window, div, img, prelude::*, px};
use std::{
    hash::{BuildHasher, RandomState},
    sync::{Arc, LazyLock},
};

const MAX_SOURCE_BYTES: usize = 32 * 1024;

pub(crate) struct Mermaid;

struct DiagramImage {
    image: Arc<RenderImage>,
    width: f32,
    aspect_ratio: f32,
}

impl MarkdownPlugin for Mermaid {
    fn name(&self) -> &str {
        "mermaid"
    }

    fn is_block(&self) -> bool {
        true
    }

    fn parse(&self, node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let Node::Code(code) = node else {
            return None;
        };
        if !code.lang.as_deref()?.eq_ignore_ascii_case("mermaid")
            || code.value.trim().is_empty()
            || code.value.len() > MAX_SOURCE_BYTES
        {
            return None;
        }

        // Markdown also reports an unterminated fence as a code block. Wait for
        // its closing line before starting work on a streaming reply.
        let (opening, closing) = fence_lines(cx.node_source(node)?, &code.value)?;
        let source: SharedString = code.value.clone().into();
        Some(
            MarkdownNode::new(self.name(), source.clone())
                .text(source)
                .markdown(format!("{opening}\n{}\n{closing}", code.value)),
        )
    }

    fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut App) -> impl IntoElement {
        static HASHER: LazyLock<RandomState> = LazyLock::new(RandomState::new);
        let source = node.data::<SharedString>().expect("Mermaid source");
        let dark = cx.theme().mode.is_dark();
        let start = node.source_range().map_or(0, |span| span.start);
        let key = HASHER.hash_one((start, source, dark));
        let state = window.use_keyed_state(("mermaid", key), cx, |_, cx| {
            let source = source.clone();
            #[cfg(not(target_arch = "wasm32"))]
            let task = cx.background_spawn(async move {
                decode_diagram(&crate::mermaid_render::render_png(&source, dark).ok()?)
            });
            #[cfg(target_arch = "wasm32")]
            let task = async move {
                let bytes = crate::browser::renderMermaid(&source, dark).await.ok()?;
                decode_diagram(&bytes.to_vec())
            };
            cx.spawn(async move |entity, cx| {
                if let Some(image) = task.await {
                    entity
                        .update(cx, |state, cx| {
                            *state = Some(image);
                            cx.notify();
                        })
                        .ok();
                }
            })
            .detach();
            None::<DiagramImage>
        });

        if let Some(diagram) = state.read(cx) {
            div()
                .id(("mermaid-diagram", key))
                .debug_selector(|| "mermaid-diagram".to_owned())
                .role(gpui_kit::accesskit::Role::Image)
                .aria_label("Mermaid diagram")
                .w(px(diagram.width))
                .max_w_full()
                .aspect_ratio(diagram.aspect_ratio)
                .child(img(diagram.image.clone()).size_full())
                .into_any_element()
        } else {
            TextView::markdown(("mermaid-source", key), node.as_markdown().to_owned())
                .selectable(false)
                .into_any_element()
        }
    }
}

fn fence_lines<'a>(source: &'a str, body: &str) -> Option<(&'a str, &'a str)> {
    // Both delimiter lines are outside the parsed code, even inside lists and quotes.
    if line_breaks(source) != line_breaks(body) + 2 {
        return None;
    }
    let (opening, _) = source.split_once(['\r', '\n'])?;
    let (_, closing) = source.rsplit_once(['\r', '\n'])?;
    let marker = opening.chars().next()?;
    let closing = closing.trim_start_matches([' ', '\t', '>']).trim_end();
    let minimum = opening.chars().take_while(|&ch| ch == marker).count();
    (matches!(marker, '`' | '~')
        && closing.len() >= minimum
        && closing.chars().all(|ch| ch == marker))
    .then_some((opening, closing))
}

fn line_breaks(text: &str) -> usize {
    text.bytes()
        .zip(text.bytes().skip(1).chain([0]))
        .filter(|&(byte, next)| byte == b'\n' || (byte == b'\r' && next != b'\n'))
        .count()
}

fn decode_diagram(png: &[u8]) -> Option<DiagramImage> {
    let mut buffer = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .ok()?
        .into_rgba8();
    let (width, height) = buffer.dimensions();
    for pixel in buffer.chunks_exact_mut(4) {
        // GPUI textures use BGRA.
        pixel.swap(0, 2);
    }
    Some(DiagramImage {
        image: Arc::new(RenderImage::new([image::Frame::new(buffer)])),
        // The renderer exports at twice the display resolution.
        width: width as f32 / 2.0,
        aspect_ratio: width as f32 / height as f32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mermaid_render::render_png;

    fn render_diagram(source: &str, dark: bool) -> DiagramImage {
        let png = render_png(source, dark).unwrap_or_else(|error| {
            panic!("Mermaid rendering failed for {source:?} with dark={dark}: {error:?}")
        });
        decode_diagram(&png).expect("Mermaid output is a valid PNG")
    }

    #[test]
    fn renders_flowcharts_and_sequence_diagrams() {
        for dark in [false, true] {
            for source in [
                "flowchart LR\n  A[Start] --> B[Finish]",
                "sequenceDiagram\n  Client->>Server: Request\n  Server-->>Client: Reply",
            ] {
                let diagram = render_diagram(source, dark);
                assert!(diagram.width > 0.0);
                assert!(diagram.aspect_ratio > 0.0);
                assert!(
                    diagram
                        .image
                        .as_bytes(0)
                        .unwrap()
                        .iter()
                        .any(|&byte| byte != 0)
                );
            }
        }
        assert!(render_png("invalid Mermaid source", false).is_err());

        let start = render_diagram("flowchart LR\nA[Start] --> B[Finish]", false);
        let ready = render_diagram("flowchart LR\nA[Ready] --> B[Finish]", false);
        assert_ne!(start.image.as_bytes(0), ready.image.as_bytes(0));
    }

    #[test]
    fn distinguishes_closed_fences_from_streamed_code() {
        for (markdown, closed) in [
            ("```mermaid\nflowchart LR\nA-->B\n```", true),
            ("~~~Mermaid\r\nflowchart LR\r\nA-->B\r\n\r\n~~~~", true),
            ("```mermaid\rflowchart LR\rA-->B\r```", true),
            ("> ```mermaid\n> flowchart LR\n> A-->B\n> ```", true),
            ("```mermaid\nflowchart LR\nA-->B\n", false),
            ("```mermaid\nflowchart LR\nA-->B\n> ```", false),
            ("```mermaid\nflowchart LR\nA-->B\n    ```", false),
        ] {
            let root = markdown::to_mdast(markdown, &markdown::ParseOptions::gfm()).unwrap();
            let mut node = &root.children().unwrap()[0];
            if let Node::Blockquote(quote) = node {
                node = &quote.children[0];
            }
            let Node::Code(code) = node else {
                panic!("expected a Markdown code block");
            };
            let span = code.position.as_ref().unwrap();
            let raw = &markdown[span.start.offset..span.end.offset];
            assert_eq!(fence_lines(raw, &code.value).is_some(), closed, "{raw:?}");
        }
    }
}
