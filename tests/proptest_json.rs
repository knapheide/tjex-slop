//! Property-based tests for number formatting and table construction.

mod common;

use std::collections::HashSet;

use proptest::prelude::*;
use regex::Regex;
use serde_json::Value;

use common::*;
use tjex::json::{Num, dumps, dumps_str, python_float_repr};
use tjex::json_table::{
    JsonCellFormatter, TableCell, TableKey, collect_keys, json_to_table, merge_keys, to_table_cell,
};
use tjex::point::Point;
use tjex::raw_view::RawDoc;
use tjex::screen::{A_NORMAL, Region, Screen};

/// Draw a single cell and return the line, with trailing blanks removed.
fn render(formatter: &JsonCellFormatter, cell: &TableCell, max_width: Option<i32>) -> String {
    let mut screen = Screen::new(Point::new(1, 1000));
    let region = Region::new(Point::ZERO, screen.size());
    formatter.draw(
        cell,
        &mut screen,
        &region,
        Point::ZERO,
        max_width,
        A_NORMAL,
        false,
    );
    screen.lines()[0].trim_end().to_string()
}

/// The decimal exponent of a finite, non-zero f64, i.e. `floor(log10(|f|))`.
fn exponent_of(f: f64) -> i64 {
    format!("{f:e}").split_once('e').unwrap().1.parse().unwrap()
}

/// Half a unit in the last place of a rendered number like `-12.50` or `1.2e+07`.
fn half_ulp_of_rendering(s: &str) -> f64 {
    let (mantissa, exp) = match s.split_once('e') {
        Some((m, e)) => (m, e.parse::<i32>().unwrap()),
        None => (s, 0),
    };
    let decimals = mantissa.split_once('.').map_or(0, |(_, f)| f.len()) as i32;
    // Parsed rather than computed, which would underflow near f64::MIN_POSITIVE.
    format!("5e{}", exp - decimals - 1).parse().unwrap()
}

