//! Running jq (or a compatible implementation) in the background.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};
#[cfg(feature = "cli")]
use std::{fs, io::Write};

use regex::Regex;
use serde_json::Value;

use crate::error::{Result, TjexError};
use crate::json::dumps_str;
use crate::json_table::{Table, TableKey, json_to_table};
use crate::live_input::LiveInput;
use crate::raw_view::RawDoc;

/// The tjex builtins (`expand`, ...), as a jq module named `tjex`.
pub const MODULE: &str = include_str!("../jq/tjex.jq");

/// File name of [`MODULE`], so that `include "tjex";` finds it.
pub const MODULE_FILE: &str = "tjex.jq";

/// How the builtins are made available to a filter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Prelude {
    /// `include` the module from this directory (see [`install_module`]).
    Include(PathBuf),
    /// Prepend the text of the module to the filter. Works without a file,
    /// but breaks filters that start with `import` or `include`.
    #[default]
    Inline,
}

impl Prelude {
    /// The text to put in front of a filter. Ends with a newline, so that jq's
    /// error messages, which quote the offending line, only show the filter.
    pub fn header(&self) -> String {
        match self {
            Prelude::Include(dir) => {
                let dir = dumps_str(&dir.to_string_lossy());
                format!("include \"tjex\" {{search: {dir}}};\n")
            }
            Prelude::Inline => MODULE.to_string(),
        }
    }
}

/// The directive that includes the user's own functions from `path`, a file
/// named `<module>.jq`. It goes in front of the [`Prelude`], so that the
/// builtins, which the hotkeys rely on, win over user functions with the same
/// name and arity.
fn include_functions(path: &Path) -> String {
    let module = path.file_stem().unwrap_or_default().to_string_lossy();
    let dir = path.parent().unwrap_or(Path::new("")).to_string_lossy();
    format!(
        "include {} {{search: {}}};\n",
        dumps_str(&module),
        dumps_str(&dir)
    )
}

/// The directory tjex keeps its copy of the module in:
/// `$XDG_DATA_HOME/tjex`, or `~/.local/share/tjex`.
pub fn default_module_dir() -> Option<PathBuf> {
    crate::xdg::xdg_dir("XDG_DATA_HOME", ".local/share").map(|d| d.join("tjex"))
}

/// Write [`MODULE`] to `dir`, unless it is already there with the same
/// content (terminal application only: it needs `tempfile`). The file is replaced atomically, so that concurrently running
/// tjex instances (or a jq reading it) never see a partial file.
#[cfg(feature = "cli")]
pub fn install_module(dir: &Path) -> io::Result<()> {
    let path = dir.join(MODULE_FILE);
    if fs::read(&path).is_ok_and(|content| content == MODULE.as_bytes()) {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(MODULE.as_bytes())?;
    tmp.flush()?;
    #[cfg(unix)]
    {
        // A temp file is only readable by its owner; this is a normal file.
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o644))?;
    }
    tmp.persist(&path).map_err(|e| e.error)?;
    Ok(())
}

/// A directory with a copy of [`MODULE`] that was installed along with tjex,
/// given at build time in `TJEX_MODULE_DIR` (the nix flake sets it to the
/// package's `share/tjex`).
pub const INSTALLED_MODULE_DIR: Option<&str> = option_env!("TJEX_MODULE_DIR");

