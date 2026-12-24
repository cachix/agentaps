//! Split large Markdown replies into independently measurable chat rows.
use gpui_kit::SharedString;
use markdown::{ParseOptions, mdast::Node};

// Leave space for the next block before GPUI's 4 KiB synchronous layout limit.
const PART_BYTES: usize = 2048;
pub(super) const SPLIT_AT: usize = 3072;

// Each continuation reopens the original fence for TextView only. The parser
// accepts an unterminated fence, so no artificial closing line is needed.
pub(super) struct Part {
    pub(super) markdown: SharedString,
    prefix: usize,
    pub(super) continues: bool,
}

impl Part {
    fn new(opener: &str, source: &str, continues: bool) -> Self {
        Self {
            markdown: format!("{opener}{source}").into(),
            prefix: opener.len(),
            continues,
        }
    }

    fn source(&self) -> &str {
        &self.markdown[self.prefix..]
    }

    pub(super) fn continuation(&self) -> bool {
        self.prefix != 0
    }
}

#[derive(Default)]
pub(super) struct Reply {
    pub(super) parts: Vec<Part>,
    signature: Option<u64>,
    next_check: usize,
}

impl Reply {
    pub(super) fn update(&mut self, text: &str, signature: u64) {
        if self.signature == Some(signature) {
            return;
        }
        self.signature = Some(signature);

        // Reuse finished blocks on append. A replacement or truncation can
        // change the Markdown structure even before the first changed byte.
        let appended = self
            .parts
            .iter()
            .try_fold(text, |rest, part| rest.strip_prefix(part.source()));
        let mut tail = if let Some(delta) = appended
            && let Some(last) = self.parts.pop()
        {
            Part {
                markdown: format!("{}{delta}", last.markdown).into(),
                ..last
            }
        } else {
            self.parts.clear();
            self.next_check = 0;
            Part::new("", text, false)
        };

        // Check a possible closing fence before applying continuation styling
        // to what might now be a separate Markdown block.
        let source = tail.source();
        let closing = tail.continuation() && (source.contains("```") || source.contains("~~~"));
        let references = !self.parts.is_empty() && !tail.continuation() && source.contains("]:");
        if tail.markdown.len() >= self.next_check.max(SPLIT_AT) || closing || references {
            let mut options = ParseOptions::gfm();
            options.constructs.math_flow = true;
            options.constructs.math_text = true;
            if let Ok(Node::Root(root)) = markdown::to_mdast(&tail.markdown, &options) {
                // A definition can resolve links or footnotes anywhere. A
                // literal "]:" inside a code block has no such effect.
                if source.contains("]:") && root.children.iter().any(has_definition) {
                    self.parts.clear();
                    tail = Part::new("", text, false);
                } else {
                    tail = self.split(tail, &root.children);
                }
            }
            // Avoid reparsing an indivisible block on every streamed token.
            let remaining = tail.markdown.len();
            self.next_check = remaining + (remaining / 2).max(SPLIT_AT - PART_BYTES);
        }
        self.parts.push(tail);
    }

    fn split(&mut self, tail: Part, nodes: &[Node]) -> Part {
        let text = tail.markdown.as_str();
        let mut start = 0;
        let mut opener = &text[..tail.prefix];
        for (i, node) in nodes.iter().enumerate() {
            let Some(pos) = node.position() else { continue };
            if pos.start.column != 1 {
                continue;
            }
            let at = pos.start.offset;
            let block = &text[at..pos.end.offset];
            if let Node::Code(code) = node
                && (block.len() >= 2 * PART_BYTES || !opener.is_empty())
                && block.starts_with(['`', '~'])
                && !code
                    .lang
                    .as_deref()
                    .is_some_and(|lang| lang.eq_ignore_ascii_case("mermaid"))
                && let Some(header) = block.split_inclusive('\n').next()
            {
                if at > start {
                    self.parts.push(Part::new("", &text[start..at], false));
                    start = at;
                } else if !opener.is_empty() {
                    start += opener.len();
                }

                // Keep the last code line with the possible closing delimiter.
                let mut offset = at + header.len();
                for line in block[header.len()..].split_inclusive('\n') {
                    if offset >= start + PART_BYTES && offset + line.len() < pos.end.offset {
                        self.parts
                            .push(Part::new(opener, &text[start..offset], true));
                        start = offset;
                        opener = header;
                    }
                    offset += line.len();
                }
                if let Some(next) = nodes.get(i + 1).and_then(Node::position) {
                    // Include blank lines, leaving any indentation on the next block.
                    let end = text[pos.end.offset..next.start.offset]
                        .rfind(['\r', '\n'])
                        .map_or(pos.end.offset, |i| pos.end.offset + i + 1);
                    self.parts.push(Part::new(opener, &text[start..end], false));
                    start = end;
                    opener = "";
                }
            } else if i + 1 < nodes.len() && at >= start + PART_BYTES {
                // Leave the unfinished last block and its predecessor together.
                self.parts.push(Part::new("", &text[start..at], false));
                start = at;
            }
        }
        if start == 0 {
            tail
        } else {
            Part::new(opener, &text[start..], false)
        }
    }
}

