//! Input that is still being written, e.g. by the other end of a pipe.
//!
//! A thread copies it to a file. jq fails on input that ends in the middle of
//! a value, so [`LiveInput::len`] only counts up to the last complete one.

use std::fs::OpenOptions;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

/// Finds the ends of the top-level values in a stream of JSON values.
///
/// It only tracks nesting and strings; whether the input is valid is up to jq.
#[derive(Debug, Default)]
struct Scanner {
    /// Bytes seen so far.
    seen: u64,
    /// End of the last complete value, and the whitespace after it.
    complete: u64,
    depth: u64,
    in_string: bool,
    escaped: bool,
}

impl Scanner {
    fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.seen += 1;
            if self.in_string {
                match byte {
                    _ if self.escaped => self.escaped = false,
                    b'\\' => self.escaped = true,
                    b'"' => self.in_string = false,
                    _ => {}
                }
                if self.in_string {
                    continue;
                }
            } else {
                match byte {
                    b'"' => {
                        self.in_string = true;
                        continue;
                    }
                    b'[' | b'{' => self.depth += 1,
                    b']' | b'}' => self.depth = self.depth.saturating_sub(1),
                    // A number, `true`, ... may go on until whitespace follows.
                    b' ' | b'\t' | b'\r' | b'\n' => {}
                    _ => continue,
                }
            }
            if self.depth == 0 {
                self.complete = self.seen;
            }
        }
    }
}

#[derive(Debug, Default)]
struct State {
    len: u64,
    done: bool,
    error: Option<String>,
}

/// A file that a thread appends to until the end of its input.
#[derive(Clone, Debug)]
pub struct LiveInput {
    path: PathBuf,
    state: Arc<Mutex<State>>,
}

impl LiveInput {
    /// Start copying `input` to the (empty) file at `path`.
    pub fn start(input: impl Read + Send + 'static, path: PathBuf) -> io::Result<Self> {
        let file = OpenOptions::new().append(true).open(&path)?;
        let state = Arc::new(Mutex::new(State::default()));
        let live = LiveInput {
            path,
            state: state.clone(),
        };
        thread::spawn(move || {
            let mut scanner = Scanner::default();
            let result = copy(input, file, &mut scanner, &state);
            let mut state = state.lock().unwrap();
            // Whatever is incomplete now stays so: let jq complain about it.
            state.len = scanner.seen;
            state.done = true;
            state.error = result.err().map(|e| e.to_string());
        });
        Ok(live)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// How much of the file can be read: up to the last complete value or,
    /// at the end of the input, everything.
    pub fn len(&self) -> u64 {
        self.state.lock().unwrap().len
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// What to show in the status line: whether there may be more input, or
    /// why reading it failed.
    pub fn status(&self) -> Option<String> {
        let state = self.state.lock().unwrap();
        match &state.error {
            Some(e) => Some(format!("stdin: {e}")),
            None => (!state.done).then(|| "reading…".to_string()),
        }
    }
}

fn copy(
    mut input: impl Read,
    mut file: impl Write,
    scanner: &mut Scanner,
    state: &Mutex<State>,
) -> io::Result<()> {
    let mut buf = vec![0; 1 << 16];
    loop {
        let n = match input.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        file.write_all(&buf[..n])?;
        scanner.feed(&buf[..n]);
        state.lock().unwrap().len = scanner.complete;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete(input: &str) -> &str {
        let mut scanner = Scanner::default();
        scanner.feed(input.as_bytes());
        &input[..scanner.complete as usize]
    }

    #[test]
    fn complete_values() {
        assert_eq!(complete(""), "");
        assert_eq!(complete("{\"a\": 1}"), "{\"a\": 1}");
        assert_eq!(complete("{\"a\": 1}\n{\"a\":"), "{\"a\": 1}\n");
        assert_eq!(complete("{\"a\": [1, 2]"), "");
        assert_eq!(complete("[1][2"), "[1]");
        // More digits may follow.
        assert_eq!(complete("1 23"), "1 ");
        assert_eq!(complete("1 23\n"), "1 23\n");
        assert_eq!(complete("\"a b"), "");
        assert_eq!(complete("\"a b\""), "\"a b\"");
        assert_eq!(complete(r#"["]"] ["\"]"#), r#"["]"] "#);
        assert_eq!(complete(r#"["\\"] ["#), r#"["\\"] "#);
    }

    #[test]
    fn every_prefix_is_cut_to_whole_values() {
        let input = "{\"a\\\"}\": [1, {\"é\": \"]\"}]}\n 12 true\t\"x \\\\\" [ ]{\n}\nnull ";
        let mut scanner = Scanner::default();
        for (i, byte) in input.bytes().enumerate() {
            scanner.feed(&[byte]);
            assert_eq!(scanner.seen, i as u64 + 1);
            let values = &input[..scanner.complete as usize];
            for value in serde_json::Deserializer::from_str(values).into_iter::<serde_json::Value>()
            {
                value.unwrap();
            }
        }
        assert_eq!(scanner.complete, input.len() as u64);
    }
}
