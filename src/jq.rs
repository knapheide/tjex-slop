//! Running jq (or a compatible implementation) in the background.

use std::fs::File;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::Duration;

use regex::Regex;
use serde_json::Value;

use crate::error::{Result, TjexError};
use crate::json::dumps_str;
use crate::json_table::{Table, TableKey, json_to_table};
use crate::raw_view::RawDoc;

pub const PRELUDE: &str = include_str!("resources/builtins.jq");

static IDENTIFIER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[a-zA-Z_][a-zA-Z0-9_]*\z").unwrap());

static SELECTOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#"\A(?:\s*(\.\[("[^\]"\\]*"|\d+)\]|.[a-zA-Z_][a-zA-Z0-9_]*)"#,
        r#"(\.?\[("[^\]"\\]*"|\d+)\]|.[a-zA-Z_][a-zA-Z0-9_]*)*\s*)\z"#,
    ))
    .unwrap()
});

pub fn key_to_selector(key: &TableKey) -> String {
    match key {
        TableKey::Undefined => String::new(),
        TableKey::Str(s) if IDENTIFIER.is_match(s) => format!(".{s}"),
        TableKey::Str(s) => format!("[{}]", dumps_str(s)),
        TableKey::Int(i) => format!("[{i}]"),
    }
}

pub fn keys_to_selector(keys: &[&TableKey]) -> String {
    keys.iter().map(|k| key_to_selector(k)).collect()
}

pub fn append_filter(command: &str, filter: &str) -> String {
    if command.is_empty() {
        filter.to_string()
    } else {
        format!("{command} | {filter}")
    }
}

pub fn standalone_selector(selector: &str) -> String {
    if selector.starts_with('.') {
        selector.to_string()
    } else {
        format!(".{selector}")
    }
}

pub fn append_selector(command: &str, selector: &str) -> String {
    if command.is_empty() {
        return standalone_selector(selector);
    }
    if SELECTOR.is_match(command.rsplit('|').next().unwrap_or("")) {
        return format!("{command}{selector}");
    }
    format!("{command} | {}", standalone_selector(selector))
}

type ChildSlot = Arc<Mutex<Option<Child>>>;

/// Run `program args...` with the concatenated `inputs` on stdin and parse
/// its output as a single JSON value.
///
/// If `slot` is given, the child process is stored there while it runs, so
/// that it can be killed from another thread.
fn run_jq(
    program: &str,
    args: &[String],
    inputs: &[PathBuf],
    slot: Option<(&ChildSlot, &AtomicBool)>,
) -> Result<Value> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| TjexError::new(format!("{program}: {e}")))?;

    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();

    let mut own_child = Some(child);
    if let Some((slot, cancelled)) = slot {
        let mut guard = slot.lock().unwrap();
        if cancelled.load(Ordering::SeqCst)
            && let Some(child) = own_child.as_mut()
        {
            let _ = child.kill();
        }
        *guard = own_child.take();
    }

    let inputs = inputs.to_vec();
    let feeder = thread::spawn(move || -> io::Result<()> {
        for path in inputs {
            let mut file = File::open(&path)
                .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
            if io::copy(&mut file, &mut stdin).is_err() {
                // Probably just because the jq process died.
                return Ok(());
            }
        }
        Ok(())
    });
    let stderr_reader = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    });

    let mut output = Vec::new();
    let read_result = stdout.read_to_end(&mut output);
    let stderr_text = stderr_reader.join().unwrap_or_default();

    let child = match slot {
        Some((slot, _)) => slot.lock().unwrap().take(),
        None => own_child,
    };
    let status = match child {
        Some(mut child) => child.wait()?,
        None => return Err(TjexError::new("cancelled")),
    };
    let feed_result = feeder.join().unwrap_or(Ok(()));

    feed_result?;
    if !status.success() {
        return Err(TjexError::new(stderr_text));
    }
    read_result?;
    serde_json::from_slice(&output).map_err(|e| TjexError::new(e.to_string()))
}

/// Outcome of a jq run.
#[derive(Debug, Default)]
pub struct JqResult {
    pub message: String,
    pub table: Option<Table>,
    /// The output for the raw view (also for `null`, which has no table).
    pub doc: Option<Arc<RawDoc>>,
}

#[derive(Clone, Debug)]
pub struct JqStatus {
    pub message: String,
    pub has_table: bool,
    pub has_doc: bool,
}

struct Pending {
    rx: Receiver<JqResult>,
    child: ChildSlot,
    cancelled: Arc<AtomicBool>,
}

