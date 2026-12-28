use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(any(windows, target_os = "macos", test))]
use super::Event;

#[derive(Clone, Debug)]
pub(crate) struct Monitoring(Arc<AtomicUsize>);

impl Monitoring {
    pub(crate) fn new(enabled: bool) -> Self {
        Self(Arc::new(AtomicUsize::new(usize::from(enabled))))
    }

    pub(crate) fn get(&self) -> bool {
        self.0.load(Ordering::Acquire) & 1 != 0
    }

    pub(crate) fn set(&self, value: bool) {
        // The low bit is the current setting. Each actual transition invalidates
        // captures still decoding a picture or waiting for the database lock.
        let _ = self
            .0
            .try_update(Ordering::AcqRel, Ordering::Acquire, |epoch| {
                (epoch & 1 != usize::from(value)).then(|| epoch.wrapping_add(1))
            });
    }

    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn session(&self) -> impl Fn() -> bool + Send + 'static + use<> {
        let state = self.0.clone();
        let start = state.load(Ordering::Acquire);
        move || start & 1 != 0 && state.load(Ordering::Acquire) == start
    }
}

#[cfg(test)]
pub(super) fn entries(monitoring: bool) -> Vec<(usize, &'static str, Event)> {
    mode_entries(monitoring, false)
}

#[cfg(any(windows, target_os = "macos", test))]
pub(super) fn mode_entries(monitoring: bool, only: bool) -> Vec<(usize, &'static str, Event)> {
    let status_label = if monitoring {
        "暂停剪贴板监听（监听中）"
    } else {
        "恢复剪贴板监听（已暂停）"
    };

    let mut items = vec![
        (1, "打开 DingDong", Event::Toggle),
        (4, "打开剪贴板", Event::Clipboard),
        (5, "已连接设备", Event::Devices),
        (6, status_label, Event::SetMonitoring(!monitoring)),
        (
            7,
            if only {
                "剪贴板历史"
            } else {
                "资源管理"
            },
            Event::ResourceManager,
        ),
        (2, "设置", Event::Settings),
    ];
    if !only {
        let label = match crate::locale::language_code() {
            "zh" => "待我处理",
            "es" => "Pendientes",
            _ => "Needs my input",
        };
        items.insert(1, (9, label, Event::PendingRequests));
    }
    if cfg!(feature = "preview") {
        items.push((8, "开发测试面板", Event::DevPanel));
    }
    items.push((3, "退出", Event::Quit));
    items
}

#[cfg(any(windows, target_os = "macos", test))]
pub(super) fn selection(entries: Vec<(usize, &'static str, Event)>, id: i32) -> Option<Event> {
    entries
        .into_iter()
        .find(|(command, _, _)| *command as i32 == id)
        .map(|(_, _, event)| event)
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn mac_badge(count: usize, language: &str) -> (String, String) {
    if count == 0 {
        return (String::new(), "DingDong".into());
    }
    let text = match language {
        "zh" => format!("DingDong · {count} 项待我处理"),
        "es" => format!("DingDong · Pendientes: {count}"),
        _ => format!("DingDong · Needs my input: {count}"),
    };
    let badge = if count > 99 {
        "99+".into()
    } else {
        count.to_string()
    };
    (badge, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_status_tracks_open_requests_and_clears_after_reply() {
        let labels = [0, 1, 2, 1, 0].map(|n| mac_badge(n, "zh"));
        assert_eq!(labels[0], (String::new(), "DingDong".into()));
        assert_eq!(labels[1], labels[3]);
        assert_eq!(labels[3].1, "DingDong · 1 项待我处理");
        assert_eq!(labels[4], labels[0]);
        assert_eq!(
            mac_badge(128, "en"),
            ("99+".into(), "DingDong · Needs my input: 128".into())
        );
        assert!(mac_badge(1, "es").1.contains("Pendientes"));
    }

    #[test]
    fn test_entries_destinations() {
        let clipboard_only = mode_entries(false, true);
        assert_eq!(clipboard_only[4].1, "剪贴板历史");
        assert!(matches!(
            selection(clipboard_only, 7),
            Some(Event::ResourceManager)
        ));
        assert_eq!(entries(false)[5].1, "资源管理");
        assert!(selection(mode_entries(false, true), 9).is_none());
        assert!(matches!(
            selection(entries(false), 9),
            Some(Event::PendingRequests)
        ));
        assert!(matches!(selection(entries(false), 1), Some(Event::Toggle)));
        assert!(matches!(
            selection(entries(false), 2),
            Some(Event::Settings)
        ));
        assert!(matches!(selection(entries(false), 3), Some(Event::Quit)));
        assert!(matches!(
            selection(entries(false), 4),
            Some(Event::Clipboard)
        ));
        assert!(matches!(selection(entries(false), 5), Some(Event::Devices)));
        assert!(matches!(
            selection(entries(false), 7),
            Some(Event::ResourceManager)
        ));
        assert!(selection(entries(false), 0).is_none());
        assert!(selection(entries(false), 99).is_none());
    }

    #[test]
    fn test_shared_setting_toggle() {
        let monitoring = Monitoring::new(false);
        let clone = monitoring.clone();

        let first = entries(monitoring.get());
        assert_eq!(first[4].1, "恢复剪贴板监听（已暂停）");
        clone.set(true);
        assert!(monitoring.get());
        let updated = entries(monitoring.get());
        assert_eq!(updated[4].1, "暂停剪贴板监听（监听中）");
        assert!(matches!(
            selection(updated, 6),
            Some(Event::SetMonitoring(false))
        ));
        // Another UI can change monitoring while the native menu is still open.
        assert!(matches!(
            selection(first, 6),
            Some(Event::SetMonitoring(true))
        ));
    }
}
