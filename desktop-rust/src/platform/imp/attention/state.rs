//! The producer invalidates old clicks immediately, before the tray thread
//! paints. Only one immutable event can own the current surface.
use super::*;
use crate::store::reminders::Delivered;
use std::sync::{LazyLock, Mutex};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Open,
    Later,
    Close,
    Undo,
}

#[derive(Clone)]
pub(super) enum Body {
    Request {
        source: String,
        summary: String,
        conversation: String,
    },
    Snoozed,
}

#[derive(Clone)]
pub(super) struct Card {
    pub id: i64,
    pub body: Body,
    pub silent_update: bool,
}

#[derive(Default)]
pub(super) struct State {
    pub card: Option<Card>,
    pub revision: u64,
    pub count: usize,
    pub dark: bool,
    awaiting: Option<i64>,
}

pub(super) static STATE: Mutex<State> = Mutex::new(State {
    card: None,
    revision: 0,
    count: 0,
    dark: false,
    awaiting: None,
});

impl State {
    fn replace(&mut self, card: Option<Card>) {
        self.card = card;
        self.revision = self.revision.wrapping_add(1);
        self.awaiting = None;
    }

    pub fn present(&mut self, event: &Delivered) -> bool {
        // Consolidated repeats may update a visible request, but must never
        // reopen a closed one, displace another session or extend its timer.
        let visible = self.card.as_ref();
        if visible.is_some_and(|c| c.id >= event.id) {
            return false;
        }
        if !event.alert_desktop
            && !matches!(visible,
            Some(Card { body: Body::Request {conversation, ..}, .. })
                if !conversation.is_empty() && conversation == &event.conversation)
        {
            return false;
        }
        let source = display(&event.source, "Agent", 26);
        let summary = display(
            &event.message,
            copy(
                "请打开会话查看请求",
                "Open the chat to review this request",
                "Revisa la solicitud en el chat",
            ),
            140,
        );
        self.replace(Some(Card {
            id: event.id,
            silent_update: !event.alert_desktop,
            body: Body::Request {
                source,
                summary,
                conversation: event.conversation.clone(),
            },
        }));
        true
    }

    pub fn dismiss(&mut self, id: i64) -> bool {
        if self.card.as_ref().is_some_and(|c| c.id == id) || self.awaiting == Some(id) {
            self.replace(None);
            return true;
        }
        false
    }

    pub fn snoozed(&mut self, id: i64) -> bool {
        if self.awaiting != Some(id) {
            return false;
        }
        self.replace(Some(Card {
            id,
            silent_update: false,
            body: Body::Snoozed,
        }));
        true
    }

    pub fn activate(&mut self, revision: u64, action: Action) -> Option<Event> {
        let card = self.card.as_ref()?;
        if self.revision != revision {
            return None;
        }
        let id = card.id;
        let next = match (&card.body, action) {
            (Body::Request { .. }, Action::Open) => Some(Event::OpenActivity(id)),
            (Body::Request { .. }, Action::Later) => Some(Event::SnoozeActivity(id)),
            (Body::Snoozed, Action::Undo) => Some(Event::UndoSnoozeActivity(id)),
            (_, Action::Close) => None,
            _ => return None,
        };
        self.replace(None);
        if action == Action::Later {
            self.awaiting = Some(id);
        }
        next
    }
}

// Never display details, session identifiers, workspace paths or credentials.
// Check the full message before abbreviating it, including text after a newline.
pub(super) fn display(input: &str, fallback: &str, limit: usize) -> String {
    static PRIVATE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)https?://|file:|[/\\]|\S+@\S+|(?:secret|password|token|auth(?:orization)?|api.?key|bearer|passwd|otp|cookie|session.?id|(?:配对|验证|授权|取件|动态)码|密钥|口令|密码)|[a-z0-9_-]{24,}|\b[0-9]{6,}\b|[\x00\x1b\u202a-\u202e\u2066-\u2069]").expect("card privacy filter")
    });
    if input.len() > 2048
        || input.trim().is_empty()
        || crate::classify::private_title(input).is_some()
        || PRIVATE.is_match(input)
    {
        return fallback.to_owned();
    }
    let single = input.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = single.graphemes(true);
    let mut prefix: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        prefix.push('…');
    }
    prefix
}

#[cfg(test)]
mod tests {
    use super::*;
    fn event(id: i64, conversation: &str, alert_desktop: bool) -> Delivered {
        Delivered {
            id,
            conversation: conversation.into(),
            alert_desktop,
            attention: true,
            message: "Approve preview?".into(),
            source: "Codex".into(),
            sound: "muted".into(),
            custom_sound: None,
            consumed: false,
        }
    }

    #[test]
    fn replacement_rejects_stale_clicks_and_unrelated_silent_sessions() {
        let mut s = State::default();
        assert!(s.present(&event(10, "A", true)));
        let pressed = s.revision;
        assert!(!s.present(&event(11, "B", false)));
        assert!(s.present(&event(12, "A", false)));
        assert!(!s.dismiss(10));
        assert!(s.activate(pressed, Action::Open).is_none());
        assert!(matches!(
            s.activate(s.revision, Action::Open),
            Some(Event::OpenActivity(12))
        ));
        assert!(!s.present(&event(13, "A", false)));
    }

    #[test]
    fn only_the_acknowledged_snooze_can_be_undone_once() {
        let mut s = State::default();
        assert!(s.present(&event(10, "A", true)));
        assert!(matches!(
            s.activate(s.revision, Action::Later),
            Some(Event::SnoozeActivity(10))
        ));
        assert!(s.card.is_none());
        assert!(!s.snoozed(11));
        assert!(s.snoozed(10));
        let version = s.revision;
        assert!(matches!(
            s.activate(version, Action::Undo),
            Some(Event::UndoSnoozeActivity(10))
        ));
        assert!(s.activate(version, Action::Undo).is_none());
        assert!(s.present(&event(11, "A", true)));
        s.activate(s.revision, Action::Later);
        assert!(s.present(&event(12, "B", true)));
        assert!(!s.snoozed(11));
        assert!(s.dismiss(12));
    }

    #[test]
    fn secrets_are_filtered_before_grapheme_truncation() {
        for input in [
            "查看\npassword=a",
            "secret:\nabc",
            "C:\\Users\\sample\\files",
            "https://example.invalid/?key=1",
            "确认验证码 089312",
            "a\u{202e}b",
        ] {
            assert_eq!(display(input, "hidden", 1), "hidden");
        }
        assert_eq!(display("👩🏽‍💻\n确认吗", "hidden", 2), "👩🏽‍💻 …");
    }
}
