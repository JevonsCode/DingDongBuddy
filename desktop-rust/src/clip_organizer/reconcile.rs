use super::*;

// The original rule belongs to this editor, not to the current position in
// the list. Never replace another window's edit or re-create a deleted rule.
fn merge_edit(
    rules: &[CategoryRule],
    original: Option<&CategoryRule>,
    edited: CategoryRule,
) -> Option<Vec<CategoryRule>> {
    let position = rules.iter().position(|r| r.id == edited.id);
    if position.map(|i| &rules[i]) != original {
        return None;
    }
    let mut next = rules.to_vec();
    if let Some(i) = position {
        next[i] = edited;
    } else {
        next.push(edited);
    }
    Some(next)
}

impl ClipOrganizer {
    pub(crate) fn needs_rules(&self, rules: &[CategoryRule]) -> bool {
        !self.busy && self.rules != rules
    }

    pub(super) fn install_rules(&mut self, rules: Vec<CategoryRule>) {
        if self.rules == rules {
            return;
        }
        self.rule_revision = self.rule_revision.wrapping_add(1);
        // Deletion confirmations refer to the list that was visible when
        // Delete was clicked. Don't let a replacement inherit consent.
        if matches!(self.confirm, Some(Confirm::Rule(_))) {
            self.confirm = None;
        }
        self.rules = rules;
    }

    pub(super) fn commit_draft(&mut self, draft: CategoryRule, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return };
        let original = (!editor.is_new).then_some(&editor.original);
        if let Some(next) = merge_edit(&self.rules, original, draft) {
            // The store still compares the full snapshot in its write transaction.
            self.run(Change::Rules(next), cx);
        } else {
            self.notice = ui("分类已在别处更改或删除，草稿尚未保存。").to_owned();
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::merge_edit;
    use crate::store::clip_rules::defaults;

    #[test]
    fn rename_preserves_other_windows_changes_and_latest_priority() {
        let mut live = defaults();
        let before = live[0].clone();
        let mut draft = before.clone();
        draft.name = "Project links".into();
        live[1].enabled = false;
        live.swap(0, 3);
        live.remove(2);
        let next = merge_edit(&live, Some(&before), draft.clone()).unwrap();
        assert_eq!(&next[..2], &live[..2]);
        assert_eq!(next[2], draft);
        assert!(!next[1].enabled);
        let mut new = draft.clone();
        new.id = "user".into();
        assert_eq!(merge_edit(&next, None, new).unwrap()[..3], next);
        assert!(merge_edit(&next, None, draft).is_none());
    }

    #[test]
    fn cannot_overwrite_a_concurrent_toggle_or_resurrect_a_deleted_rule() {
        let mut live = defaults();
        let before = live[0].clone();
        let mut draft = before.clone();
        draft.name = "Unsaved".into();
        live[0].enabled = false;
        assert!(merge_edit(&live, Some(&before), draft.clone()).is_none());
        live.remove(0);
        assert!(merge_edit(&live, Some(&before), draft).is_none());
    }
}
