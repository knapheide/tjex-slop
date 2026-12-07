//! Property-based tests.

use std::collections::HashSet;
use std::io::Write;
use std::process::{Command, Stdio};

use proptest::prelude::*;
use tjex::history::History;
use tjex::jq::{append_selector, key_to_selector};
use tjex::json::{Num, python_float_repr};
use tjex::json_table::{TableKey, merge_keys};

fn dedup(v: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    v.into_iter().filter(|x| seen.insert(x.clone())).collect()
}

fn jq_available() -> bool {
    let ok = Command::new("jq")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ok && std::env::var_os("TJEX_REQUIRE_ALL_JQS").is_some() {
        panic!("jq is not installed");
    }
    ok
}

/// Run `jq -c filter` on `input`, returning (success, stdout, stderr).
fn run_jq(filter: &str, input: &str) -> (bool, String, String) {
    let mut child = Command::new("jq")
        .args(["-c", filter])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(5000))]

    /// `python_float_repr` loses no information.
    #[test]
    fn float_repr_roundtrips(f in any::<f64>().prop_filter("finite", |f| f.is_finite())) {
        let s = python_float_repr(f);
        prop_assert_eq!(s.parse::<f64>().unwrap().to_bits(), f.to_bits(), "{}", s);
    }

    /// The arbitrary-precision exponent formatting agrees with the f64 path,
    /// which is exact for integers below 2**53.
    #[test]
    fn exp_decimal_matches_f64(n in -(1i64 << 53)..(1i64 << 53), precision in 0usize..12) {
        const PAD: i64 = 400;
        let via_f64 = Num::int(n.to_string()).format_exp(precision);
        // Too large for f64, so this takes the decimal path.
        let big = format!("{n}{}", "0".repeat(PAD as usize));
        let via_decimal = Num::int(big).format_exp(precision);
        let (m1, e1) = via_f64.split_once('e').unwrap();
        let (m2, e2) = via_decimal.split_once('e').unwrap();
        prop_assert_eq!(m1, m2);
        prop_assert_eq!(e1.parse::<i64>().unwrap() + PAD, e2.parse::<i64>().unwrap());
    }

    /// `merge_keys` yields each key of `a` and `b` exactly once and keeps the
    /// order of `a`.
    #[test]
    fn merge_keys_is_ordered_union(
        a in prop::collection::vec("[a-c0-9]{1,2}", 0..8).prop_map(dedup),
        b in prop::collection::vec("[a-c0-9]{1,2}", 0..8).prop_map(dedup),
    ) {
        let a_set: HashSet<String> = a.iter().cloned().collect();
        let merged = merge_keys(&a_set, &a, &b);
        let merged_set: HashSet<&String> = merged.iter().collect();
        prop_assert_eq!(merged_set.len(), merged.len(), "duplicates in {:?}", merged);
        let union: HashSet<&String> = a.iter().chain(&b).collect();
        prop_assert_eq!(merged_set, union);
        let pos = |k: &String| merged.iter().position(|x| x == k).unwrap();
        for w in a.windows(2) {
            prop_assert!(pos(&w[0]) < pos(&w[1]), "order of {:?} lost in {:?}", a, merged);
        }
    }

    /// Undoing everything and redoing everything restores the latest state.
    #[test]
    fn history_undo_redo(xs in prop::collection::vec(0u8..5, 0..10)) {
        let mut h = History::new(u8::MAX);
        for &x in &xs {
            h.push(x);
        }
        let latest = *h.current();
        for _ in 0..=xs.len() {
            h.pop(*h.current());
        }
        prop_assert_eq!(*h.current(), u8::MAX);
        for _ in 0..=xs.len() {
            h.redo();
        }
        prop_assert_eq!(*h.current(), latest);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    /// The selector generated for an arbitrary object key makes jq select
    /// that key's value.
    #[test]
    fn key_selector_works_in_jq(k in "\\PC{0,6}") {
        if !jq_available() {
            return Ok(());
        }
        let filter = append_selector("", &key_to_selector(&TableKey::Str(k.clone())));
        let input = serde_json::json!({ k: 42 }).to_string();
        let (ok, out, err) = run_jq(&filter, &input);
        prop_assert!(ok, "filter {:?}: {}", filter, err);
        prop_assert_eq!(out.trim(), "42", "filter {:?}", filter);
    }
}
