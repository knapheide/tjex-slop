/// Linear undo / redo history.
#[derive(Clone, Debug)]
pub struct History<T> {
    history: Vec<T>,
    position: usize,
}

impl<T: PartialEq + Clone> History<T> {
    pub fn new(default: T) -> Self {
        History {
            history: vec![default],
            position: 0,
        }
    }

    /// All states, oldest first; see [`History::position`].
    pub fn entries(&self) -> &[T] {
        &self.history
    }

    /// Index of the current state in [`History::entries`].
    pub fn position(&self) -> usize {
        self.position
    }

    pub fn current(&self) -> &T {
        &self.history[self.position]
    }

    pub fn push(&mut self, v: T) {
        if *self.current() != v {
            self.history.truncate(self.position + 1);
            self.history.push(v);
            self.position += 1;
        }
    }

    pub fn pop(&mut self, current: T) -> T {
        if current != *self.current() {
            self.push(current);
        }
        self.position = self.position.saturating_sub(1);
        self.current().clone()
    }

    pub fn redo(&mut self) -> T {
        self.position = (self.position + 1).min(self.history.len() - 1);
        self.current().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo() {
        let mut h = History::new(0);
        h.push(1);
        h.push(2);
        assert_eq!(h.pop(3), 2);
        assert_eq!(h.pop(2), 1);
        assert_eq!(h.redo(), 2);
        assert_eq!(h.redo(), 3);
        assert_eq!(h.redo(), 3);
    }
}
