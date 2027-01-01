use super::*;
impl ResourceManager {
    pub(super) fn delete_confirmed(&mut self, review: Removal, cx: &mut Context<Self>) {
        if self.batch_removing {
            return;
        }
        self.batch_removing = true;
        self.count_epoch = self.count_epoch.wrapping_add(1);
        self.notice.clear();
        cx.notify();
        let dir = self.store.dir.clone();
        let job = cx
            .background_executor()
            .spawn(async move { review.execute(&dir) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |s, c| {
                s.batch_removing = false;
                match result {
                    Ok(()) => s.marked.clear(),
                    Err(e) => s.notice = e.to_string(),
                }
                s.refresh(c);
                let _ = s.owner.update(c, |owner, c| {
                    owner.reload(c);
                    owner.refresh_manager_receipts(c);
                });
                c.notify();
            });
        })
        .detach();
    }

    pub(super) fn review_removal(&mut self, cx: &mut Context<Self>) {
        let dir = self.store.dir.clone();
        let ids = self.marked.ordered();
        let epoch = self.count_epoch;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { Removal::review(&Store::reader(&dir)?, ids) })
                .await;
            let _ = this.update(cx, |s, c| {
                if s.count_epoch != epoch
                    || !s.on_library_list()
                    || s.confirm_delete.is_some()
                    || s.batch_removing
                    || s.destination != Destination::Resources
                    || s.editor.is_some()
                    || s.selected.is_some()
                    || s.pending_leave.is_some()
                    || s.pending_close
                {
                    return;
                }
                match result {
                    Ok(review) => s.confirm_delete = Some(review),
                    Err(e) => s.notice = e.to_string(),
                }
                c.notify();
            });
        })
        .detach();
    }
    pub(super) fn refresh_counts(&mut self, cx: &mut Context<Self>) {
        self.count_epoch = self.count_epoch.wrapping_add(1);
        // A count from the previous query can briefly misstate how many selected items are hidden.
        self.matched_marks = None;
        let epoch = self.count_epoch;
        let dir = self.store.dir.clone();
        let marked = self.marked.ordered();
        let filter = self.filters();
        self.count_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(90))
                .await;
            let result = cx
                .background_executor()
                .spawn(async move {
                    let reader = Store::reader(&dir)?;
                    catalog::matched_summary(&reader.db, &filter, &marked)
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                if s.count_epoch == epoch {
                    match result {
                        Ok((total, matched_marks)) => {
                            s.total = total;
                            s.matched_marks = Some(matched_marks);
                        }
                        Err(e) => s.notice = e.to_string(),
                    }
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn mark_visible(&mut self, cx: &mut Context<Self>) {
        let epoch = self.count_epoch;
        let dir = self.store.dir.clone();
        let filter = self.filters();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let reader = Store::reader(&dir)?;
                    catalog::visible_ids(&reader.db, &filter)
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                if s.count_epoch != epoch
                    || !s.on_library_list()
                    || s.confirm_delete.is_some()
                    || s.batch_removing
                {
                    return;
                }
                match result {
                    Ok(ids) => {
                        s.marked.flip_visible(&ids);
                        s.refresh_counts(cx);
                        cx.notify();
                    }
                    Err(e) => s.notice = e.to_string(),
                }
            });
        })
        .detach();
    }

    pub(super) fn flip_enabled(&mut self, item: &Item, cx: &mut Context<Self>) {
        if item.kind == "skill" {
            let item = item.clone();
            let dir = self.store.dir.clone();
            self.notice.clear();
            let job = cx
                .background_executor()
                .spawn(async move { crate::bridge::library_api::toggle_skill(&dir, &item) });
            cx.spawn(async move |this, cx| {
                let result = job.await;
                let _ = this.update(cx, |s, c| {
                    if let Err(error) = result {
                        s.notice = error.to_string();
                    }
                    s.refresh(c);
                    let _ = s.owner.update(c, |o, c| {
                        o.refresh_manager_receipts(c);
                        o.reload(c);
                    });
                });
            })
            .detach();
            return;
        }
        match self.store.flip(Section::Library, &item.id) {
            Ok(()) => {
                self.refresh(cx);
                let _ = self.owner.update(cx, |o, cx| o.reload(cx));
            }
            Err(e) => {
                self.notice = e.to_string();
                cx.notify();
            }
        }
    }
}
