use super::*;
use gix_imara_diff::Hunk;
use gpui_kit::ElementId;
use gpui_kit::component::{
    checkbox::Checkbox,
    diff::{DiffAnnotation, DiffLinePosition, DiffSide},
};

pub(super) struct Merge {
    changes: Vec<Hunk>,
    selected: HashSet<usize>,
}

impl Merge {
    pub(super) fn new(changes: Vec<Hunk>) -> Self {
        Self {
            changes,
            selected: HashSet::new(),
        }
    }

    pub(super) fn count(&self) -> usize {
        self.selected.len()
    }

    pub(super) fn apply(&self, disk: &Rope, draft: &Rope) -> String {
        // Read both original buffers in order. Display rows omit line endings,
        // and earlier insertions must not shift later replacement ranges.
        let mut merged = String::with_capacity(draft.len());
        let mut cursor = 0;
        for (index, change) in self.changes.iter().enumerate() {
            if !self.selected.contains(&index) {
                continue;
            }
            let start = draft.line_start_offset(change.after.start as usize);
            merged.extend(draft.slice(cursor..start).chunks());
            let from = disk.line_start_offset(change.before.start as usize);
            let to = disk.line_start_offset(change.before.end as usize);
            merged.extend(disk.slice(from..to).chunks());
            cursor = draft.line_start_offset(change.after.end as usize);
        }
        merged.extend(draft.slice(cursor..).chunks());
        merged
    }

    pub(super) fn render(&self, viewer: &Entity<DiffState>, cx: &Context<Workspace>) -> Diff {
        let diff = Diff::new(viewer);
        let Some(file) = viewer.read(cx).files().first() else {
            return diff;
        };
        let annotations = self.changes.iter().enumerate().map(|(index, change)| {
            // Attach the choice below the last row, including one-sided changes.
            let (side, line) = if change.before.len() >= change.after.len() {
                (DiffSide::Original, change.before.end)
            } else {
                (DiffSide::Modified, change.after.end)
            };
            DiffAnnotation::line(
                index,
                DiffLinePosition::new(file.path().clone(), side, line as usize),
            )
        });
        let selected = self.selected.clone();
        let id = viewer.entity_id();
        let workspace = cx.weak_entity();
        diff.annotations(annotations)
            .render_annotation(move |annotation, _, _| {
                let ElementId::Integer(index) = annotation.id() else {
                    unreachable!()
                };
                let index = *index as usize;
                let workspace = workspace.clone();
                div().px_3().py_1().text_xs().child(
                    Checkbox::new(("merge-change", index))
                        .label("Use disk for this change")
                        .checked(selected.contains(&index))
                        .on_change(move |checked, _, cx| {
                            workspace
                                .update(cx, |this, cx| {
                                    let Some(Comparison::Ready { viewer, merge, .. }) = this
                                        .open_document_mut()
                                        .and_then(|doc| doc.changes.conflict.as_mut())
                                        .and_then(|conflict| conflict.comparison.as_mut())
                                    else {
                                        return;
                                    };
                                    if viewer.entity_id() != id {
                                        return;
                                    }
                                    if *checked {
                                        merge.selected.insert(index);
                                    } else {
                                        merge.selected.remove(&index);
                                    }
                                    cx.notify();
                                })
                                .ok();
                        }),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(disk: &str, draft: &str, selected: &[usize]) -> String {
        let (_, changes) = crate::git_diff::text_diff(disk, draft);
        let mut merge = Merge::new(changes);
        merge.selected.extend(selected);
        merge.apply(&Rope::from(disk), &Rope::from(draft))
    }

    #[test]
    fn combines_insertions_and_deletions_without_shifting_later_changes() {
        let disk = "one\ntwo\ncommon\nfrom disk\nanchor\nlast\n";
        let draft = "common\nlocal\nanchor\nextra\nlast\n";
        assert_eq!(
            apply(disk, draft, &[0, 2]),
            "one\ntwo\ncommon\nlocal\nanchor\nlast\n"
        );
        assert_eq!(
            apply(disk, draft, &[1]),
            "common\nfrom disk\nanchor\nextra\nlast\n"
        );
        assert_eq!(apply(disk, draft, &[0, 1, 2]), disk);
        assert_eq!(apply(disk, draft, &[]), draft);
    }

    #[test]
    fn preserves_unicode_line_endings_and_unterminated_last_lines() {
        let disk = "世界\r\nshared\nend\n";
        let draft = "local\nshared\n最后";
        assert_eq!(apply(disk, draft, &[0]), "世界\r\nshared\n最后");
        assert_eq!(apply(disk, draft, &[1]), "local\nshared\nend\n");
        assert_eq!(apply("", draft, &[0]), "");
        assert_eq!(apply(disk, "", &[0]), disk);
    }
}
