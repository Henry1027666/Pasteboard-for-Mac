use crate::model::{Entry, HISTORY_LIMIT, MAX_STORAGE_BYTES};

#[derive(Default)]
pub struct History {
    entries: Vec<Entry>,
}

pub enum InsertOutcome {
    Inserted,
    Promoted,
}

const PIN_KEYS: [&str; 27] = [
    "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "r", "s", "t", "u",
    "x", "y", "[", "]", ";", "'", ".", "/",
];

impl History {
    pub fn new(entries: Vec<Entry>) -> Self {
        let mut history = Self { entries };
        for entry in &mut history.entries {
            if entry.first_copied_at == 0 {
                entry.first_copied_at = entry.created_at;
            }
            if entry.copy_count == 0 {
                entry.copy_count = 1;
            }
        }
        history.sort();
        history.enforce_limits();
        history
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn ids(&self) -> Vec<String> {
        self.entries.iter().map(|entry| entry.id.clone()).collect()
    }

    pub fn insert(&mut self, mut entry: Entry) -> InsertOutcome {
        if let Some(index) = self.entries.iter().position(|item| item.id == entry.id) {
            let mut existing = self.entries.remove(index);
            existing.first_copied_at = existing.first_copy_time();
            existing.copy_count = existing.times_copied().saturating_add(1);
            existing.created_at = entry.created_at;
            existing.source_name = entry.source_name;
            existing.source_bundle = entry.source_bundle;
            self.entries.push(existing);
            self.sort();
            return InsertOutcome::Promoted;
        }

        if entry.first_copied_at == 0 {
            entry.first_copied_at = entry.created_at;
        }
        if entry.copy_count == 0 {
            entry.copy_count = 1;
        }
        entry.title.shrink_to_fit();
        self.entries.push(entry);
        self.sort();
        self.enforce_limits();
        InsertOutcome::Inserted
    }

    pub fn promote(&mut self, id: &str, timestamp: u64) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            return false;
        };
        entry.first_copied_at = entry.first_copy_time();
        entry.created_at = timestamp;
        entry.copy_count = entry.times_copied().saturating_add(1);
        self.sort();
        true
    }

    pub fn toggle_pin(&mut self, id: &str) -> bool {
        let used: Vec<&str> = self
            .entries
            .iter()
            .filter(|entry| entry.id != id)
            .filter_map(|entry| entry.pin_key.as_deref())
            .collect();
        let pin_key = PIN_KEYS
            .iter()
            .find(|key| !used.contains(*key))
            .map(|key| (*key).into());
        let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) else {
            return false;
        };
        entry.pinned = !entry.pinned;
        if entry.pinned {
            entry.pin_key = pin_key;
        } else {
            entry.pin_key = None;
        }
        self.sort();
        true
    }

    pub fn clear(&mut self, include_pinned: bool) {
        if include_pinned {
            self.entries.clear();
        } else {
            self.entries.retain(|entry| entry.pinned);
        }
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let previous = self.entries.len();
        self.entries.retain(|entry| entry.id != id);
        self.entries.len() != previous
    }

    fn sort(&mut self) {
        self.entries.sort_by(|left, right| {
            right
                .pinned
                .cmp(&left.pinned)
                .then_with(|| right.created_at.cmp(&left.created_at))
        });
    }

    fn enforce_limits(&mut self) {
        self.entries.truncate(HISTORY_LIMIT);
        let mut total_size = 0;
        let mut retained = 0;
        for entry in &self.entries {
            total_size += entry.size;
            if total_size > MAX_STORAGE_BYTES && retained > 0 {
                break;
            }
            retained += 1;
        }
        self.entries.truncate(retained);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{EntryKind, StoredItem};

    fn entry(id: &str, timestamp: u64, size: u64) -> Entry {
        Entry {
            id: id.into(),
            created_at: timestamp,
            first_copied_at: timestamp,
            copy_count: 1,
            pinned: false,
            pin_key: None,
            source_name: None,
            source_bundle: None,
            title: format!("entry {id}"),
            kind: EntryKind::Text,
            size,
            items: Vec::<StoredItem>::new(),
            thumbnail: None,
            image_width: None,
            image_height: None,
        }
    }

    #[test]
    fn newest_first_and_limited_to_fifty() {
        let mut history = History::default();
        for index in 0..55 {
            history.insert(entry(&index.to_string(), index, 1));
        }
        assert_eq!(history.entries().len(), 50);
        assert_eq!(history.entries()[0].id, "54");
        assert_eq!(history.entries()[49].id, "5");
    }

    #[test]
    fn duplicate_is_promoted_without_growing() {
        let mut history = History::default();
        history.insert(entry("a", 1, 1));
        history.insert(entry("b", 2, 1));
        history.insert(entry("a", 3, 1));
        assert_eq!(history.entries().len(), 2);
        assert_eq!(history.entries()[0].id, "a");
        assert_eq!(history.entries()[0].created_at, 3);
        assert_eq!(history.entries()[0].first_copied_at, 1);
        assert_eq!(history.entries()[0].copy_count, 2);
    }

    #[test]
    fn pinned_entries_stay_on_top_and_can_be_removed() {
        let mut history = History::default();
        history.insert(entry("a", 1, 1));
        history.insert(entry("b", 2, 1));
        assert!(history.toggle_pin("a"));
        assert_eq!(history.entries()[0].id, "a");
        assert_eq!(history.entries()[0].pin_key.as_deref(), Some("b"));
        history.clear(false);
        assert_eq!(history.entries().len(), 1);
        assert_eq!(history.entries()[0].id, "a");
        history.clear(true);
        assert!(history.entries().is_empty());
        history.insert(entry("a", 3, 1));
        assert!(history.remove("a"));
        assert!(history.entries().is_empty());
        history.insert(entry("b", 4, 1));
        assert_eq!(history.entries()[0].id, "b");
    }

    #[test]
    fn total_size_limit_keeps_at_least_one_entry() {
        let mut history = History::default();
        history.insert(entry("old", 1, 1));
        history.insert(entry("large", 2, MAX_STORAGE_BYTES + 1));
        assert_eq!(history.entries().len(), 1);
        assert_eq!(history.entries()[0].id, "large");
    }
}
