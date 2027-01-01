mod art;
mod state;
use super::{Appearance, Store};
use gpui::{prelude::*, *};
use state::{Pose, State};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

pub(super) struct Mascot {
    dir: PathBuf,
    appearance: Appearance,
    boot: Instant,
    state: State,
    cached: Option<(Pose, bool, Arc<RenderImage>)>,
    timer: Option<Task<()>>,
    pub(super) requests: u32,
    reading: bool,
    read_again: bool,
    clipboard_only: bool,
}
impl Mascot {
    pub(super) fn new(
        dir: PathBuf,
        appearance: Appearance,
        clipboard_only: bool,
        c: &mut Context<Self>,
    ) -> Self {
        let mut s = Self {
            dir,
            appearance,
            boot: Instant::now(),
            state: State::new(0),
            cached: None,
            timer: None,
            requests: 0,
            reading: false,
            read_again: false,
            clipboard_only,
        };
        c.on_release(|mascot, cx| {
            if let Some((_, _, frames)) = mascot.cached.take() {
                cx.drop_image(frames, None);
            }
        })
        .detach();
        s.refresh_agent(c);
        s.schedule(c);
        s
    }
    fn ms(&self) -> u64 {
        u64::try_from(self.boot.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
    fn schedule(&mut self, c: &mut Context<Self>) {
        let now = self.ms();
        #[cfg(windows)]
        crate::platform::set_tray_idle(self.state.tray_idle(now));
        self.timer = self.state.next_wake(now).map(|delay| {
            c.spawn(async move |w, c| {
                c.background_executor()
                    .timer(Duration::from_millis(delay.max(1)))
                    .await;
                let _ = w.update(c, |s, c| {
                    s.schedule(c);
                    c.notify();
                });
            })
        });
    }
    #[cfg(windows)]
    pub(super) fn preview_sleep(&mut self, c: &mut Context<Self>) {
        self.state.preview_sleep(self.ms());
        self.schedule(c);
    }
    pub(super) fn captured(&mut self, c: &mut Context<Self>) {
        self.state.captured(self.ms());
        self.schedule(c);
        c.notify();
    }
    pub(super) fn mode_changed(&mut self, on: bool, c: &mut Context<Self>) {
        self.clipboard_only = on;
        if on {
            self.requests = 0;
            self.state.agent(self.ms(), None, false);
            self.schedule(c);
            c.notify();
        } else {
            self.refresh_agent(c);
        }
    }
    pub(super) fn refresh_agent(&mut self, c: &mut Context<Self>) {
        if self.clipboard_only {
            return;
        }
        if self.reading {
            self.read_again = true;
            return;
        }
        self.reading = true;
        let dir = self.dir.clone();
        c.spawn(async move |view, c| {
            let state = c
                .background_executor()
                .spawn(async move {
                    let store = Store::reader(&dir)?;
                    let latest =
                        store
                            .db
                            .query_row("SELECT max(stamp) FROM activity", [], |r| {
                                r.get::<_, Option<i64>>(0)
                            })?;
                    let (unread, requests) = store.inbox_counts()?;
                    Ok::<_, anyhow::Error>((latest, unread, requests))
                })
                .await;
            let _ = view.update(c, |s, c| {
                s.reading = false;
                if !s.clipboard_only
                    && let Ok((latest, unread, requests)) = state
                {
                    let now = s.ms();
                    let before = s.state.pose(now);
                    s.state.agent(now, latest, unread > 0);
                    s.schedule(c);
                    if before != s.state.pose(now) || s.requests != requests {
                        s.requests = requests;
                        c.notify();
                    }
                }
                if std::mem::take(&mut s.read_again) {
                    s.refresh_agent(c);
                }
            });
        })
        .detach();
    }
    pub(super) fn tap(&mut self, c: &mut Context<Self>) {
        self.state.tap(self.ms());
        self.schedule(c);
        c.notify();
    }
}
impl Render for Mascot {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = self.ms();
        let pose = self.state.pose(now);
        let dark = pose != Pose::Thinking && self.appearance.colors(w).dark;
        let shake = self.state.shake_frame(now);
        if shake.is_some() {
            w.request_animation_frame();
        }
        if self
            .cached
            .as_ref()
            .is_none_or(|(p, d, _)| (*p, *d) != (pose, dark))
        {
            if let Some((_, _, previous)) = self.cached.take() {
                cx.drop_image(previous, Some(w));
            }
            self.cached = Some((pose, dark, art::frames(pose, dark)));
        }
        let frames = self
            .cached
            .as_ref()
            .expect("current pose artwork")
            .2
            .clone();
        canvas(
            |bounds, _, _| bounds,
            move |_, bounds, w, _| {
                let _ = w.paint_image(
                    bounds,
                    Corners::default(),
                    frames.clone(),
                    shake.unwrap_or(8),
                    false,
                );
            },
        )
        .size_full()
    }
}

/// A still from the bundled artwork keeps first launch recognizable without
/// starting another animation loop behind a dialog.
pub(crate) fn portrait(dark: bool) -> impl IntoElement {
    static LIGHT: std::sync::LazyLock<Arc<RenderImage>> =
        std::sync::LazyLock::new(|| art::frames(Pose::Normal, false));
    static DARK: std::sync::LazyLock<Arc<RenderImage>> =
        std::sync::LazyLock::new(|| art::frames(Pose::Normal, true));
    let frames = if dark { DARK.clone() } else { LIGHT.clone() };
    canvas(
        |bounds, _, _| bounds,
        move |_, bounds, w, _| {
            let _ = w.paint_image(bounds, Corners::default(), frames.clone(), 8, false);
        },
    )
    .size(px(58.))
}