fn has_definition(node: &Node) -> bool {
    matches!(node, Node::Definition(_) | Node::FootnoteDefinition(_))
        || node
            .children()
            .is_some_and(|children| children.iter().any(has_definition))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_reuses_finished_parts_and_preserves_every_byte() {
        let mut reply = Reply::default();
        let mut text = "**Paragraph** with a 🦀.\n\n".repeat(400);
        reply.update(&text, 1);
        assert!(reply.parts.len() > 2);
        let first = reply.parts[0].markdown.clone();
        for i in 2..=10 {
            text.push_str(&"Another paragraph.\n\n".repeat(55));
            reply.update(&text, i);
            assert_eq!(reply.parts[0].markdown.as_ptr(), first.as_ptr());
            assert!(reply.parts.iter().all(|part| part.markdown.len() <= 4096));
            assert_eq!(
                reply.parts.iter().map(|p| p.source()).collect::<String>(),
                text
            );
        }
        let replacement = "Replacement.\n\n".repeat(400);
        reply.update(&replacement, 11);
        assert_eq!(
            reply.parts.iter().map(|p| p.source()).collect::<String>(),
            replacement
        );
    }

    #[test]
    fn streaming_fence_reuses_rows_and_reopens_only_for_display() {
        let mut reply = Reply::default();
        let body = "let crab = '🦀'; // ]:\r\n\r\n".repeat(300);
        let mut text = format!("Before\n\n~~~~rust example\r\n{body}");
        reply.update(&text, 1);
        assert!(reply.parts.len() > 3);
        let first = reply.parts[1].markdown.clone();
        for (i, delta) in [body.as_str(), "~~~\r\n", "~~", "~~", "\r\n\r\nAfter."]
            .iter()
            .enumerate()
        {
            text.push_str(delta);
            reply.update(&text, i as u64 + 2);
            assert_eq!(reply.parts[1].markdown.as_ptr(), first.as_ptr());
            assert_eq!(
                reply.parts.iter().map(Part::source).collect::<String>(),
                text
            );
        }
        assert_eq!(reply.parts[0].source(), "Before\n\n");
        assert_eq!(reply.parts.last().unwrap().source(), "After.");
        let sections = &reply.parts[1..reply.parts.len() - 1];
        let mut lines = Vec::new();
        for (i, section) in sections.iter().enumerate() {
            assert_eq!(section.continuation(), i > 0);
            assert_eq!(section.continues, i + 1 < sections.len());
            assert!(section.markdown.len() < 4096);
            let Node::Root(root) =
                markdown::to_mdast(&section.markdown, &ParseOptions::gfm()).unwrap()
            else {
                panic!()
            };
            let [Node::Code(code)] = root.children.as_slice() else {
                panic!()
            };
            assert_eq!(code.lang.as_deref(), Some("rust"));
            lines.push(code.value.clone());
        }
        assert_eq!(lines.join("\r\n"), format!("{body}{body}~~~"));
    }

    #[test]
    fn consecutive_fences_keep_their_own_headers_and_leave_diagrams_whole() {
        let mut reply = Reply::default();
        let body = "  text\n".repeat(900);
        let diagram = format!("```Mermaid\n{body}```");
        let text = format!("````md\n{body}```\n````\n```rs\n{body}```\n\n{diagram}");
        reply.update(&text, 1);
        assert_eq!(
            reply.parts.iter().map(Part::source).collect::<String>(),
            text
        );
        assert!(
            reply
                .parts
                .iter()
                .any(|p| p.continuation() && p.markdown.starts_with("````md\n"))
        );
        assert!(
            reply
                .parts
                .iter()
                .any(|p| p.continuation() && p.markdown.starts_with("```rs\n"))
        );
        assert_eq!(reply.parts.last().unwrap().source(), diagram);
        assert!(reply.parts.iter().all(|p| !p.source().trim().is_empty()));
    }

    #[test]
    fn markdown_containers_stay_whole_and_late_definitions_resolve() {
        let mut reply = Reply::default();
        let fence = format!("```rust\n{}```", "let x = 1;\n\n".repeat(300));
        let list = "- One\n\n  Another paragraph.\n\n".repeat(120);
        let table = format!("| A | B |\n| - | - |\n{}", "| 1 | 2 |\n".repeat(350));
        let mut text = format!("[link][id]\n\n{fence}\n\n{list}\n\n{table}\n\nLast.\n\nEnd.");
        reply.update(&text, 1);
        assert!(reply.parts.len() > 1);
        for block in [&fence, &list, &table] {
            assert!(
                reply
                    .parts
                    .iter()
                    .any(|part| part.source().contains(block.as_str()))
            );
        }
        text.push_str("\n\n[id]: https://example.org");
        reply.update(&text, 2);
        assert_eq!(reply.parts.len(), 1);
        assert_eq!(reply.parts[0].source(), text);
    }
}