fn arb_table_key() -> impl Strategy<Value = TableKey> {
    prop_oneof![
        1 => Just(TableKey::Undefined),
        2 => (0usize..6).prop_map(TableKey::Int),
        4 => "[a-e]{1,2}".prop_map(TableKey::Str),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    // ---- json.rs ----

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

    /// `format_exp` has the right shape, and is within half a unit in the
    /// last place of the original value.
    #[test]
    fn format_exp_shape_and_accuracy(
        num in prop_oneof![
            arb_finite_f64().prop_map(Num::Float),
            arb_int_string().prop_map(Num::int),
        ],
        precision in 0usize..15,
    ) {
        let s = num.format_exp(precision);
        let frac = if precision == 0 { String::new() } else { format!(r"\.\d{{{precision}}}") };
        let shape = Regex::new(&format!(r"\A-?\d{frac}e[+-]\d{{2,}}\z")).unwrap();
        prop_assert!(shape.is_match(&s), "{:?} -> {}", num, s);
        let negative = match &num {
            Num::Float(f) => f.is_sign_negative(),
            Num::Int(_) => num.is_negative(),
        };
        prop_assert_eq!(s.starts_with('-'), negative, "{:?} -> {}", num, s);

        let value = match &num {
            Num::Float(f) => *f,
            Num::Int(i) => i.parse().unwrap(),
        };
        let rendered: f64 = s.parse().unwrap();
        if value.is_finite() && rendered.is_finite() {
            // Allow for rounding errors in the subtraction itself.
            let tolerance = half_ulp_of_rendering(&s) * (1.0 + 1e-9) + value.abs() * 1e-15;
            prop_assert!((rendered - value).abs() <= tolerance, "{:?} -> {}", num, s);
        }
    }

    /// `dumps` produces JSON that parses back to the same value.
    #[test]
    fn dumps_roundtrips(v in arb_json()) {
        let s = dumps(&v);
        let parsed: Value = serde_json::from_str(&s).unwrap();
        prop_assert_eq!(normalize(&parsed), normalize(&v), "{}", s);
    }

    /// The raw view's text is the value: pretty-printed JSON that parses
    /// back to it, or the plain string.
    #[test]
    fn raw_view_text_roundtrips(v in arb_json()) {
        let doc = RawDoc::new(v.clone());
        let text = doc.text();
        match &v {
            Value::String(s) => prop_assert_eq!(&text, s),
            _ => {
                let parsed: Value = serde_json::from_str(&text).unwrap();
                prop_assert_eq!(normalize(&parsed), normalize(&v), "{}", text);
            }
        }
    }

    /// Any window of lines of the raw view equals that part of all lines,
    /// and no line contains a control character.
    #[test]
    fn raw_view_windows(v in arb_json(), start in 0usize..40, count in 0usize..10) {
        let doc = RawDoc::new(v);
        let all = doc.lines(0, doc.len());
        prop_assert_eq!(all.len(), doc.len());
        let end = (start + count).min(all.len()).max(start.min(all.len()));
        prop_assert_eq!(&doc.lines(start, count)[..], &all[start.min(all.len())..end]);
        for line in &all {
            for (text, _) in line {
                prop_assert!(!text.chars().any(char::is_control), "{:?}", text);
            }
        }
    }

    /// `dumps_str` is a valid JSON string literal for the input.
    #[test]
    fn dumps_str_roundtrips(s in arb_string()) {
        prop_assert_eq!(serde_json::from_str::<String>(&dumps_str(&s)).unwrap(), s);
    }

    /// Negative zero integers are normalized away.
    #[test]
    fn negative_zero_int(zeros in 1usize..20) {
        let n = Num::int(format!("-{}", "0".repeat(zeros)));
        prop_assert_eq!(&n, &Num::Int("0".into()));
        prop_assert!(!n.is_negative());
    }

    /// `integer_digits` counts the digits before the decimal point.
    #[test]
    fn integer_digits(num in prop_oneof![
        arb_finite_f64().prop_map(Num::Float),
        arb_int_string().prop_map(Num::int),
    ]) {
        let expected = match &num {
            Num::Int(s) => s.trim_start_matches('-').len() as i32,
            Num::Float(f) if f.abs() < 1.0 => 1,
            Num::Float(f) => exponent_of(f.abs().trunc()) as i32 + 1,
        };
        prop_assert_eq!(num.integer_digits(), expected, "{:?}", num);
    }

    // ---- json_table.rs: keys ----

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

    /// If `a` and `b` agree on the order of their shared keys, the merge
    /// keeps the order of both.
    #[test]
    fn merge_keys_keeps_compatible_orders(
        a in prop::collection::vec("[a-c0-9]{1,2}", 0..8).prop_map(dedup),
        b in prop::collection::vec("[a-c0-9]{1,2}", 0..8).prop_map(dedup),
    ) {
        let a_set: HashSet<String> = a.iter().cloned().collect();
        let shared_in_a: Vec<&String> = a.iter().filter(|k| b.contains(k)).collect();
        let shared_in_b: Vec<&String> = b.iter().filter(|k| a_set.contains(*k)).collect();
        prop_assume!(shared_in_a == shared_in_b);
        let merged = merge_keys(&a_set, &a, &b);
        let pos = |k: &String| merged.iter().position(|x| x == k).unwrap();
        for list in [&a, &b] {
            for w in list.windows(2) {
                prop_assert!(
                    pos(&w[0]) < pos(&w[1]),
                    "order of {:?} lost in {:?} (a = {:?}, b = {:?})", list, merged, a, b
                );
            }
        }
    }

    /// `collect_keys` returns `Undefined` (if present), then all string keys
    /// once each, then a gapless range of indices.
    #[test]
    fn collect_keys_groups(entries in prop::collection::vec(
        prop::collection::vec(arb_table_key(), 0..6).prop_map(dedup), 0..6,
    )) {
        let keys = collect_keys(&entries);
        let all: Vec<&TableKey> = entries.iter().flatten().collect();

        let has_undefined = all.contains(&&TableKey::Undefined);
        prop_assert_eq!(keys.first() == Some(&TableKey::Undefined), has_undefined);
        let rest = &keys[has_undefined as usize..];

        let n_str = rest.iter().take_while(|k| matches!(k, TableKey::Str(_))).count();
        let strs: HashSet<&TableKey> = rest[..n_str].iter().collect();
        prop_assert_eq!(strs.len(), n_str, "duplicate string keys in {:?}", keys);
        let expected_strs: HashSet<&TableKey> =
            all.iter().copied().filter(|k| matches!(k, TableKey::Str(_))).collect();
        prop_assert_eq!(strs, expected_strs);

        let max_len = all
            .iter()
            .filter_map(|k| if let TableKey::Int(i) = k { Some(i + 1) } else { None })
            .max()
            .unwrap_or(0);
        let ints: Vec<TableKey> = (0..max_len).map(TableKey::Int).collect();
        prop_assert_eq!(&rest[n_str..], &ints[..]);
    }

    // ---- json_table.rs: tables ----

    /// Every row and cell of a value appears in its table, and every column
    /// is used by some row.
    #[test]
    fn json_to_table_is_complete(v in arb_json()) {
        let table = json_to_table(&v, 8);
        let row_set: HashSet<&TableKey> = table.row_keys.iter().collect();
        prop_assert_eq!(row_set.len(), table.row_keys.len());
        prop_assert_eq!(row_set, table.content.keys().collect::<HashSet<_>>());

        let col_set: HashSet<&TableKey> = table.col_keys.iter().collect();
        prop_assert_eq!(col_set.len(), table.col_keys.len());
        let used: HashSet<&TableKey> = table.content.values().flat_map(|r| r.keys()).collect();
        prop_assert_eq!(col_set, used);

        prop_assert_eq!(table.row_headers.len(), table.row_keys.len());
        prop_assert_eq!(table.col_headers.len(), table.col_keys.len());
        prop_assert_eq!(table.col_formatters.len(), table.col_keys.len() + 1);
    }

    /// String cells show the string itself if that is unambiguous, otherwise
    /// its JSON encoding.
    #[test]
    fn string_cells(s in arb_string()) {
        let TableCell::Str(cell) = to_table_cell(&Value::String(s.clone())) else {
            panic!("string rendered as a number");
        };
        prop_assert_eq!(cell.len, cell.s.chars().count());
        if s.is_empty() {
            prop_assert_eq!(cell.s, "\"\"");
        } else if cell.s == s {
            prop_assert_eq!(dumps_str(&s), format!("\"{s}\""));
        } else {
            prop_assert_eq!(cell.s, dumps_str(&s));
        }
    }

    /// Column formatters never draw beyond their width, and drawn numbers
    /// stay close to their actual value.
    #[test]
    fn formatter_respects_width(
        values in prop::collection::vec(prop_oneof![
            3 => arb_number(),
            1 => arb_string().prop_map(Value::String),
            1 => Just(Value::Null),
        ], 1..6),
        max_width in prop::option::of(1i32..40),
        float_precision in 1i32..12,
    ) {
        let cells: Vec<TableCell> = values.iter().map(to_table_cell).collect();
        let formatter = JsonCellFormatter::new(&cells, float_precision);
        prop_assert!(formatter.min_width <= formatter.width, "{:?}", formatter);
        let width = formatter.final_width(max_width);

        for (v, cell) in values.iter().zip(&cells) {
            let s = render(&formatter, cell, max_width);
            prop_assert!(
                s.chars().count() as i32 <= width,
                "{} rendered as {:?}, wider than {} ({:?})", v, s, width, formatter
            );
            let TableCell::Num(num) = cell else { continue };
            let s = s.trim_start();
            let rendered: f64 = s.parse().map_err(|e| {
                TestCaseError::fail(format!("{v} rendered as unparseable {s:?}: {e}"))
            })?;
            match num {
                Num::Int(i) if !s.contains('e') => prop_assert_eq!(s, i),
                _ => {
                    let value: f64 = match num {
                        Num::Float(f) => *f,
                        Num::Int(i) => i.parse().unwrap(),
                    };
                    if value.is_finite() && rendered.is_finite() {
                        let tolerance = half_ulp_of_rendering(s) * (1.0 + 1e-9)
                            + value.abs() * 1e-15;
                        prop_assert!(
                            (rendered - value).abs() <= tolerance,
                            "{} rendered as {:?}", v, s
                        );
                    }
                }
            }
        }
    }
}
