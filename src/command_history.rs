/// Previously submitted prompt commands, browsable like a shell history.
#[derive(Clone, Debug, Default)]
pub struct CommandHistory {
    /// Oldest first, without duplicates.
    entries: Vec<String>,
    /// `Some(i)` while browsing through `entries`, `None` while editing a fresh line.
    /// Browsing ends as soon as the prompt no longer shows `entries[i]`.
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

    /// Stop browsing if the recalled entry was edited into `current`.
    fn sync(&mut self, current: &str) {
        if self.position.is_some_and(|i| self.entries[i] != current) {
            self.position = None;
        }
    }

    /// The next older entry, or `None` if there is none.
    /// `current` is remembered as the draft when browsing starts. If it equals the newest
    /// entry (e.g. it was just submitted), that entry is skipped.
    /// An edited entry counts as a fresh line: browsing starts over from the newest entry.
    pub fn older(&mut self, current: &str) -> Option<&str> {
        self.sync(current);
        let mut start = self.position.unwrap_or(self.entries.len());
        if self.position.is_none() && self.entries.last().is_some_and(|e| e == current) {
            start -= 1;
        }
        let i = start.checked_sub(1)?;
        if self.position.is_none() {
            self.draft = current.to_string();
        }
        self.position = Some(i);
        Some(&self.entries[i])
    }

    /// The next newer entry, or the draft once past the newest entry.
    /// The newest entry is skipped if it equals the draft.
    /// `None` if not browsing, including after the recalled entry was edited.
    pub fn newer(&mut self, current: &str) -> Option<&str> {
        self.sync(current);
        let mut i = self.position? + 1;
        if i + 1 == self.entries.len() && self.entries[i] == self.draft {
            i += 1;
        }
        if i < self.entries.len() {
            self.position = Some(i);
            Some(&self.entries[i])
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
        assert_eq!(h.newer("draft"), None);
        h.push(".a");
        h.push(".b");
        assert_eq!(h.older("draft"), Some(".b"));
        assert_eq!(h.older(".b"), Some(".a"));
        assert_eq!(h.older(".a"), None);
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
        assert_eq!(h.older(".b"), Some(".a"));
        h.push(".a");
        assert_eq!(h.newer(".a"), None);
        assert_eq!(h.older(".a"), Some(".b"));
        assert_eq!(h.older(".b"), None);
    }

    #[test]
    fn skip_newest_equal_to_prompt() {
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
    fn older_matches_are_not_skipped() {
        let mut h = CommandHistory::default();
        h.push(".a");
        h.push(".b");
        h.push(".c");
        assert_eq!(h.older(".a"), Some(".c"));
        assert_eq!(h.older(".c"), Some(".b"));
        assert_eq!(h.older(".b"), Some(".a"));
        assert_eq!(h.newer(".a"), Some(".b"));
        assert_eq!(h.newer(".b"), Some(".c"));
        assert_eq!(h.newer(".c"), Some(".a"));
    }

    #[test]
    fn editing_stops_browsing() {
        let mut h = CommandHistory::default();
        h.push(".a");
        h.push(".b");
        h.push(".c");
        assert_eq!(h.older("draft"), Some(".c"));
        assert_eq!(h.older(".c"), Some(".b"));
        // ".b" was edited: down has nothing to go back to.
        assert_eq!(h.newer(".b.x"), None);
        // Up starts over from the newest entry, with the edit as the new draft.
        assert_eq!(h.older(".b.x"), Some(".c"));
        assert_eq!(h.newer(".c"), Some(".b.x"));
    }

    #[test]
    fn editing_into_newest_skips_it() {
        let mut h = CommandHistory::default();
        h.push(".a");
        h.push(".b");
        assert_eq!(h.older(""), Some(".b"));
        assert_eq!(h.older(".b"), Some(".a"));
        // ".a" was edited into the newest entry, which is then skipped.
        assert_eq!(h.older(".b"), Some(".a"));
    }
}
