//! Integration tests driven by the json files in `tests/cases`.
//!
//! An `expect` step compares the screen text (`content`) and, if given,
//! which cells have a background color (`backgrounds`: `#` for cells with a
//! background, `.` otherwise).
//!
//! Run with `TJEX_UPDATE_CASES=1` (optionally `TJEX_UPDATE_PATTERN=<regex>`)
//! to update the expected screen contents.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;

use tjex::app::{Tjex, Ui};
use tjex::config::Config;
use tjex::jq::{Prelude, install_module};
use tjex::keys::resolve_alias;
use tjex::point::Point;
use tjex::screen::Screen;
use tjex::tempfiles::TmpFiles;

struct TestUi {
    size: Point,
    commands: Vec<Value>,
    index: usize,
    pending_keys: VecDeque<String>,
    started: Option<Instant>,
    screen: Vec<String>,
    backgrounds: Vec<String>,
    update: bool,
    done: bool,
}

impl Ui for TestUi {
    fn next_key(&mut self) -> Option<String> {
        loop {
            if let Some(key) = self.pending_keys.pop_front() {
                return Some(key);
            }
            let Some(command) = self.commands.get_mut(self.index) else {
                assert!(!self.done, "tjex did not quit");
                self.done = true;
                return Some(resolve_alias("C-q").to_string());
            };
            let timeout = || Duration::from_secs_f64(command["timeout"].as_f64().unwrap_or(0.0));
            match command["op"].as_str().unwrap() {
                "input" => {
                    self.index += 1;
                    return Some(resolve_alias(command["key"].as_str().unwrap()).to_string());
                }
                "type" => {
                    let text = command["text"].as_str().unwrap();
                    self.pending_keys.extend(text.chars().map(String::from));
                }
                "sleep" => {
                    let start = *self.started.get_or_insert_with(Instant::now);
                    if start.elapsed() < timeout() {
                        return None;
                    }
                }
                "expect" => {
                    let start = *self.started.get_or_insert_with(Instant::now);
                    let expected: Option<Vec<String>> = command
                        .get("content")
                        .and_then(|c| serde_json::from_value(c.clone()).ok());
                    let expected_backgrounds: Option<Vec<String>> = command
                        .get("backgrounds")
                        .and_then(|c| serde_json::from_value(c.clone()).ok());
                    let backgrounds_match = command.get("backgrounds").is_none()
                        || expected_backgrounds.as_ref() == Some(&self.backgrounds);
                    if start.elapsed() < timeout()
                        && (expected.as_ref() != Some(&self.screen) || !backgrounds_match)
                    {
                        return None;
                    }
                    if self.update {
                        command["content"] = serde_json::to_value(&self.screen).unwrap();
                        if command.get("backgrounds").is_some() {
                            command["backgrounds"] =
                                serde_json::to_value(&self.backgrounds).unwrap();
                        }
                    } else {
                        assert_eq!(
                            expected.as_ref(),
                            Some(&self.screen),
                            "screen mismatch in command {}:\n{}",
                            self.index,
                            self.screen.join("\n")
                        );
                        if command.get("backgrounds").is_some() {
                            assert_eq!(
                                expected_backgrounds.as_ref(),
                                Some(&self.backgrounds),
                                "background mismatch in command {}:\n{}",
                                self.index,
                                self.backgrounds.join("\n")
                            );
                        }
                    }
                }
                _ => {}
            }
            self.started = None;
            self.index += 1;
        }
    }

    fn idle(&mut self) {
        std::thread::sleep(Duration::from_millis(10));
    }

    fn size(&mut self) -> Point {
        self.size
    }

    fn present(&mut self, screen: &Screen) {
        self.screen = screen.lines();
        self.backgrounds = screen
            .rows()
            .iter()
            .map(|row| {
                row.iter()
                    .map(|c| if c.attr.bg.is_some() { '#' } else { '.' })
                    .collect()
            })
            .collect();
    }
}

fn case_paths() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("cases");
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("integration_") && n.ends_with(".json"))
        })
        .collect();
    paths.sort();
    paths
}

fn case_name(path: &Path) -> String {
    let stem = path.file_stem().unwrap().to_str().unwrap();
    stem.trim_start_matches("integration_").to_string()
}

fn program_available(program: &str) -> bool {
    std::process::Command::new(program)
        .arg("--version")
        .output()
        .is_ok()
}

/// Returns false if the case was skipped.
fn run_case(path: &Path, update: bool) -> bool {
    let mut test_case: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    println!("Running {}", case_name(path));
    for line in test_case["description"].as_str().unwrap_or("").lines() {
        println!("-- {line}");
    }

    let config: Config =
        serde_json::from_value(test_case.get("config").cloned().unwrap_or(Value::Null))
            .unwrap_or_default();
    if !program_available(&config.jq_command) {
        if std::env::var_os("TJEX_REQUIRE_ALL_JQS").is_some() {
            panic!("{} is not installed", config.jq_command);
        }
        println!("Skipping: {} is not installed", config.jq_command);
        return false;
    }

    let shape = &test_case["screen_shape"];
    let size = Point::new(
        shape[0].as_i64().unwrap() as i32,
        shape[1].as_i64().unwrap() as i32,
    );

    let mut tmp = TmpFiles::default();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let files: Vec<PathBuf> = test_case["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|input| match input {
            Value::String(p) => root.join(p),
            Value::Array(values) => {
                let content: Vec<String> = values.iter().map(|v| v.to_string()).collect();
                tmp.create(content.join("\n").as_bytes()).unwrap()
            }
            _ => panic!("invalid input {input}"),
        })
        .collect();

    // Exercise the same `include` mechanism as the binary.
    let module_dir = tempfile::tempdir().unwrap();
    install_module(module_dir.path()).unwrap();
    let mut tjex = Tjex::new(config, files, "", false).unwrap();
    tjex.set_jq_prelude(Prelude::Include(module_dir.path().to_path_buf()));
    let mut ui = TestUi {
        size,
        commands: test_case["commands"].as_array().unwrap().clone(),
        index: 0,
        pending_keys: VecDeque::new(),
        started: None,
        screen: Vec::new(),
        backgrounds: Vec::new(),
        update,
        done: false,
    };
    assert_eq!(tjex.run(&mut ui), 0);

    if update {
        test_case["commands"] = Value::Array(ui.commands);
        let mut out = serde_json::to_string_pretty(&test_case).unwrap();
        out.push('\n');
        fs::write(path, out).unwrap();
    }
    true
}

#[test]
fn integration() {
    let update = std::env::var_os("TJEX_UPDATE_CASES").is_some();
    let pattern =
        regex::Regex::new(&std::env::var("TJEX_UPDATE_PATTERN").unwrap_or_default()).unwrap();
    let paths = case_paths();
    assert!(!paths.is_empty());
    let mut failures = Vec::new();
    for path in paths {
        if update && !pattern.is_match(&case_name(&path)) {
            continue;
        }
        let name = case_name(&path);
        if std::panic::catch_unwind(|| run_case(&path, update)).is_err() {
            failures.push(name);
        }
    }
    assert!(failures.is_empty(), "failed cases: {failures:?}");
}
