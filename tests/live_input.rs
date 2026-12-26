//! Runs the application on input that grows while it is running.

use std::collections::VecDeque;
use std::io::{self, Read};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use tjex::app::{Tjex, Ui};
use tjex::config::Config;
use tjex::keys::resolve_alias;
use tjex::live_input::LiveInput;
use tjex::point::Point;
use tjex::screen::Screen;
use tjex::tempfiles::TmpFiles;

mod common;

/// Delivers what is sent to it, and ends when the sender is dropped.
struct Pipe(Receiver<io::Result<&'static str>>);

impl Read for Pipe {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Ok(chunk) = self.0.recv() else {
            return Ok(0);
        };
        let chunk = chunk?;
        buf[..chunk.len()].copy_from_slice(chunk.as_bytes());
        Ok(chunk.len())
    }
}

enum Step {
    Send(&'static str),
    /// Fail to read any more.
    Fail,
    /// End of the input.
    Close,
    Key(&'static str),
    /// Wait until the screen satisfies this.
    Until(&'static str, fn(&[String]) -> bool),
    /// The screen has to satisfy this all the time for longer than it takes
    /// to refresh.
    Stays(&'static str, fn(&[String]) -> bool),
}
use Step::*;

struct ScriptUi {
    steps: VecDeque<Step>,
    pipe: Option<Sender<io::Result<&'static str>>>,
    screen: Vec<String>,
    step_started: Instant,
}

impl ScriptUi {
    fn next_step(&mut self) {
        self.steps.pop_front();
        self.step_started = Instant::now();
    }
}

impl Ui for ScriptUi {
    fn next_key(&mut self) -> Option<String> {
        loop {
            let elapsed = self.step_started.elapsed();
            let screen = self.screen.join("\n");
            match self.steps.front() {
                None => return Some(resolve_alias("C-q").to_string()),
                Some(Send(chunk)) => self.pipe.as_ref().unwrap().send(Ok(chunk)).unwrap(),
                Some(Fail) => {
                    let error = Err(io::Error::other("broken"));
                    self.pipe.as_ref().unwrap().send(error).unwrap();
                }
                Some(Close) => self.pipe = None,
                Some(Key(key)) => {
                    let key = resolve_alias(key).to_string();
                    self.next_step();
                    return Some(key);
                }
                Some(Until(what, check)) => {
                    if !check(&self.screen) {
                        assert!(elapsed < Duration::from_secs(10), "not {what}:\n{screen}");
                        return None;
                    }
                }
                Some(Stays(what, check)) => {
                    assert!(check(&self.screen), "not {what}:\n{screen}");
                    if elapsed < Duration::from_millis(700) {
                        return None;
                    }
                }
            }
            self.next_step();
        }
    }

    fn idle(&mut self) {
        std::thread::sleep(Duration::from_millis(5));
    }

    fn size(&mut self) -> Point {
        Point::new(12, 60)
    }

    fn present(&mut self, screen: &Screen) {
        self.screen = screen.lines();
    }
}

fn run(filter: &str, config: Config, steps: Vec<Step>) {
    run_on(mpsc::channel(), filter, config, steps);
}

type Chunk = io::Result<&'static str>;

fn run_on(
    (tx, rx): (Sender<Chunk>, Receiver<Chunk>),
    filter: &str,
    config: Config,
    steps: Vec<Step>,
) {
    if !common::jq_available() {
        return;
    }
    let mut tmp = TmpFiles::default();
    let path = tmp.create(b"").unwrap();
    let live = LiveInput::start(Pipe(rx), path.clone()).unwrap();
    let mut tjex = Tjex::new(config, vec![path], filter, true).unwrap();
    tjex.set_live_input(live);
    let mut ui = ScriptUi {
        steps: steps.into(),
        pipe: Some(tx),
        screen: Vec::new(),
        step_started: Instant::now(),
    };
    assert_eq!(tjex.run(&mut ui), 0);
}

fn has(screen: &[String], text: &str) -> bool {
    screen.iter().any(|line| line.contains(text))
}

fn status(screen: &[String]) -> &str {
    screen.last().map_or("", |line| line.trim())
}

#[test]
fn follows_the_input() {
    run(
        "",
        Config::default(),
        vec![
            Until("reading", |s| status(s) == "reading…"),
            Send("{\"a\": \"one\"}\n{\"a\": \"tw"),
            Until("first value", |s| has(s, "one")),
            // The second one is not complete yet, which is not an error.
            Stays("quiet", |s| status(s) == "reading…" && !has(s, "tw")),
            Send("o\"}\n"),
            Until("second value", |s| has(s, "one") && has(s, "two")),
            Send("{\"a\": \"three\"}"),
            Close,
            Until("done", |s| has(s, "three") && status(s).is_empty()),
        ],
    );
}

#[test]
fn reports_bad_input() {
    run(
        "",
        Config::default(),
        vec![
            Send("[1] [2"),
            Close,
            Until("error", |s| status(s).contains("error") && has(s, "1")),
        ],
    );
    run(
        "",
        Config::default(),
        vec![
            Send("[1]"),
            Fail,
            Until("error", |s| status(s) == "stdin: broken" && has(s, "1")),
        ],
    );
}

#[test]
fn keeps_the_cursor() {
    run(
        "",
        Config::default(),
        vec![
            Send("\"r0\" \"r1\" \"r2\" "),
            Until("values", |s| has(s, "r2")),
            Key("KEY_DOWN"),
            Send("\"r3\" "),
            Until("new value", |s| has(s, "r3")),
            Key("\n"),
            Until("row 1", |s| has(s, "> .[1]") && !has(s, "r0")),
        ],
    );
}

#[test]
fn waits_for_the_search_to_end() {
    run(
        "",
        Config::default(),
        vec![
            Send("\"foo\" \"bar\" "),
            Until("values", |s| has(s, "bar")),
            Key("C-s"),
            Key("b"),
            Until("searching", |s| status(s).contains("search")),
            Send("\"new\" "),
            Stays("searching", |s| {
                status(s).contains("search") && !has(s, "new")
            }),
            Key("\n"),
            Until("new value", |s| has(s, "new")),
        ],
    );
}

#[test]
fn copies_what_is_shown() {
    let out = tempfile::NamedTempFile::new().unwrap();
    let config = Config {
        copy_command: Some(format!("cat > {}", out.path().display())),
        ..Config::default()
    };
    run(
        "[length, last]",
        config,
        vec![
            Send("\"foo\" "),
            Until("value", |s| has(s, "foo")),
            // Searching keeps the old output on screen.
            Key("C-s"),
            Key("f"),
            Send("\"bar\" "),
            Stays("old", |s| has(s, "foo")),
            // This ends the search and copies before there is a refresh.
            Key("M-w"),
            Until("new", |s| has(s, "bar")),
            Stays("copied", |s| status(s).starts_with("Copied.")),
        ],
    );
    if common::jq_available() {
        let copied = std::fs::read_to_string(out.path()).unwrap();
        let copied: serde_json::Value = serde_json::from_str(&copied).unwrap();
        assert_eq!(copied, serde_json::json!([1, "foo"]));
    }
}

#[test]
fn slow_filters_finish() {
    // Input that keeps coming must not cancel the runs.
    let (tx, rx) = mpsc::channel();
    let feeder = tx.clone();
    std::thread::spawn(move || {
        while feeder.send(Ok("1 ")).is_ok() {
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let steps = vec![Until("result", |s| {
        has(s, "1 299999") && !has(s, "0 0 ") && status(s) == "reading…"
    })];
    run_on(
        (tx, rx),
        "[length, last(range(300000))]",
        Config::default(),
        steps,
    );
}
