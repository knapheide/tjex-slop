//! Make sure the hotkey table in the README is up to date.
//! Run with `TJEX_UPDATE_README=1` to update it.

use std::fs;
use std::path::Path;

#[test]
fn readme_hotkeys() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("README.md");
    let readme = fs::read_to_string(&path).unwrap();
    let table = tjex::app::hotkey_table();

    let mut lines = readme.lines();
    let mut out = String::new();
    for l in lines.by_ref() {
        out += l;
        out += "\n";
        if l.starts_with("## Hotkeys") {
            break;
        }
    }
    out += &table;
    out += "\n";
    for l in lines.by_ref() {
        if l.starts_with("## ") {
            out += l;
            out += "\n";
            break;
        }
    }
    for l in lines {
        out += l;
        out += "\n";
    }

    if std::env::var_os("TJEX_UPDATE_README").is_some() {
        fs::write(&path, out).unwrap();
    } else {
        assert!(
            readme == out,
            "README hotkey table is out of date, run with TJEX_UPDATE_README=1"
        );
    }
}
