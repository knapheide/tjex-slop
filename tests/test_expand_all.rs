//! Tests for `expand_all` from the prelude, run with jq, jaq and gojq.

mod common;

use serde_json::Value;

use common::*;
use tjex::jq::PRELUDE;

/// (filter, input, expected output).
const CASES: &[(&str, &str, &str)] = &[
    // Object children are spliced in with prefixed keys; scalars are kept.
    (
        "expand_all",
        r#"{"a":{"x":1,"y":2},"b":3}"#,
        r#"{"a.x":1,"a.y":2,"b":3}"#,
    ),
    // Arrays become objects; indices become strings.
    (
        "expand_all",
        r#"[[1,2],{"a":1},5]"#,
        r#"{"0.0":1,"0.1":2,"1.a":1,"2":5}"#,
    ),
    // Only one level deep; empty children drop out, as with expand.
    (
        "expand_all",
        r#"{"a":[1,{"b":2}],"c":{}}"#,
        r#"{"a.0":1,"a.1":{"b":2}}"#,
    ),
    ("expand_all", r#"[[],[3]]"#, r#"{"1.0":3}"#),
    ("expand_all", r#"{"a":{"b":{"c":1}}}"#, r#"{"a.b":{"c":1}}"#),
    // Nothing to expand: unchanged.
    ("expand_all", r#"[1,2]"#, r#"[1,2]"#),
    ("expand_all", r#"{"a":1}"#, r#"{"a":1}"#),
    ("expand_all", r#"[]"#, r#"[]"#),
    ("expand_all", r#"{}"#, r#"{}"#),
    ("expand_all", r#"5"#, r#"5"#),
    ("expand_all", r#"null"#, r#"null"#),
    // Expanding all columns: each row is expanded on its own.
    (
        "map_values(expand_all)",
        r#"[{"a":{"x":1},"b":2},{"a":3,"c":[4]}]"#,
        r#"[{"a.x":1,"b":2},{"a":3,"c.0":4}]"#,
    ),
];

/// `v` with all object keys sorted.
fn sorted(v: &Value) -> Value {
    match v {
        Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
        Value::Object(o) => {
            let mut entries: Vec<_> = o.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(k, x)| (k.clone(), sorted(x)))
                    .collect(),
            )
        }
        _ => v.clone(),
    }
}

fn check(program: &str) {
    if !program_available(program) {
        println!("Skipping: {program} is not installed");
        return;
    }
    for (filter, input, expected) in CASES {
        let out = run_program(program, &format!("{PRELUDE}{filter}"), input);
        assert!(out.success, "{program} {filter} on {input}: {}", out.stderr);
        let actual: Value = serde_json::from_str(&out.stdout).unwrap();
        let expected: Value = serde_json::from_str(expected).unwrap();
        // gojq sorts object keys, so compare key order only for jq and jaq.
        if program == "gojq" {
            assert_eq!(
                sorted(&actual),
                sorted(&expected),
                "{program} {filter} on {input}"
            );
        } else {
            assert_eq!(
                actual.to_string(),
                expected.to_string(),
                "{program} {filter} on {input}"
            );
        }
    }
}

#[test]
fn expand_all_jq() {
    check("jq");
}

#[test]
fn expand_all_jaq() {
    check("jaq");
}

#[test]
fn expand_all_gojq() {
    check("gojq");
}
