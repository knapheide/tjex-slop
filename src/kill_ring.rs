/// Emacs-style kill ring.
#[derive(Clone, Debug, Default)]
pub struct KillRing {
    ring: Vec<String>,
    kill_active: bool,
    yank_index: usize,
}

impl KillRing {
    pub fn kill(&mut self, v: &str, prepend: bool) {
        match self.ring.last_mut() {
            Some(last) if self.kill_active => {
                if prepend {
                    last.insert_str(0, v);
                } else {
                    last.push_str(v);
                }
            }
            _ => self.ring.push(v.to_string()),
        }
        self.kill_active = true;
        self.yank_index = self.ring.len() - 1;
    }

    pub fn kill_done(&mut self) {
        self.kill_active = false;
    }

    pub fn yank(&self) -> &str {
        self.ring.get(self.yank_index).map_or("", |s| s.as_str())
    }

    pub fn rotate(&mut self) -> &str {
        let n = self.ring.len().max(1);
        self.yank_index = (self.yank_index + n - 1) % n;
        self.yank()
    }
}
