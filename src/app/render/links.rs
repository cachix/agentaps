use super::Workspace;
use crate::app::file_preview::FileTarget;
use gpui_kit::component::{
    WindowExt as _,
    highlighter::LanguageRegistry,
    notification::Notification,
    text::{
        InlineElement, InlineRenderContext, MarkdownExtensions, MarkdownNode, MarkdownParseContext,
        MarkdownPlugin, TextView,
    },
    tooltip::Tooltip,
};
use gpui_kit::{
    App, ClickEvent, MouseButton, SharedString, StatefulInteractiveElement, Window, div,
    prelude::*, px, rems,
};
use gpui_kit::{Context, ElementId, WeakEntity};
use markdown::{ParseOptions, mdast::Node};
use std::{cell::RefCell, collections::HashMap, sync::LazyLock};

#[cfg(test)]
use gpui_kit::base::TestSupportExt as _;

pub(super) fn conversation_markdown(preview: LinkPreview) -> MarkdownExtensions {
    static EXTENSIONS: LazyLock<MarkdownExtensions> = LazyLock::new(|| {
        // Keep the fence label and copied Markdown intact for common aliases.
        let registry = LanguageRegistry::singleton();
        for (alias, language) in [
            ("shell", "bash"),
            ("zsh", "bash"),
            ("jsx", "javascript"),
            ("patch", "diff"),
        ] {
            if let Some(grammar) = registry.language(language) {
                registry.register(alias, &grammar);
            }
        }
        MarkdownExtensions::default().plugin(crate::mermaid::Mermaid)
    });
    EXTENSIONS.clone().plugin(preview)
}

impl Workspace {
    pub(super) fn message_markdown(
        &self,
        id: impl Into<ElementId>,
        source: SharedString,
        agent_id: u64,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> TextView {
        let id = id.into();
        // Keep the derived Markdown only while this row is visible. A streaming
        // reply invalidates just the part whose source changed.
        let markdown = window.with_global_id(id.clone(), |id, window| {
            window.with_element_state(id, |previous: Option<(SharedString, SharedString)>, _| {
                let cached = previous
                    .filter(|(original, _)| original == &source)
                    .unwrap_or_else(|| {
                        let linked = link_paths(&source)
                            .map(SharedString::from)
                            .unwrap_or_else(|| source.clone());
                        (source, linked)
                    });
                (cached.1.clone(), cached)
            })
        });
        let preview = LinkPreview(Some((cx.entity().downgrade(), self.pane_id, agent_id)));
        TextView::markdown(id, markdown)
            .markdown_extensions(conversation_markdown(preview.clone()))
            .on_link_click(move |url, event, window, cx| preview.click(url, event, window, cx))
    }
}

#[derive(Clone, Default)]
pub(super) struct LinkPreview(Option<(WeakEntity<Workspace>, u64, u64)>);

impl LinkPreview {
    fn click(&self, url: &SharedString, event: &ClickEvent, window: &mut Window, cx: &mut App) {
        match event {
            ClickEvent::Mouse(click) if click.up.button == MouseButton::Right => {
                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(url.to_string()));
                window.push_notification(Notification::success("Link copied"), cx);
                return;
            }
            ClickEvent::Mouse(click)
                if matches!(click.up.button, MouseButton::Left | MouseButton::Middle) => {}
            ClickEvent::Keyboard(_) => {}
            ClickEvent::Touch(click) if !click.long_press => {}
            _ => return,
        }
        if let Some((workspace, pane, agent)) = &self.0
            && let Some(target) = FileTarget::parse(url)
        {
            workspace
                .update(cx, |this, cx| {
                    if this.activate_session_pane(*pane, *agent, cx) {
                        this.open_file(target, window, cx);
                    }
                })
                .ok();
        } else {
            cx.open_url(url);
        }
    }
}

struct Link {
    destination: SharedString,
    markdown: SharedString,
}

impl MarkdownPlugin for LinkPreview {
    fn name(&self) -> &str {
        "conversation-link"
    }

