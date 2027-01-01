use super::*;
use crate::releases::windows_update::{self, Progress, Target};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(super) struct Job {
    stop: Arc<AtomicBool>,
    progress: Progress,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}
impl ReleasePanel {
    pub(super) fn handed_off(&self) -> bool {
        self.finished
            || self
                .job
                .as_ref()
                .is_some_and(|j| j.progress == Progress::Opening)
    }
    fn target(&self) -> Option<Target> {
        let version = self.feed.as_ref()?.target(self.include_beta);
        Target::new(version, self.include_beta)
    }
    fn install(&mut self, shown: &Target, cx: &mut Context<Self>) {
        if self.busy
            || self.installing()
            || !self.installed
            || self.target().as_ref() != Some(shown)
        {
            return;
        }
        let target = shown.clone();
        let stop = Arc::new(AtomicBool::new(false));
        self.job = Some(Job {
            stop: stop.clone(),
            progress: Progress::Preparing,
        });
        self.error.clear();
        self.finished = false;
        cx.notify();
        let (tx, rx) = async_channel::unbounded();
        let cancel = stop.clone();
        let requested = target.clone();
        let download = cx.background_executor().spawn(async move {
            // A cancelled request can be inside a blocking read or Windows
            // attachment check. Queue a retry without tying up another worker.
            static SLOT: async_lock::Mutex<()> = async_lock::Mutex::new(());
            let _slot = SLOT.lock().await;
            anyhow::ensure!(!cancel.load(Ordering::Acquire), "cancelled");
            let mut last = Some(Progress::Preparing);
            windows_update::prepare(&requested, move |progress| {
                anyhow::ensure!(!cancel.load(Ordering::Acquire), "cancelled");
                if last != Some(progress) {
                    tx.try_send(progress)?;
                    last = Some(progress);
                }
                Ok(())
            })
        });
        cx.spawn(async move |panel, c| {
            while let Ok(progress) = rx.recv().await {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                if panel
                    .update(c, |s, c| {
                        if let Some(job) = &mut s.job {
                            job.progress = progress;
                            c.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = download.await;
            if stop.load(Ordering::Acquire) {
                return;
            }
            let ready = panel.update(c, |s, c| {
                c.notify();
                if s.target().as_ref() != Some(&target)
                    || (s.store.setting(releases::BETA).as_deref() == Some("true"))
                        != s.include_beta
                {
                    s.job = None;
                    s.error = crate::locale::ui("更新通道已更改，请重新检查。").into();
                    return None;
                }
                let Some(job) = &mut s.job else {
                    return None;
                };
                match result {
                    Ok(file) => {
                        job.progress = Progress::Opening;
                        Some(file)
                    }
                    Err(_) => {
                        s.job = None;
                        s.error = crate::locale::ui(
                            "下载或校验失败，未打开安装程序。请重试或前往版本发布页。",
                        )
                        .into();
                        None
                    }
                }
            });
            let Ok(Some(file)) = ready else {
                return;
            };
            let result = c
                .background_executor()
                .spawn(async move { file.open() })
                .await;
            let _ = panel.update(c, |s, c| {
                s.job = None;
                if result.is_err() {
                    s.error = crate::locale::ui("安装未完成。请重试或前往版本发布页。").into();
                } else {
                    s.finished = true;
                }
                c.notify();
            });
        })
        .detach();
    }

    pub(super) fn cancel_download(&mut self) {
        if self
            .job
            .as_ref()
            .is_some_and(|j| j.progress != Progress::Opening)
        {
            self.job = None;
        }
    }

    pub(super) fn update_actions(&self, p: Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(job) = &self.job {
            let (desc, percent) = match job.progress {
                Progress::Preparing => ("正在准备更新…", None),
                Progress::Download(done, total) => (
                    "正在下载更新…",
                    total.and_then(|n| (done * 100).checked_div(n)),
                ),
                Progress::Verifying => ("正在校验更新…", None),
                Progress::Opening => ("请在安装向导中继续。", None),
            };
            let mut text = crate::locale::ui(desc).to_owned();
            if let Some(n) = percent {
                text.push_str(&format!("  {n}%"));
            }
            return Some(
                column()
                    .gap(px(10.))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(label(text, 13., p.ink).flex_1().min_w_0())
                            .when(job.progress != Progress::Opening, |r| {
                                r.child(button(
                                    "cancel-update",
                                    "取消",
                                    false,
                                    p,
                                    cx.listener(|s, _, _, c| {
                                        s.cancel_download();
                                        c.notify();
                                    }),
                                ))
                            }),
                    )
                    .when_some(percent, |col, n| {
                        col.child(
                            div()
                                .w_full()
                                .h(px(4.))
                                .rounded_full()
                                .bg(rgb(p.divider))
                                .child(
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .w(relative(n as f32 / 100.))
                                        .bg(rgb(p.accent)),
                                ),
                        )
                    })
                    .into_any_element(),
            );
        }
        if self.finished {
            return Some(
                label("安装向导已完成。请重新打开 DingDong。", 13., p.success).into_any_element(),
            );
        }
        if !self.installed || self.busy {
            return None;
        }
        let target = self.target()?;
        Some(
            row()
                .gap(px(10.))
                .child(
                    label(
                        "将校验 Windows 安装包并打开安装向导。请先保存工作。",
                        12.,
                        p.sub,
                    )
                    .min_w_0()
                    .flex_1(),
                )
                .child(
                    button(
                        "install-update",
                        "下载并安装",
                        true,
                        p,
                        cx.listener(move |s, _, _, c| s.install(&target, c)),
                    )
                    .flex_none(),
                )
                .into_any_element(),
        )
    }
}
