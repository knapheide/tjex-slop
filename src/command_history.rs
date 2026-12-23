/// What [`CommandHistory`] keeps per entry: the prompt as edited while visiting it.
pub trait Slot {
    /// The slot for an entry that has not been visited yet.
    fn fresh(command: &str) -> Self;
    /// The text the slot shows in the prompt.
    fn content(&self) -> &str;
}

impl Slot for String {
    fn fresh(command: &str) -> Self {
        command.to_string()
    }

    fn content(&self) -> &str {
        self
    }
}

#[derive(Clone, Debug)]
struct Entry<S> {
    command: String,
    /// The edited prompt, once the entry has been visited.
    /// `None` while it is being visited: the prompt itself holds it then.
    edit: Option<S>,
}

/// Previously submitted prompt commands, browsable like a shell history.
///
/// Each entry and the draft (the line that was being typed before browsing started) is a
/// slot of type `S` that keeps its own edits, e.g. its own undo history. Moving between
/// entries swaps the prompt's slot out and the target's slot in.
#[derive(Clone, Debug)]
pub struct CommandHistory<S> {
    /// Oldest first, without duplicate commands.
    entries: Vec<Entry<S>>,
    /// `Some(i)` while visiting `entries[i]`, `None` while on the draft.
    position: Option<usize>,
    /// The draft's slot while visiting an entry.
    draft: Option<S>,
}

impl<S> Default for CommandHistory<S> {
    fn default() -> Self {
        CommandHistory {
            entries: Vec::new(),
            position: None,
            draft: None,
        }
    }
}

impl<S: Slot + Clone> CommandHistory<S> {
    /// Add `current`'s content as the newest entry, removing any older copy of it, and stop
    /// browsing. The new entry keeps `current` (e.g. its undo history); so does the prompt,
    /// which becomes a fresh draft. Edits of other entries are kept.
    pub fn push(&mut self, current: S) {
        let command = current.content().to_string();
        if let Some(i) = self.position {
            self.entries[i].edit = Some(current.clone());
        }
        self.position = None;
        self.draft = None;
        if command.trim().is_empty() {
            return;
        }
        self.entries.retain(|e| e.command != command);
        self.entries.push(Entry {
            command,
            edit: Some(current),
        });
    }

    /// The text that entry `i` shows.
    fn shown(&self, i: usize) -> &str {
        let entry = &self.entries[i];
        entry.edit.as_ref().map_or(&entry.command, |e| e.content())
    }

    /// Put the prompt's slot `current` back where it belongs.
    fn store(&mut self, current: S) {
        match self.position {
            None => self.draft = Some(current),
            Some(i) => self.entries[i].edit = Some(current),
        }
    }

    /// Move to `position` and hand out its slot.
    fn visit(&mut self, position: Option<usize>) -> S {
        self.position = position;
        match position {
            None => self.draft.take().expect("draft is stored while browsing"),
            Some(i) => {
                let entry = &mut self.entries[i];
                entry
                    .edit
                    .take()
                    .unwrap_or_else(|| S::fresh(&entry.command))
            }
        }
    }

    /// Swap the prompt's slot `current` for the next older entry's.
    /// `None` (keeping `current` in the prompt) if there is no older entry.
    /// When browsing starts, the newest entry is skipped if it shows the same text as
    /// `current` (e.g. it was just submitted).
    pub fn older(&mut self, current: S) -> Option<S> {
        let mut start = self.position.unwrap_or(self.entries.len());
        if self.position.is_none() && start > 0 && self.shown(start - 1) == current.content() {
            start -= 1;
        }
        let i = start.checked_sub(1)?;
        self.store(current);
        Some(self.visit(Some(i)))
    }

