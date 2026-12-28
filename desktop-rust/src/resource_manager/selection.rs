use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Marked {
    ids: BTreeSet<String>,
}

impl Marked {
    pub fn flip(&mut self, id: &str) {
        if !self.ids.insert(id.to_string()) {
            self.ids.remove(id);
        }
    }

    pub fn all(&self, visible: &[String]) -> bool {
        !visible.is_empty() && visible.iter().all(|id| self.ids.contains(id))
    }

    pub fn flip_visible(&mut self, visible: &[String]) {
        if self.all(visible) {
            for id in visible {
                self.ids.remove(id);
            }
        } else {
            self.ids.extend(visible.iter().cloned());
        }
    }

    pub fn is_marked(&self, id: &str) -> bool {
        self.ids.contains(id)
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn clear(&mut self) {
        self.ids.clear();
    }

    pub fn ordered(&self) -> Vec<String> {
        self.ids.iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_flip_and_is_marked() {
        let mut m = Marked::default();
        assert_eq!(m.len(), 0);
        assert!(!m.is_marked("a"));

        m.flip("a");
        assert!(m.is_marked("a"));
        assert_eq!(m.len(), 1);

        m.flip("a");
        assert!(!m.is_marked("a"));
        assert_eq!(m.len(), 0);
    }

    #[test]
    fn test_all_empty() {
        let m = Marked::default();
        assert!(!m.all(&[]));

        let mut m2 = Marked::default();
        m2.flip("x");
        assert!(!m2.all(&[]));
    }

    #[test]
    fn test_all_nonempty() {
        let mut m = Marked::default();
        m.flip("a");
        m.flip("b");
        assert!(m.all(&["a".to_string(), "b".to_string()]));
        assert!(!m.all(&["a".to_string(), "c".to_string()]));
    }

    #[test]
    fn test_flip_visible_preserves_hidden() {
        let mut m = Marked::default();
        m.flip("hidden1");
        m.flip("hidden2");

        let visible = vec!["visible1".to_string(), "visible2".to_string()];
        m.flip_visible(&visible);

        assert!(m.is_marked("hidden1"));
        assert!(m.is_marked("hidden2"));
        assert!(m.is_marked("visible1"));
        assert!(m.is_marked("visible2"));

        m.flip_visible(&visible);
        assert!(m.is_marked("hidden1"));
        assert!(m.is_marked("hidden2"));
        assert!(!m.is_marked("visible1"));
        assert!(!m.is_marked("visible2"));
    }

    #[test]
    fn test_overlapping_filter_sets() {
        let mut m = Marked::default();

        // Set 1: {a, b, c}
        let set1 = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        m.flip_visible(&set1);
        assert!(m.is_marked("a"));
        assert!(m.is_marked("b"));
        assert!(m.is_marked("c"));

        // Set 2: {b, c, d}
        let set2 = vec!["b".to_string(), "c".to_string(), "d".to_string()];
        m.flip_visible(&set2);
        assert_eq!(m.ordered(), vec!["a", "b", "c", "d"]);
        m.flip_visible(&set2);
        assert_eq!(m.ordered(), vec!["a"]);
    }

    #[test]
    fn test_ordered() {
        let mut m = Marked::default();
        m.flip("z");
        m.flip("a");
        m.flip("m");
        assert_eq!(m.ordered(), vec!["a", "m", "z"]);
    }

    #[test]
    fn test_clear() {
        let mut m = Marked::default();
        m.flip("x");
        m.flip("y");
        assert_eq!(m.len(), 2);
        m.clear();
        assert_eq!(m.len(), 0);
        assert!(!m.is_marked("x"));
    }
}