    fn parse(&self, node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        if !matches!(node, Node::Link(_) | Node::LinkReference(_)) {
            return None;
        }
        let source = cx.node_source(node)?;
        let (destination, markdown): (SharedString, SharedString) = match node {
            Node::Link(link) => (link.url.clone().into(), source.into()),
            Node::LinkReference(link) => {
                let destination = link_destination(cx.source(), &link.identifier)?;
                let start = node.position()?.start.offset;
                let end = link.children.last()?.position()?.end.offset;
                let label = source.get(1..end.checked_sub(start)?)?;
                let escaped = destination
                    .replace('\\', "\\\\")
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                (destination, format!("[{label}](<{escaped}>)").into())
            }
            _ => return None,
        };
        if destination.is_empty() {
            return None;
        }
        Some(
            MarkdownNode::new(
                self.name().to_owned(),
                Link {
                    destination,
                    markdown,
                },
            )
            .text(
                node.to_string()
                    .replace("\r\n", " ")
                    .replace(['\r', '\n'], " "),
            )
            .markdown(source),
        )
    }

    fn render_inline(
        &self,
        node: &MarkdownNode,
        _: &InlineRenderContext,
        window: &mut Window,
        _: &mut App,
    ) -> Option<InlineElement> {
        let link = node.data::<Link>()?;
        let preview = self.clone();
        let destination = link.destination.clone();
        // Let long labels wrap inside the inline element.
        let max_width =
            (window.viewport_size().width * 0.6).min(rems(24.).to_pixels(window.rem_size()));
        let trigger = div()
            .id("link-preview")
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .max_w(max_width)
            .tooltip(move |window, cx| {
                let destination = destination.clone();
                let width = (window.viewport_size().width - px(48.))
                    .max(px(1.))
                    .min(rems(32.).to_pixels(window.rem_size()));
                Tooltip::element(move |_, _| {
                    let text = div()
                        .id("link-destination")
                        .role(gpui_kit::accesskit::Role::Label)
                        .aria_label(destination.clone())
                        .max_w(width)
                        .whitespace_normal()
                        .child(destination.clone());
                    #[cfg(test)]
                    let text = text.test_support();
                    text
                })
                .build(window, cx)
            })
            .child(
                TextView::markdown("link-label", link.markdown.clone())
                    .selectable(false)
                    .on_link_click(move |url, event, window, cx| {
                        preview.click(url, event, window, cx)
                    }),
            );
        #[cfg(test)]
        let trigger = trigger
            .test_support()
            .aria_label(node.accessibility_name().to_owned());
        Some(InlineElement::new(trigger))
    }
}

// Wrap only prose and standalone inline code. Keeping the original label intact
// preserves Markdown formatting and leaves links, images and fenced code alone.
fn link_paths(source: &str) -> Option<String> {
    if !may_contain_path(source) {
        return None;
    }
    let mut options = ParseOptions::gfm();
    options.constructs.math_text = true;
    options.constructs.math_flow = true;
    let root = markdown::to_mdast(source, &options).ok()?;
    let mut linked = String::new();
    let mut from = 0;
    visit_paths(&root, source, &mut |range, path| {
        linked.push_str(&source[from..range.start]);
        linked.push('[');
        linked.push_str(&source[range.clone()]);
        linked.push_str("](<");
        linked.push_str(&path.replace('\\', "\\\\").replace('&', "&amp;"));
        linked.push_str(">)");
        from = range.end;
    });
    if from == 0 {
        return None;
    }
    linked.push_str(&source[from..]);
    Some(linked)
}

fn visit_paths(node: &Node, source: &str, add: &mut impl FnMut(std::ops::Range<usize>, &str)) {
    static TOKEN: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r#"[^\s`"'<>\[\](){},;|]+"#).unwrap());
    match node {
        Node::Text(_) => {
            let Some(pos) = node.position() else { return };
            let start = pos.start.offset;
            for token in TOKEN.find_iter(&source[start..pos.end.offset]) {
                let label = token.as_str().trim_end_matches(['.', ':', '!', '?']);
                if let Some(path) = path_candidate(label, false) {
                    let offset = start + token.start();
                    add(offset..offset + label.len(), path);
                }
            }
        }
        Node::InlineCode(code) => {
            if let Some(pos) = node.position()
                && let Some(path) = path_candidate(&code.value, true)
            {
                add(pos.start.offset..pos.end.offset, path);
            }
        }
        Node::Link(_) | Node::LinkReference(_) => {}
        _ => {
            if let Some(children) = node.children() {
                for child in children {
                    visit_paths(child, source, add);
                }
            }
        }
    }
}

