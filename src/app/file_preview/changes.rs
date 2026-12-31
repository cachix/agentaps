//! Track the open file independently of Git, including ignored and untracked files.
use super::*;
use gpui_kit::component::diff::{Diff, DiffMode, DiffState};
use gpui_kit::{SharedString, Task};
use std::time::SystemTime;

mod merge;
use merge::Merge;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    modified: SystemTime,
    len: u64,
    #[cfg(unix)]
    inode: u64,
}

fn stamp(path: &Path) -> std::io::Result<Stamp> {
    let metadata = path.metadata()?;
    Ok(Stamp {
        modified: metadata.modified()?,
        len: metadata.len(),
        #[cfg(unix)]
        inode: std::os::unix::fs::MetadataExt::ino(&metadata),
    })
}

pub(super) fn read_changed(
    path: &Path,
    target: &Path,
    previous: Option<Stamp>,
) -> Result<Option<(Stamp, String)>, String> {
    if path.canonicalize().map_err(|error| error.to_string())? != target {
        return Err("The file link now points elsewhere. Reopen it to see the new target.".into());
    }
    let current = stamp(target).map_err(|error| error.to_string())?;
    if previous == Some(current) {
        return Ok(None);
    }
    let text = read_text(target)?;
    // A writer may have replaced the file during the read. Retry on the next tick.
    Ok((stamp(target).ok() == Some(current)).then_some((current, text)))
}

#[derive(Default)]
pub(super) struct Changes {
    pub(super) stamp: Option<Stamp>,
    pub(super) checking: Option<Task<()>>,
    pub(super) read_error: Option<String>,
    pub(super) conflict: Option<Conflict>,
}

pub(super) struct Conflict {
    disk: SharedString,
    comparison: Option<Comparison>,
}

enum Comparison {
    Loading {
        _task: Task<()>,
    },
    Ready {
        viewer: Entity<DiffState>,
        merge: Merge,
        _subscription: Subscription,
    },
    Message(String),
}

enum Resolution {
    Disk,
    Draft,
    Merge,
}

impl Document {
    // Programmatic reloads keep the selection and scroll position, without
    // focusing the editor if the user is typing in another pane.
    fn replace_text(
        &mut self,
        text: SharedString,
        undoable: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.editor.update(cx, |editor, cx| {
            let scroll = editor.scroll_offset();
            let range = editor.selected_range();
            let start = editor.text().offset_to_position(range.start);
            let end = editor.text().offset_to_position(range.end);
            if undoable {
                editor.replace_all(text, window, cx);
            } else {
                editor.set_value(text, window, cx);
            }
            let start = editor.text().position_to_offset(&start);
            let end = editor.text().position_to_offset(&end);
            editor.set_selected_range(start..end, cx);
            editor.set_scroll_offset(scroll, cx);
        });
        self.error = None;
        self.changes.conflict = None;
    }

    fn disk_changed(&mut self, text: String, window: &mut Window, cx: &mut App) {
        let current = self.editor.read(cx).text();
        if self.saved == text {
            self.changes.conflict = None;
        } else if current == &text {
            self.saved = current.clone();
            self.dirty = false;
            self.error = None;
            self.changes.conflict = None;
        } else if current == &self.saved {
            self.replace_text(text.into(), false, window, cx);
            self.saved = self.editor.read(cx).text().clone();
            self.dirty = false;
        } else if self
            .changes
            .conflict
            .as_ref()
            .is_none_or(|conflict| conflict.disk.as_ref() != text)
        {
            self.dirty = true;
            self.error = None;
            self.changes.conflict = Some(Conflict {
                disk: text.into(),
                comparison: None,
            });
        }
    }

    pub(super) fn edited(&mut self, cx: &App) {
        let current = self.editor.read(cx).text();
        if let Some(conflict) = &mut self.changes.conflict {
            conflict.comparison = None;
            if current == conflict.disk.as_ref() {
                self.saved = current.clone();
                self.changes.conflict = None;
            } else if current == &self.saved {
                // Undo returned to the old baseline. Fetch the latest contents.
                self.changes.conflict = None;
                self.changes.stamp = None;
            }
        }
        self.dirty = current != &self.saved;
        if !self.dirty {
            self.error = None;
        }
    }
}

