//! The tjex builtins as a jq module: used by tjex itself via `include`, and
//! usable from plain jq, jaq and gojq.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use tjex::jq::{Jq, MODULE_FILE, Prelude, install_module};
use tjex::tempfiles::TmpFiles;

const JQS: [&str; 3] = ["jq", "jaq", "gojq"];

fn available(program: &str) -> bool {
    let ok = Command::new(program)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ok && std::env::var_os("TJEX_REQUIRE_ALL_JQS").is_some() {
        panic!("{program} is not installed");
    }
    ok
}

fn input() -> Value {
    json!({"a": {"x": 1, "y": 2}, "b": 3})
}

fn expanded() -> Value {
    json!({"a.x": 1, "a.y": 2, "b": 3})
}

/// Run `command` through tjex's `Jq` with the given prelude.
fn run_tjex(program: &str, prelude: Prelude, command: &str) -> Result<Value, String> {
    let mut tmp = TmpFiles::default();
    let file = tmp.create(input().to_string().as_bytes()).unwrap();
    let mut jq = Jq::new(vec![file], false, program.to_string(), 8);
    jq.set_prelude(prelude);
    jq.run_plain(Some(command)).map_err(|e| e.msg)
}

/// Run a plain `program -c [-L lib] filter` on [`input`].
fn run_plain(program: &str, lib: Option<&Path>, filter: &str) -> Value {
    let mut cmd = Command::new(program);
    cmd.arg("-c");
    if let Some(lib) = lib {
        cmd.arg("-L").arg(lib);
    }
    let mut child = cmd
        .arg(filter)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input().to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{program}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn builtins_via_include_and_inline() {
    let dir = tempfile::tempdir().unwrap();
    install_module(dir.path()).unwrap();
    for program in JQS.into_iter().filter(|p| available(p)) {
        for prelude in [Prelude::Include(dir.path().into()), Prelude::Inline] {
            assert_eq!(
                run_tjex(program, prelude.clone(), r#"expand("a")"#).unwrap(),
                expanded(),
                "{program} {prelude:?}"
            );
            assert_eq!(
                run_tjex(program, prelude.clone(), "").unwrap(),
                input(),
                "{program} {prelude:?}"
            );
        }
    }
}

/// The user's own functions, from a file that need not exist.
#[test]
fn user_functions() {
    let dir = tempfile::tempdir().unwrap();
    install_module(dir.path()).unwrap();
    let lib = tempfile::tempdir().unwrap();
    std::fs::write(lib.path().join("mine.jq"), "def thrice: . * 3;").unwrap();
    let search = tjex::json::dumps_str(&lib.path().to_string_lossy());
    let import = format!(r#"import "mine" as m {{search: {search}}}; .b | twice | m::thrice"#);
    for program in JQS.into_iter().filter(|p| available(p)) {
        for prelude in [Prelude::Include(dir.path().into()), Prelude::Inline] {
            let context = format!("{program} {prelude:?}");
            let user = tempfile::tempdir().unwrap();
            let functions = user.path().join("functions.jq");
            let mut tmp = TmpFiles::default();
            let file = tmp.create(input().to_string().as_bytes()).unwrap();
            let mut jq = Jq::new(vec![file], false, program.to_string(), 8);
            jq.set_prelude(prelude.clone());
            jq.set_functions(functions.clone());
            let run = |command: &str| jq.run_plain(Some(command)).map_err(|e| e.msg);

            // No file: filters work, but the function is not defined.
            assert_eq!(run(".").unwrap(), input(), "{context}");
            assert!(run(".b | twice").is_err(), "{context}");

            // The file is picked up without a restart. The builtins win over
            // user functions of the same name.
            let content = "def twice: . * 2;\ndef expand($k): \"mine\"; # no newline";
            std::fs::write(&functions, content).unwrap();
            assert_eq!(run(".b | twice").unwrap(), json!(6), "{context}");
            assert_eq!(run(r#"expand("a")"#).unwrap(), expanded(), "{context}");
            if prelude != Prelude::Inline {
                assert_eq!(run(&import).unwrap(), json!(18), "{context}");
            }

            // Errors in the filter do not quote the directives before it.
            let error = run(".b | undefined_function").unwrap_err();
            assert!(!error.contains("include"), "{context}: {error}");

            // Errors point to the file.
            std::fs::write(&functions, "def broken: . *;").unwrap();
            let error = run(".").unwrap_err();
            assert!(error.contains("functions.jq"), "{context}: {error}");

            std::fs::write(&functions, "").unwrap();
            assert_eq!(run(".").unwrap(), input(), "{context}");
        }
    }
}

/// jq only accepts `import` and `include` at the very start of a program,
/// so these only work if the builtins are included rather than inlined.
#[test]
fn user_directives_with_include() {
    let dir = tempfile::tempdir().unwrap();
    install_module(dir.path()).unwrap();
    let lib = tempfile::tempdir().unwrap();
    std::fs::write(lib.path().join("mine.jq"), "def twice: . * 2;").unwrap();
    let search = tjex::json::dumps_str(&lib.path().to_string_lossy());
    let command = format!(r#"import "mine" as m {{search: {search}}}; .b | m::twice"#);
    for program in JQS.into_iter().filter(|p| available(p)) {
        assert_eq!(
            run_tjex(program, Prelude::Include(dir.path().into()), &command).unwrap(),
            json!(6),
            "{program}"
        );
        assert!(run_tjex(program, Prelude::Inline, &command).is_err());
    }
}

/// What users do: put `tjex.jq` on the module search path.
#[test]
fn plain_jq_can_include_module() {
    let dir = tempfile::tempdir().unwrap();
    install_module(dir.path()).unwrap();
    assert!(dir.path().join(MODULE_FILE).is_file());
    for program in JQS.into_iter().filter(|p| available(p)) {
        assert_eq!(
            run_plain(program, Some(dir.path()), r#"include "tjex"; expand("a")"#),
            expanded(),
            "{program}"
        );
        assert_eq!(
            run_plain(
                program,
                Some(dir.path()),
                r#"import "tjex" as t; t::expand("a")"#
            ),
            expanded(),
            "{program}"
        );
    }
}