fn may_contain_path(text: &str) -> bool {
    static HINT: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"[/\\@]|\.\w|\b(?:Makefile|Dockerfile|LICENSE|README)\b").unwrap()
    });
    HINT.is_match(text)
}

fn path_candidate(label: &str, inline: bool) -> Option<&str> {
    let destination = label.strip_prefix('@').unwrap_or(label);
    if !may_contain_path(label)
        || destination.contains(['@', '<', '>', '\n', '\r', '=', '*', '|', '?', '`'])
        || destination.starts_with('-')
        || destination.ends_with(['/', '\\'])
        || destination.split(['/', '\\']).next()?.contains(' ')
    {
        return None;
    }
    let path = FileTarget::parse(destination)?.path;
    let name = path.rsplit(['/', '\\']).next()?;
    // Require a recognizable filename for ambiguous tokens like "e.g",
    // "self.field" or "and/or". Explicit paths can use any extension.
    static FILENAME: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?i)(?:^Makefile|^Dockerfile|^LICENSE|^README|^\.[\w.-]+|",
            r"\.(?:rs|toml|lock|md|mdx|txt|rst|jsonc?|ya?ml|nix|sh|bash|zsh|fish|",
            r"c|h|cc|cpp|hpp|cs|go|java|kt|swift|pyi?|rb|php|lua|sql|zig|exs?|",
            r"[mc]?[jt]sx?|vue|svelte|html?|s?css|xml|svg|ini|cfg|conf|env|log|",
            r"csv|tsv|diff|patch|proto|gradle|mod|sum|dart|scala|tf|cmake))$"
        ))
        .unwrap()
    });
    let nested = path.contains(['/', '\\']);
    (label.starts_with('@')
        || FILENAME.is_match(name)
        || (nested
            && (inline
                || name.contains('.')
                || path.starts_with(['.', '~'])
                || path.matches(['/', '\\']).count() > 1)))
        .then_some(destination)
}