impl Workspace {
    pub(in crate::app) fn poll_open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preview) = &mut self.file_preview else {
            return;
        };
        let path = preview.path.clone();
        let Some(doc) = preview.document_mut() else {
            return;
        };
        if doc.saving || doc.confirming || doc.changes.checking.is_some() {
            return;
        }
        let target = doc.target.clone();
        let previous = doc.changes.stamp;
        let check = cx
            .background_executor()
            .spawn(async move { read_changed(&path, &target, previous) });
        // Closing, replacing or saving the document cancels delivery of this read.
        doc.changes.checking = Some(cx.spawn_in(window, async move |this, cx| {
            let result = check.await;
            this.update_in(cx, |this, window, cx| {
                let Some(doc) = this.open_document_mut() else {
                    return;
                };
                doc.changes.checking = None;
                if doc.confirming {
                    return;
                }
                match result {
                    Ok(None) => return,
                    Ok(Some((stamp, text))) => {
                        doc.changes.stamp = Some(stamp);
                        doc.changes.read_error = None;
                        doc.disk_changed(text, window, cx);
                    }
                    Err(error) => {
                        if doc.changes.read_error.as_ref() == Some(&error) {
                            return;
                        }
                        doc.changes.stamp = None;
                        doc.changes.read_error = Some(error);
                        doc.changes.conflict = None;
                    }
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn compare_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.open_document_mut() else {
            return;
        };
        let Some(conflict) = &mut doc.changes.conflict else {
            return;
        };
        if conflict.comparison.take().is_some() {
            doc.editor.read(cx).focus_handle(cx).focus(window, cx);
            cx.notify();
            return;
        }
        let disk = conflict.disk.clone();
        let draft = doc.editor.read(cx).text().clone();
        let name = doc
            .target
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let compare = cx.background_executor().spawn(async move {
            if draft.len() as u64 > LIMIT {
                return Err("Your draft exceeds the 4 MiB comparison limit.".to_owned());
            }
            let draft = draft.to_string();
            if draft.lines().eq(disk.lines()) {
                return Err("Only line endings differ.".to_owned());
            }
            let (hunks, changes) = crate::git_diff::text_diff(&disk, &draft);
            let file = DiffFile {
                path: name,
                hunks,
                note: None,
            };
            Ok((
                crate::diff_view::component_files(&[file])?,
                Merge::new(changes),
            ))
        });
        let task = cx.spawn(async move |this, cx| {
            let result = compare.await;
            this.update(cx, |this, cx| {
                let Some(conflict) = this
                    .open_document_mut()
                    .and_then(|doc| doc.changes.conflict.as_mut())
                else {
                    return;
                };
                conflict.comparison = Some(match result {
                    Ok((files, merge)) => {
                        let viewer =
                            cx.new(|cx| DiffState::new(files, cx).with_mode(DiffMode::Split));
                        let subscription = cx.observe(&viewer, |_, _, cx| cx.notify());
                        Comparison::Ready {
                            viewer,
                            merge,
                            _subscription: subscription,
                        }
                    }
                    Err(error) => Comparison::Message(error),
                });
                cx.notify();
            })
            .ok();
        });
        conflict.comparison = Some(Comparison::Loading { _task: task });
        cx.notify();
    }

    fn resolve_file(
        &mut self,
        resolution: Resolution,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.open_document_mut() else {
            return;
        };
        let Some(conflict) = doc
            .changes
            .conflict
            .as_ref()
            .filter(|conflict| conflict.reviewed())
        else {
            return;
        };
        // All resolutions keep the exact version reviewed as the save baseline.
        let disk = Rope::from(conflict.disk.as_ref());
        match resolution {
            Resolution::Disk => doc.replace_text(conflict.disk.clone(), true, window, cx),
            Resolution::Draft => doc.changes.conflict = None,
            Resolution::Merge => {
                let Some(Comparison::Ready { merge, .. }) = &conflict.comparison else {
                    return;
                };
                let merged = merge.apply(&disk, doc.editor.read(cx).text());
                doc.replace_text(merged.into(), true, window, cx);
            }
        }
        doc.saved = disk;
        doc.dirty = doc.editor.read(cx).text() != &doc.saved;
        doc.editor.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }
}

impl Conflict {
    fn reviewed(&self) -> bool {
        matches!(
            self.comparison,
            Some(Comparison::Ready { .. } | Comparison::Message(_))
        )
    }

    pub(super) fn render(&self, panel: Div, cx: &mut Context<Workspace>) -> (Div, bool) {
        let palette = theme::palette(cx);
        let comparing = self.comparison.is_some();
        let selected = match &self.comparison {
            Some(Comparison::Ready { merge, .. }) => merge.count(),
            _ => 0,
        };
        let panel = panel.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .text_sm()
                .bg(palette.color(ACCENT_SURFACE))
                .child(div().flex_1().child("File changed on disk"))
                .child(
                    Button::new("compare-file")
                        .compact()
                        .label(if selected > 0 {
                            "Cancel"
                        } else if comparing {
                            "Edit"
                        } else {
                            "Compare"
                        })
                        .on_click(cx.listener(|this, _, window, cx| this.compare_file(window, cx))),
                )
                .when(selected > 0, |bar| {
                    bar.child(
                        Button::new("apply-merge")
                            .compact()
                            .primary()
                            .label(format!("Apply merge ({selected})"))
                            .tooltip("Use the selected disk changes and keep your other edits")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.resolve_file(Resolution::Merge, window, cx)
                            })),
                    )
                })
                .when(self.reviewed() && selected == 0, |bar| {
                    bar.child(
                        Button::new("use-disk")
                            .compact()
                            .label("Use disk")
                            .tooltip("Replace your edits with the disk version. You can undo this.")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.resolve_file(Resolution::Disk, window, cx)
                            })),
                    )
                    .child(
                        Button::new("keep-edits")
                            .compact()
                            .label("Keep edits")
                            .tooltip("Keep your edits and allow saving over this disk version")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.resolve_file(Resolution::Draft, window, cx)
                            })),
                    )
                }),
        );
        let panel = match &self.comparison {
            None => panel,
            Some(Comparison::Loading { .. }) => panel.child(div().p_4().child("Comparing…")),
            Some(Comparison::Message(message)) => panel.child(div().p_4().child(message.clone())),
            Some(Comparison::Ready { viewer, merge, .. }) => panel
                .child(
                    div()
                        .flex()
                        .py_2()
                        .text_xs()
                        .text_color(palette.color(MUTED))
                        .child(div().flex_1().pl_3().child("On disk"))
                        .child(div().flex_1().pl_3().child("Your edits")),
                )
                .child(
                    merge
                        .render(viewer, cx)
                        .header_visible(false)
                        .soft_wrap(true)
                        .size_full()
                        .flex_1()
                        .min_h(px(0.)),
                ),
        };
        (panel, comparing)
    }
}
