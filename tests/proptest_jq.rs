//! Property-based tests for the jq filters tjex builds. These run jq.

mod common;

use proptest::prelude::*;
use serde_json::Value;

use common::*;
use tjex::jq::{PRELUDE, append_selector, key_to_selector, keys_to_selector, standalone_selector};
use tjex::json_table::TableKey;

/// A value together with a path of keys leading into it.
fn arb_value_and_path() -> impl Strategy<Value = (Value, Vec<TableKey>)> {
    (
        arb_json(),
        prop::collection::vec(any::<prop::sample::Index>(), 0..5),
    )
        .prop_map(|(value, choices)| {
            let mut path = Vec::new();
            let mut v = &value;
            for choice in choices {
                match v {
                    Value::Array(a) if !a.is_empty() => {
                        let i = choice.index(a.len());
                        path.push(TableKey::Int(i));
                        v = &a[i];
                    }
                    Value::Object(o) if !o.is_empty() => {
                        let (k, x) = o.iter().nth(choice.index(o.len())).unwrap();
                        path.push(TableKey::Str(k.clone()));
                        v = x;
                    }
                    _ => break,
                }
            }
            (value, path)
        })
}

fn path_json(path: &[TableKey]) -> String {
    let parts: Vec<Value> = path
        .iter()
        .map(|k| match k {
            TableKey::Int(i) => Value::from(*i),
            TableKey::Str(s) => Value::from(s.clone()),
            TableKey::Undefined => unreachable!(),
        })
        .collect();
    Value::Array(parts).to_string()
}

/// Filters that leave their input unchanged.
fn arb_identity() -> impl Strategy<Value = &'static str> {
    prop::sample::select(vec!["", ".", " . ", "(.)", ".|.", ". as $x | $x"])
}

/// Small, mostly valid jq programs, in the shape users type them.
fn arb_filter() -> impl Strategy<Value = String> {
    let atom = prop::sample::select(vec![
        ".",
        ".a",
        ".[0]",
        ".[\"a b\"]",
        ".a.b",
        ".a[1]",
        ".a?",
        ".[]",
        "..",
        "keys",
        "length",
        "map(.)",
        "to_entries",
        "first",
        "[.[]]",
        "[.]",
        "{a: .}",
        "1",
        "-1",
        "\"s\"",
        "not",
        "tostring",
        "@json",
        "$__loc__",
        ". as $x | $x",
        "if . then .a else . end",
        ".a // .",
        "(.a)",
        "empty",
    ]);
    prop::collection::vec(atom, 1..4).prop_map(|atoms| atoms.join(" | "))
}

fn arb_selector() -> impl Strategy<Value = String> {
    prop_oneof![
        (0usize..3).prop_map(TableKey::Int),
        prop_oneof![Just("a".to_string()), Just("b".to_string()), arb_string()]
            .prop_map(TableKey::Str),
    ]
    .prop_map(|k| key_to_selector(&k))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    /// The selector generated for an arbitrary object key makes jq select
    /// that key's value.
    #[test]
    fn key_selector_works_in_jq(k in "\\PC{0,6}") {
        if !jq_available() {
            return Ok(());
        }
        let filter = append_selector("", &key_to_selector(&TableKey::Str(k.clone())));
        let input = serde_json::json!({ k: 42 }).to_string();
        let out = run_jq(&filter, &input);
        prop_assert!(out.success, "filter {:?}: {}", filter, out.stderr);
        prop_assert_eq!(out.stdout.trim(), "42", "filter {:?}", filter);
    }

    /// Descending into a value step by step, the way the table panel does,
    /// selects the value at that path.
    #[test]
    fn selector_chain_follows_path(
        (value, path) in arb_value_and_path(),
        prefix in arb_identity(),
        pairs in any::<bool>(),
    ) {
        if !jq_available() {
            return Ok(());
        }
        // Entering a cell appends row and column at once, entering a row only one key.
        let step = if pairs { 2 } else { 1 };
        let mut command = prefix.to_string();
        for keys in path.chunks(step) {
            let keys: Vec<&TableKey> = keys.iter().collect();
            command = append_selector(&command, &keys_to_selector(&keys));
        }
        if command.is_empty() {
            command = ".".to_string();
        }
        let input = value.to_string();
        let out = run_jq(&command, &input);
        let expected = run_jq(&format!("getpath({})", path_json(&path)), &input);
        prop_assert!(out.success, "filter {:?}: {}", command, out.stderr);
        prop_assert_eq!(out.stdout, expected.stdout, "filter {:?}", command);
    }

    /// Appending a selector to an arbitrary filter is equivalent to piping
    /// the filter's output into that selector.
    #[test]
    fn append_selector_is_pipe(
        command in arb_filter(),
        selector in arb_selector(),
        input in arb_json(),
    ) {
        if !jq_available() {
            return Ok(());
        }
        let input = input.to_string();
        let appended = append_selector(&command, &selector);
        let reference = format!("({command}) | {}", standalone_selector(&selector));
        let out = run_jq(&appended, &input);
        let expected = run_jq(&reference, &input);
        prop_assert_eq!(
            (out.success, &out.stdout),
            (expected.success, &expected.stdout),
            "{:?} vs {:?}\n{}{}", appended, reference, out.stderr, expected.stderr
        );
    }

    /// On arrays of arrays, `transp` agrees with jq's builtin `transpose`,
    /// including the null padding of ragged rows.
    #[test]
    fn transp_matches_transpose(
        rows in prop::collection::vec(prop::collection::vec(arb_json(), 0..4), 0..4),
    ) {
        if !jq_available() {
            return Ok(());
        }
        let input = Value::from(rows).to_string();
        let out = run_jq(&format!("{PRELUDE}transp"), &input);
        let expected = run_jq("transpose", &input);
        prop_assert!(out.success, "{}", out.stderr);
        prop_assert_eq!(out.stdout, expected.stdout, "input {}", input);
    }

    /// Transposing rectangular data twice gives it back, whether the input
    /// and its rows are arrays or objects.
    #[test]
    fn transp_twice_is_identity(
        n_rows in 1..4usize,
        n_cols in 1..4usize,
        outer_object in any::<bool>(),
        inner_object in any::<bool>(),
        cells in prop::collection::vec(arb_json(), 16),
    ) {
        if !jq_available() {
            return Ok(());
        }
        let container = |object: bool, items: Vec<Value>, prefix: &str| -> Value {
            if object {
                Value::Object(
                    items.into_iter().enumerate().map(|(i, v)| (format!("{prefix}{i}"), v)).collect(),
                )
            } else {
                Value::Array(items)
            }
        };
        let rows = (0..n_rows)
            .map(|r| {
                let row = (0..n_cols).map(|c| cells[r * 4 + c].clone()).collect();
                container(inner_object, row, "c")
            })
            .collect();
        let input = container(outer_object, rows, "r").to_string();
        let out = run_jq(&format!("{PRELUDE}transp | transp"), &input);
        // Compare with jq's own rendering, which may print numbers differently.
        let expected = run_jq(".", &input);
        prop_assert!(out.success, "{}", out.stderr);
        prop_assert_eq!(out.stdout, expected.stdout, "input {}", input);
    }
}