fn link_destination(source: &str, identifier: &str) -> Option<SharedString> {
    // The extension receives one node at a time. Cache the definitions for the
    // current parse so a document with many reference links is only walked once.
    #[derive(Default)]
    struct Definitions {
        source: String,
        links: HashMap<String, SharedString>,
    }
    thread_local! {
        static DEFINITIONS: RefCell<Definitions> = RefCell::default();
    }
    fn collect(node: Node, links: &mut HashMap<String, SharedString>) {
        match node {
            Node::Definition(definition) => {
                links.insert(definition.identifier, definition.url.into());
            }
            mut node => {
                if let Some(children) = node.children_mut() {
                    for child in std::mem::take(children) {
                        collect(child, links);
                    }
                }
            }
        }
    }
    DEFINITIONS.with_borrow_mut(|definitions| {
        if definitions.source != source {
            definitions.source.clear();
            definitions.source.push_str(source);
            definitions.links.clear();
            let mut options = ParseOptions::gfm();
            options.constructs.math_text = true;
            options.constructs.math_flow = true;
            if let Ok(root) = markdown::to_mdast(source, &options) {
                collect(root, &mut definitions.links);
            }
        }
        definitions.links.get(identifier).cloned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{
        Context, Render, TestAppContext, VisualTestContext, WindowOptions, point, size,
    };
    use std::time::Duration;

    #[test]
    fn paths_in_prose_mentions_and_inline_code_keep_their_labels() {
        let source =
            "Read @src/app.rs, (Cargo.toml) and `docs/my file.md#L7`. See /tmp/out.txt:12:3.";
        let linked = link_paths(source).unwrap();
        assert_eq!(
            linked,
            "Read [@src/app.rs](<src/app.rs>), ([Cargo.toml](<Cargo.toml>)) and [`docs/my file.md#L7`](<docs/my file.md#L7>). See [/tmp/out.txt:12:3](</tmp/out.txt:12:3>)."
        );
        assert_eq!(link_paths(&linked), None);
    }

    #[test]
    fn paths_leave_code_blocks_existing_links_and_urls_untouched() {
        let source = "[src/a.rs](src/b.rs) [README.md][readme] ![logo.png](image.png)\n\n[readme]: README.md\n\nhttps://example.org/a.rs and me@example.org and `cat src/a.rs`\n\n```rust\n// src/a.rs\n```";
        assert_eq!(link_paths(source), None);
        assert_eq!(
            link_paths("Use e.g. `self.value`, `1.2.3` and/or `foo.bar()`."),
            None
        );
    }

    const SKILL: &str = "agentaps://skills/agentaps/SKILL.md";

    struct Conversation(String);

    impl Render for Conversation {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().p_3().child(
                TextView::markdown("message", self.0.clone())
                    .markdown_extensions(conversation_markdown(LinkPreview::default())),
            )
        }
    }

    #[gpui_kit::test]
    fn conversation_renders_a_mermaid_fence_within_the_available_width(cx: &mut TestAppContext) {
        let message =
            "```mermaid\nflowchart LR\nA[Start] --> B[Next] --> C[Finish]\n```".to_owned();
        let (window, _) = cx.update(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|_| Conversation(message))
            })
            .unwrap()
        });
        let cx = &mut VisualTestContext::from_window(window, cx);
        cx.simulate_resize(size(px(180.), px(260.)));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = cx.debug_bounds("mermaid-diagram").expect("Mermaid diagram");
        assert!(bounds.right() < px(180.));
        assert!(bounds.size.width > px(100.));
        assert!(bounds.size.height > px(10.));
    }

    #[gpui_kit::test]
    fn hovering_a_conversation_link_shows_its_full_destination(cx: &mut TestAppContext) {
        let reference = format!(
            "https://example.com/docs?q={}&format=full#details",
            "abcdef".repeat(30)
        );
        let message = format!("[Skill]({SKILL}) and [Reference][docs]\n\n[docs]: {reference}");
        cx.update(gpui_kit::init);
        for (label, expected) in [("Skill", SKILL), ("Reference", reference.as_str())] {
            // A copy confirmation in one case can intercept clicks in the next.
            let (window, _) = cx.update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                    cx.new(|_| Conversation(message.clone()))
                })
                .unwrap()
            });
            let cx = &mut VisualTestContext::from_window(window, cx);
            cx.simulate_resize(size(px(480.), px(260.)));
            cx.run_until_parked();

            let position = cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                gpui_kit::base::test_support::snapshots(window)
                    .iter()
                    .find(|element| element.label() == Some(label))
                    .expect("visible link label")
                    .bounds()
                    .center()
            });
            cx.update(|window, cx| window.simulate_mouse_move(position, cx));
            cx.dispatcher.advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                let snapshots = gpui_kit::base::test_support::snapshots(window);
                let tooltip = snapshots
                    .iter()
                    .find(|element| element.label() == Some(expected) && element.visible())
                    .expect("visible full destination");
                assert!(tooltip.bounds().right() <= window.viewport_size().width);
                if label == "Reference" {
                    assert!(tooltip.bounds().size.height > px(24.));
                }
            });
            cx.simulate_mouse_down(position, MouseButton::Right, Default::default());
            cx.simulate_mouse_up(position, MouseButton::Right, Default::default());
            assert_eq!(
                cx.read_from_clipboard()
                    .and_then(|item| item.text())
                    .as_deref(),
                Some(expected)
            );
            cx.update(|window, cx| window.simulate_mouse_move(point(px(2.), px(2.)), cx));
            cx.update(|window, cx| {
                window.draw(cx).clear(cx);
                assert!(
                    !gpui_kit::base::test_support::snapshots(window)
                        .iter()
                        .any(|element| { element.label() == Some(expected) && element.visible() })
                );
            });
            cx.update(|window, _| window.remove_window());
        }
    }
}
