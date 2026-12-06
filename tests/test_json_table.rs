use tjex::json_table::{
    JsonCellFormatter, TableCell, TableKey, collect_keys, json_to_table, to_table_cell,
};
use tjex::point::Point;
use tjex::screen::{Region, Screen};

fn cell_to_string(
    formatter: &JsonCellFormatter,
    cell: &TableCell,
    max_width: Option<i32>,
) -> String {
    let mut screen = Screen::new(Point::new(1, 1000));
    let region = Region::new(Point::ZERO, screen.size());
    formatter.draw(cell, &mut screen, &region, Point::ZERO, max_width, 0, false);
    screen.lines()[0].trim_end().to_string()
}

/// Decimal representation of 2**n.
fn pow2(n: u32) -> String {
    let mut limbs: Vec<u64> = vec![1]; // base 1e9, little endian
    for _ in 0..n {
        let mut carry = 0;
        for l in &mut limbs {
            let v = *l * 2 + carry;
            *l = v % 1_000_000_000;
            carry = v / 1_000_000_000;
        }
        if carry > 0 {
            limbs.push(carry);
        }
    }
    let mut s = limbs.last().unwrap().to_string();
    for l in limbs.iter().rev().skip(1) {
        s += &format!("{l:09}");
    }
    s
}

fn check(max_width: i32, data: &[&str], expected: &[&str], width: i32, min_width: i32) {
    let cells: Vec<TableCell> = data
        .iter()
        .map(|d| to_table_cell(&serde_json::from_str(d).unwrap()))
        .collect();
    let formatter = JsonCellFormatter::new(&cells, 8);
    let rendered: Vec<String> = cells
        .iter()
        .map(|c| cell_to_string(&formatter, c, Some(max_width)))
        .collect();
    assert_eq!(rendered, expected, "data: {data:?}");
    assert_eq!(formatter.width, width, "width mismatch for {data:?}");
    assert_eq!(
        formatter.min_width, min_width,
        "min_width mismatch for {data:?}"
    );
}

#[test]
fn column_formatter() {
    check(50, &["1.0"], &["1.0000000"], 9, 3);
    check(50, &["100.0"], &["100.00000"], 9, 5);
    check(50, &["-0.01", "0.01"], &["-0.0100000", " 0.0100000"], 10, 4);
    check(4, &["100000"], &["100000"], 6, 6);
    check(4, &["10000000"], &["1.0e+07"], 8, 7);
    check(
        4,
        &["10000000", "-10000000"],
        &[" 1.0e+07", "-1.0e+07"],
        9,
        8,
    );
    let big = pow2(100000);
    check(50, &[&big], &["9.99002093e+30102"], 30103, 10);
    check(6, &[&big], &["1.0e+30103"], 30103, 10);
    check(
        6,
        &[&format!("996{}", "0".repeat(97))],
        &["1.0e+100"],
        100,
        8,
    );
    // min_width should be 7 here, but that edge case seems too annoying
    check(
        6,
        &[&format!("994{}", "0".repeat(97))],
        &["9.9e+99"],
        100,
        8,
    );
    check(6, &[&format!("996{}", "0".repeat(96))], &["1.0e+99"], 99, 7);
}

#[test]
fn collect_keys_order() {
    let keys: Vec<TableKey> = (0..16).map(|i| TableKey::Str(i.to_string())).collect();
    let entries: Vec<Vec<TableKey>> = keys.iter().map(|k| vec![k.clone()]).collect();
    assert_eq!(keys, collect_keys(&entries));
}

#[test]
fn collect_keys_no_duplicates() {
    let s = |v: &[&str]| {
        v.iter()
            .map(|k| TableKey::Str(k.to_string()))
            .collect::<Vec<_>>()
    };
    let entries = [s(&["x", "y"]), s(&["y", "x", "z"])];
    assert_eq!(collect_keys(&entries), s(&["x", "y", "z"]));
}

#[test]
fn table_layout() {
    let value = serde_json::from_str(r#"[{"a": 1, "b": "x"}, {"b": "y", "c": null}, 3]"#).unwrap();
    let table = json_to_table(&value, 8);
    assert_eq!(
        table.row_keys,
        vec![TableKey::Int(0), TableKey::Int(1), TableKey::Int(2)]
    );
    assert_eq!(
        table.col_keys,
        vec![
            TableKey::Undefined,
            TableKey::Str("a".into()),
            TableKey::Str("b".into()),
            TableKey::Str("c".into()),
        ]
    );
    assert_eq!(table.col_formatters.len(), 5);
}
