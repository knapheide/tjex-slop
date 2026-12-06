//! Minimal debug logging to a file (enabled with `--logfile`).

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

static LOGFILE: Mutex<Option<File>> = Mutex::new(None);

pub fn setup(logfile: Option<&Path>) -> std::io::Result<()> {
    if let Some(path) = logfile {
        let file = File::options().create(true).append(true).open(path)?;
        *LOGFILE.lock().unwrap() = Some(file);
    }
    Ok(())
}

pub fn debug(msg: &str) {
    if let Ok(mut guard) = LOGFILE.lock()
        && let Some(file) = guard.as_mut()
    {
        let _ = writeln!(file, "DEBUG:tjex:{msg}");
    }
}