impl Pending {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(child) = self.child.lock().unwrap().as_mut() {
            let _ = child.kill();
        }
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub const PENDING_MESSAGE: &str = "...";

/// Runs jq filters in the background, one at a time.
pub struct Jq {
    files: Vec<PathBuf>,
    extra_args: Vec<String>,
    jq_command: String,
    float_precision: i32,
    pub command: Option<String>,
    pending: Option<Pending>,
    pub latest_status: JqStatus,
}

impl Jq {
    pub fn new(files: Vec<PathBuf>, slurp: bool, jq_command: String, float_precision: i32) -> Self {
        let extra_args = if slurp || files.len() > 1 {
            vec!["--slurp".to_string()]
        } else {
            vec![]
        };
        Jq {
            files,
            extra_args,
            jq_command,
            float_precision,
            command: None,
            pending: None,
            latest_status: JqStatus {
                message: PENDING_MESSAGE.to_string(),
                has_table: false,
                has_doc: false,
            },
        }
    }

    fn args(&self, command: &str) -> Vec<String> {
        let filter = if command.is_empty() { "." } else { command };
        let mut args = self.extra_args.clone();
        args.push(format!("{PRELUDE}{filter}"));
        args
    }

    /// Start running `command` unless it is already the current command.
    pub fn update(&mut self, command: &str, force: bool) {
        if !force && self.command.as_deref() == Some(command) {
            return;
        }
        self.pending = None; // cancels the previous run

        let (tx, rx) = mpsc::channel();
        let child: ChildSlot = Arc::new(Mutex::new(None));
        let cancelled = Arc::new(AtomicBool::new(false));
        let program = self.jq_command.clone();
        let args = self.args(command);
        let files = self.files.clone();
        let float_precision = self.float_precision;
        let (child2, cancelled2) = (child.clone(), cancelled.clone());
        thread::spawn(move || {
            let result = match run_jq(&program, &args, &files, Some((&child2, &cancelled2))) {
                Ok(Value::Null) => JqResult {
                    message: "null".to_string(),
                    table: None,
                    doc: Some(Arc::new(RawDoc::new(Value::Null))),
                },
                Ok(data) => {
                    if cancelled2.load(Ordering::SeqCst) {
                        return;
                    }
                    let table = json_to_table(&data, float_precision);
                    if cancelled2.load(Ordering::SeqCst) {
                        return;
                    }
                    JqResult {
                        message: String::new(),
                        table: Some(table),
                        doc: Some(Arc::new(RawDoc::new(data))),
                    }
                }
                Err(e) => JqResult {
                    message: e.msg,
                    table: None,
                    doc: None,
                },
            };
            let _ = tx.send(result);
        });

        self.pending = Some(Pending {
            rx,
            child,
            cancelled,
        });
        self.command = Some(command.to_string());
    }

    /// Check for a result of the current run.
    ///
    /// Returns `None` if nothing is running, a result with
    /// [`PENDING_MESSAGE`] if the run is not done yet.
    pub fn status(&mut self, block: bool) -> Option<JqResult> {
        let pending = self.pending.as_ref()?;
        let received = if block {
            pending
                .rx
                .recv_timeout(Duration::from_secs(2))
                .map_err(|e| matches!(e, RecvTimeoutError::Disconnected))
        } else {
            pending
                .rx
                .try_recv()
                .map_err(|e| matches!(e, TryRecvError::Disconnected))
        };
        let result = match received {
            Ok(result) => result,
            Err(true) => JqResult {
                message: "jq worker died unexpectedly".to_string(),
                ..JqResult::default()
            },
            Err(false) => {
                self.latest_status = JqStatus {
                    message: PENDING_MESSAGE.to_string(),
                    has_table: false,
                    has_doc: false,
                };
                return Some(JqResult {
                    message: PENDING_MESSAGE.to_string(),
                    ..JqResult::default()
                });
            }
        };
        self.pending = None;
        self.latest_status = JqStatus {
            message: result.message.clone(),
            has_table: result.table.is_some(),
            has_doc: result.doc.is_some(),
        };
        Some(result)
    }

    /// Run a command synchronously, by default the current one.
    pub fn run_plain(&self, command: Option<&str>) -> Result<Value> {
        let command = command.or(self.command.as_deref()).unwrap_or("");
        run_jq(&self.jq_command, &self.args(command), &self.files, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors() {
        assert_eq!(key_to_selector(&TableKey::Str("foo".into())), ".foo");
        assert_eq!(key_to_selector(&TableKey::Str("a b".into())), "[\"a b\"]");
        assert_eq!(key_to_selector(&TableKey::Int(3)), "[3]");
        assert_eq!(append_selector("", "[3]"), ".[3]");
        assert_eq!(append_selector(".foo", "[3]"), ".foo[3]");
        assert_eq!(append_selector(".foo | .bar", ".baz"), ".foo | .bar.baz");
        assert_eq!(append_selector("map(.a)", ".b"), "map(.a) | .b");
        assert_eq!(append_selector("map(.a)", "[0]"), "map(.a) | .[0]");
    }
}
