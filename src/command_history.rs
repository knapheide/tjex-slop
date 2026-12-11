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
    /// Entries equal to `current` are skipped, so a filter that was just submitted is not
    /// offered again. `current` is remembered as the draft when browsing starts.
    pub fn older(&mut self, current: &str) -> Option<&str> {
        let start = self.position.unwrap_or(self.entries.len());
        let i = (0..start).rev().find(|&i| self.entries[i] != current)?;
        if self.position.is_none() {
            self.draft = current.to_string();
        }
        self.position = Some(i);
        Some(&self.entries[i])
    }

    /// The next newer entry, or the draft once past the newest entry.
    /// Entries equal to `current` or to the draft are skipped. `None` if not browsing.
    pub fn newer(&mut self, current: &str) -> Option<&str> {
        let start = self.position? + 1;
        let next = (start..self.entries.len())
            .find(|&i| self.entries[i] != current && self.entries[i] != self.draft);
        self.position = next;
        Some(match next {
            Some(i) => &self.entries[i],
            None => &self.draft,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browse() {
        let mut h = CommandHistory::default();
        assert_eq!(h.older("draft"), None);
        assert_eq!(h.newer("draft"), None);
        h.push(".a");
        h.push(".b");
        assert_eq!(h.older("draft"), Some(".b"));
        assert_eq!(h.older("ignored"), Some(".a"));
        assert_eq!(h.older("ignored"), None);
        assert_eq!(h.newer(".a"), Some(".b"));
        assert_eq!(h.newer(".b"), Some("draft"));
        assert_eq!(h.newer("draft"), None);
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
        assert_eq!(h.newer(".a"), None);
        assert_eq!(h.older(""), Some(".a"));
        assert_eq!(h.older(""), Some(".b"));
    }

    #[test]
    fn skip_entry_equal_to_prompt() {
        let mut h = CommandHistory::default();
        h.push(".a");
        assert_eq!(h.older(".a"), None);
        h.push(".b");
        h.push(".c");
        // Just submitted ".c": up goes straight to ".b".
        assert_eq!(h.older(".c"), Some(".b"));
        assert_eq!(h.older(".b"), Some(".a"));
        assert_eq!(h.newer(".a"), Some(".b"));
        // ".c" equals the draft, so down goes straight back to the draft.
        assert_eq!(h.newer(".b"), Some(".c"));
        assert_eq!(h.newer(".c"), None);
    }

    #[test]
    fn skip_edited_entry() {
        let mut h = CommandHistory::default();
        h.push(".a");
        h.push(".b");
        h.push(".c");
        assert_eq!(h.older("draft"), Some(".c"));
        assert_eq!(h.older(".c"), Some(".b"));
        // The recalled ".b" was edited into ".a" and ".c" respectively.
        assert_eq!(h.older(".a"), None);
        assert_eq!(h.newer(".c"), Some("draft"));
    }
}