    /// Swap the prompt's slot `current` for the next newer entry's, or the draft's once past
    /// the newest entry. The newest entry is skipped if it shows the same text as the draft.
    /// `None` (keeping `current` in the prompt) if not browsing.
    pub fn newer(&mut self, current: S) -> Option<S> {
        let mut i = self.position? + 1;
        self.store(current);
        let draft = self.draft.as_ref().expect("draft is stored while browsing");
        if i + 1 == self.entries.len() && self.shown(i) == draft.content() {
            i += 1;
        }
        Some(self.visit((i < self.entries.len()).then_some(i)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A prompt holding a `String` slot, driven like the app drives the real one.
    struct Prompt {
        text: String,
        history: CommandHistory<String>,
    }

    impl Prompt {
        fn new() -> Self {
            Prompt {
                text: String::new(),
                history: CommandHistory::default(),
            }
        }

        fn submit(&mut self, text: &str) {
            self.text = text.to_string();
            self.history.push(self.text.clone());
        }

        fn up(&mut self) -> &str {
            if let Some(t) = self.history.older(self.text.clone()) {
                self.text = t;
            }
            &self.text
        }

        fn down(&mut self) -> &str {
            if let Some(t) = self.history.newer(self.text.clone()) {
                self.text = t;
            }
            &self.text
        }

        fn commands(&self) -> Vec<&str> {
            self.history
                .entries
                .iter()
                .map(|e| e.command.as_str())
                .collect()
        }
    }

    #[test]
    fn browse() {
        let mut p = Prompt::new();
        p.text = "draft".into();
        assert_eq!(p.up(), "draft");
        assert_eq!(p.down(), "draft");
        p.submit(".a");
        p.submit(".b");
        p.text = "draft".into();
        assert_eq!(p.up(), ".b");
        assert_eq!(p.up(), ".a");
        assert_eq!(p.up(), ".a");
        assert_eq!(p.down(), ".b");
        assert_eq!(p.down(), "draft");
        assert_eq!(p.down(), "draft");
    }

    #[test]
    fn push_moves_to_newest() {
        let mut p = Prompt::new();
        p.submit(".a");
        p.submit(".b");
        p.submit(".a");
        p.submit("  ");
        assert_eq!(p.commands(), [".b", ".a"]);
    }

    #[test]
    fn skip_newest_equal_to_prompt() {
        let mut p = Prompt::new();
        p.submit(".a");
        assert_eq!(p.up(), ".a");
        p.submit(".b");
        p.submit(".c");
        // Just submitted ".c": up goes straight to ".b".
        assert_eq!(p.up(), ".b");
        assert_eq!(p.up(), ".a");
        assert_eq!(p.down(), ".b");
        // ".c" equals the draft, so down goes straight back to the draft.
        assert_eq!(p.down(), ".c");
        assert_eq!(p.down(), ".c");
    }

    #[test]
    fn older_matches_are_not_skipped() {
        let mut p = Prompt::new();
        p.submit(".a");
        p.submit(".b");
        p.submit(".c");
        p.text = ".a".into();
        assert_eq!(p.up(), ".c");
        assert_eq!(p.up(), ".b");
        assert_eq!(p.up(), ".a");
        assert_eq!(p.down(), ".b");
        assert_eq!(p.down(), ".c");
        assert_eq!(p.down(), ".a");
    }

    #[test]
    fn edits_are_kept_per_entry() {
        let mut p = Prompt::new();
        p.submit(".a");
        p.submit(".b");
        p.text = "draft".into();
        assert_eq!(p.up(), ".b");
        p.text = ".b.x".into();
        assert_eq!(p.up(), ".a");
        p.text = ".a.y".into();
        assert_eq!(p.down(), ".b.x");
        assert_eq!(p.down(), "draft");
        assert_eq!(p.up(), ".b.x");
        assert_eq!(p.up(), ".a.y");
    }

    #[test]
    fn submitting_keeps_other_edits() {
        let mut p = Prompt::new();
        p.submit(".a");
        p.submit(".b");
        p.text = String::new();
        assert_eq!(p.up(), ".b");
        assert_eq!(p.up(), ".a");
        p.submit(".a.y");
        assert_eq!(p.commands(), [".a", ".b", ".a.y"]);
        // The new entry is skipped as it equals the prompt; the edited ".a" keeps its edit.
        assert_eq!(p.up(), ".b");
        assert_eq!(p.up(), ".a.y");
        assert_eq!(p.down(), ".b");
        assert_eq!(p.down(), ".a.y");
    }
}