/// Include the module from [`INSTALLED_MODULE_DIR`], if tjex was built with
/// one. Otherwise install the module into [`default_module_dir`] and include
/// it from there, falling back to [`Prelude::Inline`] if that fails.
#[cfg(feature = "cli")]
pub fn setup_prelude() -> Prelude {
    if let Some(dir) = INSTALLED_MODULE_DIR.filter(|d| !d.is_empty()) {
        return Prelude::Include(PathBuf::from(dir));
    }
    let Some(dir) = default_module_dir() else {
        crate::log::debug("No module directory (HOME is not set), inlining builtins");
        return Prelude::Inline;
    };
    match install_module(&dir) {
        Ok(()) => Prelude::Include(dir),
        Err(e) => {
            crate::log::debug(&format!(
                "Could not write {}: {e}, inlining builtins",
                dir.join(MODULE_FILE).display()
            ));
            Prelude::Inline
        }
    }
}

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
/// its output as a single JSON value. With a `limit`, only that many bytes of
/// each input are read.
///
/// If `slot` is given, the child process is stored there while it runs, so
/// that it can be killed from another thread.
fn run_jq(
    program: &str,
    args: &[String],
    inputs: &[PathBuf],
    limit: Option<u64>,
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
                .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?
                .take(limit.unwrap_or(u64::MAX));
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

/// Shortest time between a finished run and the next [`Jq::refresh`].
const REFRESH_INTERVAL: Duration = Duration::from_millis(250);

/// Runs jq filters in the background, one at a time.
pub struct Jq {
    files: Vec<PathBuf>,
    extra_args: Vec<String>,
    jq_command: String,
    float_precision: i32,
    prelude: Prelude,
    functions: Option<PathBuf>,
    pub command: Option<String>,
    pending: Option<Pending>,
    pub latest_status: JqStatus,
    /// The input, if it is still growing.
    live: Option<LiveInput>,
    /// How much of `live` the last run was given.
    limit: Option<u64>,
    /// How much of `live` the last run that had an output was given.
    shown_limit: Option<u64>,
    /// The current run is due to new input, not to the user.
    refreshing: bool,
    started: Option<Instant>,
    /// When the next refresh may start.
    next_refresh: Option<Instant>,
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
            prelude: Prelude::default(),
            functions: None,
            command: None,
            pending: None,
            latest_status: JqStatus {
                message: PENDING_MESSAGE.to_string(),
                has_table: false,
                has_doc: false,
            },
            live: None,
            limit: None,
            shown_limit: None,
            refreshing: false,
            started: None,
            next_refresh: None,
        }
    }

    /// Follow an input that is still growing; its file has to be the only one.
    pub fn set_live_input(&mut self, live: LiveInput) {
        debug_assert_eq!(self.files, [live.path()]);
        self.live = Some(live);
    }

    /// Set how the builtins are made available. Takes effect with the next run.
    pub fn set_prelude(&mut self, prelude: Prelude) {
        self.prelude = prelude;
    }

    /// Set the file with the user's own jq functions: an absolute path ending
    /// in `.jq`. Every run checks whether it exists, so it can be created
    /// while tjex is running.
    pub fn set_functions(&mut self, path: PathBuf) {
        self.functions = Some(path);
    }

    fn args(&self, command: &str) -> Vec<String> {
        let filter = if command.is_empty() { "." } else { command };
        let mut args = self.extra_args.clone();
        let functions = self
            .functions
            .as_deref()
            .filter(|path| path.is_file())
            .map(include_functions)
            .unwrap_or_default();
        args.push(format!("{functions}{}{filter}", self.prelude.header()));
        args
    }

    /// Start running `command` unless it is already the current command.
    pub fn update(&mut self, command: &str, force: bool) {
        if !force && self.command.as_deref() == Some(command) {
            return;
        }
        self.start(command);
    }

    /// Run the current command again if there is new input. This never
    /// cancels a run, and leaves some time between them: every run processes
    /// the whole input again.
    pub fn refresh(&mut self) {
        let (Some(live), Some(command)) = (&self.live, &self.command) else {
            return;
        };
        if self.pending.is_some()
            || self.limit == Some(live.len())
            || self.next_refresh.is_some_and(|t| Instant::now() < t)
        {
            return;
        }
        let command = command.clone();
        self.start(&command);
        self.refreshing = true;
    }

    /// Whether the current run was started by [`Self::refresh`].
    pub fn is_refreshing(&self) -> bool {
        self.refreshing && self.pending.is_some()
    }

    fn start(&mut self, command: &str) {
        self.pending = None; // cancels the previous run
        self.refreshing = false;
        self.limit = self.live.as_ref().map(LiveInput::len);
        self.started = Some(Instant::now());

        let (tx, rx) = mpsc::channel();
        let child: ChildSlot = Arc::new(Mutex::new(None));
        let cancelled = Arc::new(AtomicBool::new(false));
        let program = self.jq_command.clone();
        let args = self.args(command);
        let files = self.files.clone();
        let limit = self.limit;
        let float_precision = self.float_precision;
        let (child2, cancelled2) = (child.clone(), cancelled.clone());
        thread::spawn(move || {
            let slot = Some((&child2, &*cancelled2));
            let result = match run_jq(&program, &args, &files, limit, slot) {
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
        if result.doc.is_some() {
            self.shown_limit = self.limit;
        }
        // Don't keep the first values waiting.
        self.next_refresh = (self.started.take())
            .filter(|_| self.limit != Some(0))
            .map(|started| Instant::now() + started.elapsed().max(REFRESH_INTERVAL));
        self.latest_status = JqStatus {
            message: result.message.clone(),
            has_table: result.table.is_some(),
            has_doc: result.doc.is_some(),
        };
        Some(result)
    }

    /// Run a command synchronously, by default the current one, on the input
    /// that the output on screen is from.
    pub fn run_plain(&self, command: Option<&str>) -> Result<Value> {
        let command = command.or(self.command.as_deref()).unwrap_or("");
        let limit = self.shown_limit.or(self.limit);
        run_jq(
            &self.jq_command,
            &self.args(command),
            &self.files,
            limit,
            None,
        )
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

    #[test]
    fn prelude_header() {
        assert_eq!(
            Prelude::Include(PathBuf::from("/a \"b\"")).header(),
            "include \"tjex\" {search: \"/a \\\"b\\\"\"};\n"
        );
        assert!(Prelude::Inline.header().ends_with('\n'));
    }

    #[test]
    fn include_functions_directive() {
        assert_eq!(
            include_functions(Path::new("/a \"b\"/my.funcs.jq")),
            "include \"my.funcs\" {search: \"/a \\\"b\\\"\"};\n"
        );
    }

    #[test]
    #[cfg(feature = "cli")]
    fn install_module_writes_and_updates() {
        let dir = tempfile::tempdir().unwrap();
        let module_dir = dir.path().join("nested").join("tjex");
        install_module(&module_dir).unwrap();
        let path = module_dir.join(MODULE_FILE);
        assert_eq!(fs::read_to_string(&path).unwrap(), MODULE);
        fs::write(&path, "stale").unwrap();
        install_module(&module_dir).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), MODULE);
        // Nothing but the module is left behind.
        assert_eq!(fs::read_dir(&module_dir).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o644);
        }
    }
}
