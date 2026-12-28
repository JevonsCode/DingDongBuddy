use super::*;

impl SkillDetail {
    pub(super) fn pick(&mut self, which: Pick, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }

        let prompt = match which {
            Pick::Source => "请选择技能源文件",
            Pick::Project => "请选择项目目录",
            Pick::Folder => "请选择技能文件夹",
        };

        let options = PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt.into()),
        };

        let native = cx.prompt_for_paths(options);
        let generation = self.generation;
        self.busy = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let chosen = async {
                let selected = native.await??;
                Ok::<Option<PathBuf>, anyhow::Error>(
                    selected.and_then(|paths| paths.into_iter().next()),
                )
            }
            .await;

            let _ = this.update(cx, |s, cx| {
                if generation != s.generation {
                    return;
                }

                s.busy = false;

                match chosen {
                    Ok(Some(path)) => match which {
                        Pick::Source => s.read_source(path, cx),
                        Pick::Project => {
                            s.project = Some(path);
                            s.folder = None;
                        }
                        Pick::Folder => s.folder = Some(path),
                    },
                    Ok(None) => (),
                    Err(e) => s.notice = e.to_string(),
                }

                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn read_source(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(rec) = &self.record
            && rec.version > 0
        {
            let rec = rec.clone();
            self.work(cx, move || {
                let review = rec.history.check_selected(&path)?;
                Ok(Outcome::Checked(review, path))
            });
            return;
        }
        let record = self.record.clone();
        let item = self.item.clone();
        let dir = self.dir.clone();
        self.work(cx, move || {
            let store = Store::open(&dir, false)?;
            let mut doc = SkillRecord::draft(&store, item.as_ref(), &path)?;
            if let Some(old) = record {
                doc.id = old.id.clone();
                doc.bindings = old.bindings.clone();
            }
            Ok(Outcome::Draft(doc))
        });
    }
    pub(super) fn bind(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some(doc) = self.record.as_mut() {
            let b = Binding {
                agent: self.agent.to_string(),
                mode: self.mode.clone(),
                project: if self.mode == DeliveryMode::NativeGlobal {
                    None
                } else {
                    self.project.clone()
                },
                folder: if self.mode == DeliveryMode::OnDemand {
                    None
                } else {
                    self.folder.clone()
                },
            };
            self.notice = match Arc::make_mut(doc).bind(b) {
                Ok(()) => "已加入待保存目标".to_owned(),
                Err(e) => e.to_string(),
            };
            cx.notify();
        }
    }
    pub(super) fn unbind(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(record) = self.record.as_mut() {
            Arc::make_mut(record).remove_binding(id);
            self.notice = "已调整待保存目标".into();
            cx.notify();
        }
    }
    pub(super) fn save_doc(&mut self, action: WriteAction, cx: &mut Context<Self>) {
        let Some(record) = self.record.as_ref() else {
            return;
        };

        let dir = self.dir.clone();
        let record = record.clone();

        self.work(cx, move || {
            let store = Store::open(&dir, false)?;
            let mut doc = (*record).clone();
            skill_store::save(&store, &mut doc, action)?;
            Ok(Outcome::Saved(doc))
        });
    }

    pub(super) fn apply(&mut self, cx: &mut Context<Self>) {
        let Some(review) = self.review.as_ref() else {
            return;
        };
        let Some(record) = self.record.as_ref() else {
            return;
        };

        let review = review.clone();
        let record = record.clone();
        let review_source = self.review_source.clone();
        let dir = self.dir.clone();

        self.work(cx, move || {
            let mut doc = (*record).clone();
            doc.history.apply_reviewed(&review, review.digest())?;
            if let Some(path) = review_source {
                doc.source = path;
            }

            let store = Store::open(&dir, false)?;
            skill_store::save(&store, &mut doc, WriteAction::Content)?;
            Ok(Outcome::Saved(doc))
        });
    }

    pub(super) fn restore(&mut self, digest: String, cx: &mut Context<Self>) {
        let Some(record) = self.record.as_ref() else {
            return;
        };

        let record = record.clone();
        let dir = self.dir.clone();

        self.work(cx, move || {
            let mut doc = (*record).clone();
            doc.history.restore(&digest)?;

            let store = Store::open(&dir, false)?;
            skill_store::save(&store, &mut doc, WriteAction::Content)?;
            Ok(Outcome::Saved(doc))
        });
    }
}
