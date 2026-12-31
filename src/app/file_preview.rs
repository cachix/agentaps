use super::*;
use gpui_kit::component::input::{Editor, EditorState, Rope, RopeExt};
use gpui_kit::{Div, PromptButton, PromptLevel};
use regex::Regex;
use std::{
    io::{Read, Write},
    sync::LazyLock,
};

mod changes;

pub(super) struct FilePreview {
    path: PathBuf,
    content: Option<Result<Document, String>>,
    // Replacing or closing the preview cancels delivery of the previous read.
    _load: gpui_kit::Task<()>,
}

struct Document {
    editor: Entity<EditorState>,
    target: PathBuf,
    saved: Rope,
    changes: changes::Changes,
    dirty: bool,
    saving: bool,
    confirming: bool,
    error: Option<String>,
    _subscription: Subscription,
}

impl FilePreview {
    fn document(&self) -> Option<&Document> {
        self.content.as_ref()?.as_ref().ok()
    }

    fn document_mut(&mut self) -> Option<&mut Document> {
        self.content.as_mut()?.as_mut().ok()
    }

    pub(super) fn editor(&self) -> Option<&Entity<EditorState>> {
        Some(&self.document()?.editor)
    }

    fn pinned(&self) -> bool {
        self.document()
            .is_some_and(|doc| doc.dirty || doc.saving || doc.confirming)
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct FileTarget<'a> {
    pub(super) path: &'a str,
    line: Option<usize>,
    column: Option<usize>,
}

impl<'a> FileTarget<'a> {
    pub(super) fn parse(destination: &'a str) -> Option<Self> {
        static LOCATION: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?::([0-9]+)(?::([0-9]+))?|#L([0-9]+)(?:C([0-9]+))?(?:-L?[0-9]+)?)$")
                .unwrap()
        });
        let mut path = destination;
        let mut line = None;
        let mut column = None;
        if let Some(location) = LOCATION.captures(destination) {
            path = &destination[..location.get(0)?.start()];
            let number = |i| {
                location
                    .get(i)?
                    .as_str()
                    .parse::<usize>()
                    .ok()?
                    .checked_sub(1)
            };
            line = number(1).or_else(|| number(3));
            column = number(2).or_else(|| number(4));
        }
        if path.is_empty() || path.starts_with(['#', '?']) || path.starts_with("//") {
            return None;
        }
        if !Path::new(path).is_absolute()
            && let Ok(url) = url::Url::parse(path)
            && url.scheme() != "file"
        {
            return None;
        }
        Some(Self { path, line, column })
    }

    fn resolve(&self, root: &Path) -> Option<PathBuf> {
        if let Some(relative) = self.path.strip_prefix("~/") {
            return Some(std::env::home_dir()?.join(relative));
        }
        if Path::new(self.path).is_absolute() && !self.path.contains('%') {
            return Some(self.path.into());
        }
        url::Url::from_directory_path(root)
            .ok()?
            .join(self.path)
            .ok()?
            .to_file_path()
            .ok()
    }
}

const LIMIT: u64 = 4 * 1024 * 1024;

fn read_text(path: &Path) -> Result<String, String> {
    const TOO_LARGE: &str = "This file exceeds the 4 MiB preview limit.";
    let metadata = path.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err("Only regular files can be previewed.".into());
    }
    if metadata.len() > LIMIT {
        return Err(TOO_LARGE.into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err(TOO_LARGE.into());
    }
    let binary = "Only UTF-8 text files can be previewed.";
    if bytes.contains(&0) {
        return Err(binary.into());
    }
    String::from_utf8(bytes).map_err(|_| binary.into())
}

// Write beside the resolved target so an interrupted save leaves the old file
// intact and opening a symlink never replaces the link itself.
fn save_text(path: &Path, target: &Path, saved: &Rope, updated: &Rope) -> anyhow::Result<()> {
    anyhow::ensure!(
        updated.len() as u64 <= LIMIT,
        "The file exceeds the 4 MiB limit."
    );
    let directory = target
        .parent()
        .ok_or_else(|| anyhow::anyhow!("Missing parent directory"))?;
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    for chunk in updated.chunks() {
        anyhow::ensure!(!chunk.contains('\0'), "The file contains a NUL character.");
        temporary.write_all(chunk.as_bytes())?;
    }
    temporary.as_file().sync_all()?;
    // Check immediately before replacing. The agent may have edited the file
    // while the editor was open or while the temporary file was being written.
    anyhow::ensure!(
        path.canonicalize()? == target && read_text(target).map_err(anyhow::Error::msg)? == *saved,
        "The file changed on disk. Checking the latest version…"
    );
    let permissions = target.metadata()?.permissions();
    anyhow::ensure!(!permissions.readonly(), "The file is read-only.");
    std::fs::OpenOptions::new().write(true).open(target)?;
    temporary.as_file().set_permissions(permissions)?;
    temporary.persist(target)?;
    Ok(())
}

