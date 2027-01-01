use super::format::Candidate;

// A bundle may contain multiple revisions with the same ID. Selecting one
// must never cause another row (especially an online one) to be fetched.
#[derive(Clone, Default)]
pub(super) struct Selection {
    checked: Vec<bool>,
    pub count: usize,
    pub online: usize,
}

impl Selection {
    pub fn new(items: &[Candidate], all: bool) -> Self {
        Self {
            checked: vec![all; items.len()],
            count: if all { items.len() } else { 0 },
            online: if all {
                items.iter().filter(|i| i.link.is_some()).count()
            } else {
                0
            },
        }
    }
    pub fn contains(&self, index: usize) -> bool {
        self.checked.get(index).copied().unwrap_or(false)
    }
    pub fn toggle(&mut self, items: &[Candidate], index: usize) {
        let (Some(item), Some(value)) = (items.get(index), self.checked.get_mut(index)) else {
            return;
        };
        *value = !*value;
        let online = usize::from(item.link.is_some());
        if *value {
            self.count += 1;
            self.online += online;
        } else {
            self.count -= 1;
            self.online -= online;
        }
    }
    pub fn collect(&self, items: &[Candidate]) -> Vec<Candidate> {
        self.checked
            .iter()
            .zip(items)
            .filter(|(checked, _)| **checked)
            .map(|(_, item)| item.clone())
            .collect()
    }
}
