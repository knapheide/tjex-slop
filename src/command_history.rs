/// Previously submitted prompt commands, browsable like a shell history.
#[derive(Clone, Debug, Default)]
pub struct CommandHistory {
    /// Oldest first, without duplicates.
    entries: Vec<String>,
    /// `Some(i)` while browsing through `entries`, `None` while editing a fresh line.
    position: Option<usize>,
    /// The prompt content from before browsing started.
    draft: String,
}

impl CommandHistory {
    /// Add `command` as the newest entry, removing any older copy of it, and stop browsing.
    pub fn push(&mut self, command: &str) {
        self.position = None;
        if command.trim().is_empty() {
            return;
        }
        self.entries.retain(|e| e != command);
        self.entries.push(command.to_string());
    }

    /// The next older entry, or `None` if there is none.
    /// `current` is remembered as the draft when browsing starts.
    pub fn older(&mut self, current: &str) -> Option<&str> {
        let i = match self.position {
            None => self.entries.len(),
            Some(i) => i,
        }
        .checked_sub(1)?;
        if self.position.is_none() {
            self.draft = current.to_string();
        }
        self.position = Some(i);
        Some(&self.entries[i])
    }

    /// The next newer entry, or the draft once past the newest entry.
    /// `None` if not browsing.
    pub fn newer(&mut self) -> Option<&str> {
        let i = self.position?;
        if i + 1 < self.entries.len() {
            self.position = Some(i + 1);
            Some(&self.entries[i + 1])
        } else {
            self.position = None;
            Some(&self.draft)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browse() {
        let mut h = CommandHistory::default();
        assert_eq!(h.older("draft"), None);
        assert_eq!(h.newer(), None);
        h.push(".a");
        h.push(".b");
        assert_eq!(h.older("draft"), Some(".b"));
        assert_eq!(h.older("ignored"), Some(".a"));
        assert_eq!(h.older("ignored"), None);
        assert_eq!(h.newer(), Some(".b"));
        assert_eq!(h.newer(), Some("draft"));
        assert_eq!(h.newer(), None);
    }

    #[test]
    fn push_moves_to_newest() {
        let mut h = CommandHistory::default();
        h.push(".a");
        h.push(".b");
        h.push(".a");
        h.push("  ");
        assert_eq!(h.entries, [".b", ".a"]);
    }

    #[test]
    fn push_stops_browsing() {
        let mut h = CommandHistory::default();
        h.push(".a");
        h.push(".b");
        assert_eq!(h.older(""), Some(".b"));
        assert_eq!(h.older(""), Some(".a"));
        h.push(".a");
        assert_eq!(h.newer(), None);
        assert_eq!(h.older(""), Some(".a"));
        assert_eq!(h.older(""), Some(".b"));
    }
}