fn select_location(
    editor: &mut EditorState,
    line: usize,
    column: Option<usize>,
    cx: &mut Context<EditorState>,
) {
    let text = editor.text();
    let row = line.min(text.lines_len().saturating_sub(1));
    let start = text.line_start_offset(row);
    let content = text.slice_line(row);
    let range = match column {
        Some(column) => {
            let offset = start + content.char_to_byte_idx(column.min(content.len_chars()));
            offset..offset
        }
        None => start..text.line_end_offset(row),
    };
    editor.set_selected_range(range, cx);
}

fn language(path: &Path) -> String {
    let extension = path
        .extension()
        .or_else(|| path.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "rs" => "rust",
        "sh" | "zsh" => "bash",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        "py" | "pyi" => "python",
        "rb" => "ruby",
        "md" | "mdx" => "markdown",
        "yml" => "yaml",
        "cc" | "hpp" | "cxx" => "cpp",
        "h" => "c",
        "cs" => "csharp",
        "makefile" => "make",
        _ => return extension,
    }
    .into()
}

impl Workspace {
    fn open_document_mut(&mut self) -> Option<&mut Document> {
        self.file_preview.as_mut()?.document_mut()
    }

    pub(super) fn open_file(
        &mut self,
        target: FileTarget<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.view.displayed_session() else {
            return;
        };
        let project = &self.projects[session.project_index];
        if project.ssh_host.is_some() {
            self.notice = Some(Notice::Info(
                "File previews are available for local projects only.".into(),
            ));
            cx.notify();
            return;
        }
        let Some(path) = target.resolve(&project.path) else {
            self.notice = Some(Notice::Error("Could not resolve this file path.".into()));
            cx.notify();
            return;
        };
        let line = target.line;
        let column = target.column;
        if let Some(preview) = &self.file_preview
            && preview.path == path
            && preview.pinned()
            && let Some(editor) = preview.editor()
        {
            if let Some(line) = line {
                editor.update(cx, |editor, cx| select_location(editor, line, column, cx));
            }
            return;
        }
        if !self.can_replace_file(cx) {
            return;
        }
        let source = path.clone();
        let read = cx.background_executor().spawn(async move {
            let target = source.canonicalize().map_err(|error| error.to_string())?;
            read_text(&target).map(|text| (target, text))
        });
        let load = cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            this.update_in(cx, |this, window, cx| {
                let Some(preview) = &mut this.file_preview else {
                    return;
                };
                preview.content = Some(result.map(|(target, text)| {
                    let editor = cx.new(|cx| {
                        let mut editor = EditorState::new(window, cx)
                            .language(language(&preview.path))
                            .default_value(text);
                        if let Some(line) = line {
                            select_location(&mut editor, line, column, cx);
                        }
                        editor
                    });
                    let subscription = cx.subscribe(&editor, |this, editor, event, cx| {
                        if matches!(event, InputEvent::Change)
                            && let Some(doc) = this.open_document_mut()
                            && doc.editor == editor
                        {
                            doc.edited(cx);
                            cx.notify();
                        }
                    });
                    Document {
                        saved: editor.read(cx).text().clone(),
                        changes: changes::Changes::default(),
                        editor,
                        target,
                        dirty: false,
                        saving: false,
                        confirming: false,
                        error: None,
                        _subscription: subscription,
                    }
                }));
                cx.notify();
            })
            .ok();
        });
        self.file_preview = Some(FilePreview {
            path,
            content: None,
            _load: load,
        });
        cx.notify();
    }

    pub(super) fn file_editor_focused(&self, window: &Window, cx: &App) -> bool {
        self.file_preview
            .as_ref()
            .and_then(FilePreview::editor)
            .is_some_and(|editor| editor.read(cx).focus_handle(cx).is_focused(window))
    }

    pub(super) fn clear_clean_file(&mut self) {
        if !self.file_preview.as_ref().is_some_and(FilePreview::pinned) {
            self.file_preview = None;
        }
    }

    pub(super) fn can_replace_file(&mut self, cx: &mut Context<Self>) -> bool {
        if self.file_preview.as_ref().is_some_and(FilePreview::pinned) {
            self.notice = Some(Notice::Info("Save or close the open file first.".into()));
            cx.notify();
            return false;
        }
        true
    }

    pub(super) fn save_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preview) = &mut self.file_preview else {
            return;
        };
        let path = preview.path.clone();
        let Some(doc) = preview.document_mut() else {
            return;
        };
        if !doc.dirty || doc.saving || doc.confirming || doc.changes.conflict.is_some() {
            return;
        }
        doc.changes.checking = None;
        doc.changes.stamp = None;
        doc.saving = true;
        doc.error = None;
        let target = doc.target.clone();
        let saved = doc.saved.clone();
        let updated = doc.editor.read(cx).text().clone();
        let write = cx
            .background_executor()
            .spawn(async move { save_text(&path, &target, &saved, &updated).map(|()| updated) });
        cx.spawn_in(window, async move |this, cx| {
            let result = write.await;
            this.update_in(cx, |this, window, cx| {
                let Some(doc) = this.open_document_mut() else {
                    return;
                };
                doc.saving = false;
                match result {
                    Ok(snapshot) => {
                        // Only the snapshot passed to the writer is on disk.
                        doc.saved = snapshot;
                        doc.dirty = doc.editor.read(cx).text() != &doc.saved;
                    }
                    Err(error) => {
                        doc.error = Some(format!("Could not save: {error}"));
                        this.poll_open_file(window, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(super) fn close_file(&mut self, quit: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(preview) = &mut self.file_preview
            && let Some(doc) = preview.document_mut()
        {
            if doc.saving || doc.confirming {
                return;
            }
            if doc.dirty {
                doc.confirming = true;
                if quit {
                    tray::show_window(window, cx);
                }
                let answer = window.prompt(
                    PromptLevel::Warning,
                    "Discard unsaved changes?",
                    Some(&preview.path.display().to_string()),
                    &[PromptButton::cancel("Cancel"), PromptButton::new("Discard")],
                    cx,
                );
                cx.spawn_in(window, async move |this, cx| {
                    let discard = matches!(answer.await, Ok(1));
                    this.update_in(cx, |this, window, cx| {
                        if let Some(doc) = this
                            .file_preview
                            .as_mut()
                            .and_then(FilePreview::document_mut)
                        {
                            doc.confirming = false;
                            if discard {
                                this.finish_file_close(quit, window, cx);
                            }
                        }
                    })
                    .ok();
                })
                .detach();
                return;
            }
        }
        self.finish_file_close(quit, window, cx);
    }

    fn finish_file_close(&mut self, quit: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.file_preview = None;
        if quit {
            cx.quit();
        } else {
            self.conversation
                .composer
                .update(cx, |input, cx| input.focus(window, cx));
            cx.notify();
        }
    }

    pub(super) fn quit_with_file(&mut self, _: &Quit, window: &mut Window, cx: &mut Context<Self>) {
        self.close_file(true, window, cx);
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn should_close_window(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.file_preview.as_ref().is_some_and(FilePreview::pinned) {
            self.close_file(true, window, cx);
            return false;
        }
        true
    }

    pub(super) fn render_file_preview(
        &self,
        preview: &FilePreview,
        panel: Div,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = theme::palette(cx);
        let path = &preview.path;
        let label = self
            .view
            .displayed_session()
            .and_then(|session| {
                path.strip_prefix(&self.projects[session.project_index].path)
                    .ok()
            })
            .unwrap_or(path)
            .display()
            .to_string();
        let full_path = path.display().to_string();
        let doc = preview.document();
        let toolbar = div()
            .px_4()
            .py_2()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .border_b_1()
            .border_color(palette.color(BORDER))
            .text_xs()
            .child(
                div()
                    .id("file-path")
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .child(label.clone())
                    .tooltip(move |window, cx| Tooltip::new(full_path.clone()).build(window, cx)),
            )
            .when_some(doc, |toolbar, doc| {
                toolbar
                    .when(doc.dirty, |bar| {
                        bar.child(div().text_color(palette.color(MUTED)).child("Unsaved"))
                    })
                    .child(
                        Button::new("save-file")
                            .primary()
                            .compact()
                            .label(if doc.saving { "Saving…" } else { "Save" })
                            .tooltip(format!(
                                "Save file ({})",
                                self.shortcut_label(Shortcut::SaveFile)
                            ))
                            .disabled(!doc.dirty || doc.saving || doc.changes.conflict.is_some())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.save_file(window, cx)),
                            ),
                    )
            })
            .child(
                Button::new("close-file-preview")
                    .ghost()
                    .compact()
                    .label("Close")
                    .disabled(doc.is_some_and(|doc| doc.saving))
                    .on_click(
                        cx.listener(|this, _, window, cx| this.close_file(false, window, cx)),
                    ),
            );
        let panel = panel.child(toolbar).when_some(
            doc.and_then(|doc| {
                doc.changes
                    .read_error
                    .as_ref()
                    .map(|error| format!("Could not refresh file: {error}"))
                    .or_else(|| doc.error.clone())
            }),
            |panel, error| {
                panel.child(
                    div()
                        .px_4()
                        .py_2()
                        .text_sm()
                        .text_color(palette.color(ERROR_TEXT))
                        .child(error),
                )
            },
        );
        let panel = if let Some(conflict) = doc.and_then(|doc| doc.changes.conflict.as_ref()) {
            let (panel, comparing) = conflict.render(panel, cx);
            if comparing {
                return panel;
            }
            panel
        } else {
            panel
        };
        match &preview.content {
            Some(Ok(doc)) => panel.child(
                Editor::new(&doc.editor)
                    .appearance(false)
                    .aria_label(label)
                    .h(relative(1.))
                    .flex_1()
                    .min_h(px(0.))
                    .w_full(),
            ),
            Some(Err(error)) => panel.child(
                div()
                    .p_4()
                    .text_color(palette.color(ERROR_TEXT))
                    .child(format!("Could not open file: {error}")),
            ),
            None => panel.child(
                div()
                    .p_4()
                    .text_color(palette.color(MUTED))
                    .child("Loading file…"),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_paths_and_line_numbers_without_intercepting_other_links() {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        let path = root.join("my notes.md");
        let target = FileTarget::parse("./my%20notes.md:12:3").unwrap();
        assert_eq!(target.resolve(root).unwrap(), path);
        assert_eq!((target.line, target.column), (Some(11), Some(2)));
        let uri = url::Url::from_file_path(&path).unwrap();
        let link = format!("{uri}#L8-L10");
        let target = FileTarget::parse(&link).unwrap();
        assert_eq!(target.resolve(root).unwrap(), path);
        assert_eq!((target.line, target.column), (Some(7), None));
        let target = FileTarget::parse(path.to_str().unwrap()).unwrap();
        assert_eq!(target.resolve(&root.join("other")).unwrap(), path);
        for address in [
            "https://example.com/src/main.rs#L12",
            "//example.com/src/main.rs",
            "mailto:hello@example.com",
            "agentaps://skills/agentaps/SKILL.md",
            "#section",
        ] {
            assert_eq!(FileTarget::parse(address), None, "{address}");
        }
    }

    #[test]
    fn saves_utf8_without_overwriting_changes_or_recreating_deleted_files() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("notes.txt");
        std::fs::write(&file, "original").unwrap();
        let target = file.canonicalize().unwrap();
        let saved = Rope::from("original");
        let text = Rope::from("Hello, 世界!\r\n");
        save_text(&file, &target, &saved, &text).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "Hello, 世界!\r\n");
        assert!(save_text(&file, &target, &saved, &Rope::from("different")).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "Hello, 世界!\r\n");
        std::fs::remove_file(&file).unwrap();
        assert!(save_text(&file, &target, &text, &saved).is_err());
        assert!(!file.exists());
        assert_eq!(directory.path().read_dir().unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn saves_through_a_symlink_and_preserves_executable_permissions() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let directory = tempfile::tempdir().unwrap();
        let script = directory.path().join("run");
        let link = directory.path().join("alias");
        std::fs::write(&script, "old").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o750)).unwrap();
        symlink(&script, &link).unwrap();
        let target = link.canonicalize().unwrap();
        save_text(&link, &target, &Rope::from("old"), &Rope::from("new")).unwrap();
        assert!(link.is_symlink());
        assert_eq!(std::fs::read_to_string(&script).unwrap(), "new");
        assert_eq!(
            script.metadata().unwrap().permissions().mode() & 0o777,
            0o750
        );
        let other = directory.path().join("other");
        std::fs::write(&other, "new").unwrap();
        std::fs::remove_file(&link).unwrap();
        symlink(&other, &link).unwrap();
        assert!(changes::read_changed(&link, &target, None).is_err());
        assert!(save_text(&link, &target, &Rope::from("new"), &Rope::from("oops")).is_err());
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "new");
    }

    #[test]
    fn previews_only_bounded_regular_text_files() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("file");
        assert!(read_text(directory.path()).is_err());
        assert!(read_text(&path).is_err());
        std::fs::write(&path, "Hello, 世界!").unwrap();
        assert_eq!(read_text(&path).unwrap(), "Hello, 世界!");
        std::fs::write(&path, b"text\0binary").unwrap();
        assert!(read_text(&path).is_err());
        std::fs::write(&path, [0xff]).unwrap();
        assert!(read_text(&path).is_err());
        std::fs::File::create(&path)
            .unwrap()
            .set_len(4 * 1024 * 1024 + 1)
            .unwrap();
        assert!(read_text(&path).unwrap_err().contains("4 MiB"));
    }
}
