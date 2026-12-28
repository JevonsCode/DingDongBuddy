use std::collections::BTreeMap;

#[derive(Debug)]
pub struct BalloonIds {
    next: u32,
    active: BTreeMap<u32, i64>,
}

impl Default for BalloonIds {
    fn default() -> Self {
        Self {
            next: 2, // 1 reserved for main tray
            active: BTreeMap::new(),
        }
    }
}

impl BalloonIds {
    pub(super) fn reserve(&mut self, id: i64) -> Option<(u32, Option<u32>)> {
        if id <= 0 {
            return None;
        }

        let token = self.next;
        self.next = self.next.checked_add(1)?;

        let retired = if self.active.len() >= 32 {
            let oldest = self.active.keys().next().copied();
            if let Some(key) = oldest {
                self.active.remove(&key);
            }
            oldest
        } else {
            None
        };

        self.active.insert(token, id);
        Some((token, retired))
    }

    pub(super) fn finish(&mut self, token: u32, clicked: bool) -> Option<i64> {
        let id = self.active.remove(&token)?;
        if clicked { Some(id) } else { None }
    }

    pub(super) fn drain(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.active).into_keys().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn out_of_order_notifications() {
        let mut b = BalloonIds::default();

        let t1 = b.reserve(100).unwrap().0;
        let t2 = b.reserve(200).unwrap().0;

        // Finish in reverse order
        assert_eq!(b.finish(t2, true), Some(200));
        assert_eq!(b.finish(t1, true), Some(100));

        // Double click returns None
        assert_eq!(b.finish(t1, true), None);

        // Unknown token returns None
        assert_eq!(b.finish(999, true), None);
    }

    #[test]
    fn cap_and_retired() {
        let mut b = BalloonIds::default();

        // Fill to cap (32 active)
        for i in 1_i64..=32 {
            let (_token, retired) = b.reserve(i).unwrap();
            assert_eq!(retired, None);
        }

        // 33rd reserve should retire the oldest (smallest key)
        let (token, retired) = b.reserve(33).unwrap();
        assert_eq!(retired, Some(2)); // first allocated token was 2
        assert_eq!(token, 34);
        assert_eq!(b.active.len(), 32);
    }

    #[test]
    fn timeout_no_click() {
        let mut b = BalloonIds::default();
        let t = b.reserve(50).unwrap().0;
        assert_eq!(b.finish(t, false), None);
        assert_eq!(b.finish(t, false), None);
    }

    #[test]
    fn overflow_no_reuse() {
        let mut b = BalloonIds {
            next: u32::MAX,
            ..Default::default()
        };
        assert_eq!(b.reserve(1), None);
    }
}
