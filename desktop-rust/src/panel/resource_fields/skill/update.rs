use super::*;
use crate::{
    bridge::library_api::editor_skill::{self, Intent},
    panel::{EditorSourceSynced, Page},
};

impl Panel {
    pub(in crate::panel) fn sync_editor_skill(
        &mut self,
        create: bool,
        w: &mut Window,
        c: &mut Context<Self>,
    ) {
        let Some(form) = self.form.as_mut() else {
            return;
        };
        let Some(skill) = form.skill.as_mut() else {
            return;
        };
        if skill.busy || !skill.online {
            return;
        }
        let link = skill.source.read(c).value().trim().to_owned();
        let intent = match (&self.page, create) {
            (Page::New, true) => Intent::Create {
                fields: form.extra.values(c).properties(),
            },
            (Page::Edit(item), true) if !skill.installed && !skill.managed => Intent::Attach {
                id: item.id.clone(),
                body: item.body.clone(),
                before: form.extra.baseline.properties(),
                fields: form.extra.values(c).properties(),
            },
            (Page::Edit(item), false) if skill.installed => Intent::Refresh {
                id: item.id.clone(),
                body: item.body.clone(),
                source: form.extra.baseline.update_url.clone(),
            },
            _ => return,
        };
        let here = skill.source.entity_id();
        skill.busy = true;
        self.error.clear();
        c.notify();
        let dir = self.store.dir.clone();
        let task = c
            .background_executor()
            .spawn(async move { editor_skill::resolve(&dir, &link, intent) });
        c.spawn_in(w, async move |view, aw| {
            let result = task.await;
            let _ = aw.update(|w, app| {
                view.update(app, |s, c| {
                    let Some(form) = s.form.as_mut() else { return };
                    let Some(skill) = form.skill.as_mut().filter(|v| v.source.entity_id() == here)
                    else {
                        return;
                    };
                    skill.busy = false;
                    match result {
                        Err(e) => s.error = e.to_string(),
                        Ok(_) if create => {
                            s.changed(c);
                            s.exit_editor(true, w, c);
                        }
                        Ok(done) => {
                            let Page::Edit(item) = &mut s.page else {
                                return;
                            };
                            if item.id != done.id {
                                return;
                            }
                            item.title.clone_from(&done.title);
                            item.body.clone_from(&done.body);
                            form.title
                                .update(c, |f, c| f.set_value(done.title.clone(), w, c));
                            skill.body.update(c, |f, c| f.set_value(done.body, w, c));
                            skill.updated = true;
                            form.extra.baseline.update_url.clone_from(&done.source);
                            let event = EditorSourceSynced {
                                title: Some(done.title.into()),
                                visible: skill.signature(c),
                                link: done.source,
                            };
                            if !s.embedded_editor
                                && let Some(baseline) = s.dialog.baseline.as_mut()
                            {
                                event.apply(baseline);
                            }
                            c.emit(event);
                            s.changed(c);
                        }
                    }
                    c.notify();
                })
            });
        })
        .detach();
    }
}
