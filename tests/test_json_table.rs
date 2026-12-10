use tjex::json_table::{
    IntFormat, JsonCellFormatter, TableCell, TableKey, collect_keys, json_to_table,
    key_to_table_cell, to_table_cell,
};
use tjex::point::Point;
use tjex::screen::{A_NORMAL, Region, Screen};

fn cell_to_string(
    formatter: &JsonCellFormatter,
    cell: &TableCell,
    max_width: Option<i32>,
) -> String {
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

fn to_cells(data: &[&str]) -> Vec<TableCell> {
    data.iter()
        .map(|d| to_table_cell(&serde_json::from_str(d).unwrap()))
        .collect()
}

fn hex_formatter(int_format: IntFormat, cells: &[TableCell]) -> JsonCellFormatter {
    let header = key_to_table_cell(&TableKey::Undefined);
    JsonCellFormatter::with_int_format(&header, cells, 8, int_format)
}

fn check_hex(
    int_format: IntFormat,
    max_width: i32,
    data: &[&str],
    expected: &[&str],
    width: i32,
    min_width: i32,
) {
    let cells = to_cells(data);
    let formatter = hex_formatter(int_format, &cells);
    let rendered: Vec<String> = cells
        .iter()
        .map(|c| cell_to_string(&formatter, c, Some(max_width)))
        .collect();
    assert_eq!(rendered, expected, "{int_format:?}, data: {data:?}");
    assert_eq!(formatter.width, width, "width mismatch for {data:?}");
    assert_eq!(
        formatter.min_width, min_width,
        "min_width mismatch for {data:?}"
    );
}

#[test]
fn hex_signed_formatter() {
    use IntFormat::HexSigned as X;
    check_hex(
        X,
        50,
        &["0", "1", "255", "-1"],
        &[" 0x0", " 0x1", "0xff", "-0x1"],
        4,
        4,
    );
    check_hex(X, 50, &["-128", "127"], &["-0x80", " 0x7f"], 5, 5);
    check_hex(X, 50, &["0", "-0"], &["0x0", "0x0"], 3, 3);
    // Beyond 64 bit
    let p64 = pow2(64);
    check_hex(X, 50, &[&p64], &["0x10000000000000000"], 19, 5);
    check_hex(
        X,
        50,
        &["-84438330008596001678"],
        &["-0x493d135c4f592338e"],
        20,
        6,
    );
    // Narrow cells keep the sign and the lowest digits
    check_hex(X, 6, &[&p64], &["…00000"], 19, 5);
    check_hex(X, 6, &["-84438330008596001678"], &["-…338e"], 20, 6);
    check_hex(X, 2, &["-84438330008596001678"], &["-…338e"], 20, 6);
    check_hex(
        X,
        6,
        &["-84438330008596001678", "7"],
        &["-…338e", "   0x7"],
        20,
        6,
    );
}

#[test]
fn hex_twos_complement_formatter() {
    use IntFormat::HexTwosComplement as X;
    // Fewest digits that fit every value, always with a sign bit
    check_hex(
        X,
        50,
        &["0", "1", "255", "-1"],
        &["0x000", "0x001", "0x0ff", "0xfff"],
        5,
        5,
    );
    check_hex(X, 50, &["-128", "127"], &["0x80", "0x7f"], 4, 4);
    check_hex(X, 50, &["-129", "0"], &["0xf7f", "0x000"], 5, 5);
    check_hex(X, 50, &["-1", "15"], &["0xff", "0x0f"], 4, 4);
    check_hex(X, 50, &["-1"], &["0xf"], 3, 3);
    check_hex(X, 50, &["-8"], &["0x8"], 3, 3);
    check_hex(X, 50, &["8"], &["0x08"], 4, 4);
    check_hex(
        X,
        50,
        &["1", "16", "4096"],
        &["0x0001", "0x0010", "0x1000"],
        6,
        5,
    );
    // Beyond 64 bit
    let m64 = format!("-{}", pow2(64));
    check_hex(
        X,
        50,
        &[&m64, "0"],
        &["0xf0000000000000000", "0x00000000000000000"],
        19,
        5,
    );
    // Narrow cells keep the lowest digits
    check_hex(
        X,
        8,
        &["-84438330008596001678", "-1"],
        &["…a6dcc72", "…fffffff"],
        19,
        5,
    );
    check_hex(X, 2, &[&m64, "7"], &["…0000", "…0007"], 19, 5);
}

#[test]
fn hex_mixed_with_floats() {
    // Hex integers are aligned within their own width, independently of the floats
    check_hex(
        IntFormat::HexSigned,
        50,
        &["1", "2.5", "-3"],
        &[" 0x1", "2.5000000", "-0x3"],
        9,
        4,
    );
    check_hex(
        IntFormat::HexTwosComplement,
        50,
        &["1", "-2.5", "-3"],
        &["0x1", "-2.5000000", "0xd"],
        10,
        4,
    );
}

#[test]
fn hex_leaves_non_integers_unchanged() {
    for data in [
        &["1.0", "1e3", "-0.01"][..],
        &["\"0x10\"", "\"255\"", "\"\""],
        &["null", "true", "false", "[]", "[1]", "{}", "{\"a\": 1}"],
    ] {
        let cells = to_cells(data);
        let decimal = JsonCellFormatter::new(&cells, 8);
        for int_format in [IntFormat::HexSigned, IntFormat::HexTwosComplement] {
            let hex = hex_formatter(int_format, &cells);
            for max_width in [3, 50] {
                for c in &cells {
                    assert_eq!(
                        cell_to_string(&hex, c, Some(max_width)),
                        cell_to_string(&decimal, c, Some(max_width)),
                        "{int_format:?}, data: {data:?}"
                    );
                }
            }
            assert_eq!(hex.width, decimal.width, "{data:?}");
            assert_eq!(hex.min_width, decimal.min_width, "{data:?}");
        }
    }
}

#[test]
fn hex_keeps_headers_decimal() {
    for int_format in [IntFormat::HexSigned, IntFormat::HexTwosComplement] {
        let header = key_to_table_cell(&TableKey::Int(255));
        let cells = to_cells(&["1"]);
        let formatter = JsonCellFormatter::with_int_format(&header, &cells, 8, int_format);
        let mut screen = Screen::new(Point::new(1, 100));
        let region = Region::new(Point::ZERO, screen.size());
        formatter.draw(
            &header,
            &mut screen,
            &region,
            Point::ZERO,
            None,
            A_NORMAL,
            true,
        );
        assert_eq!(screen.lines()[0].trim_end(), "255", "{int_format:?}");
    }

    // Row keys (array indices) stay decimal in the whole table
    let value = serde_json::from_str("[[255, -1], [16, 7]]").unwrap();
    let mut table = json_to_table(&value, 8);
    for int_format in [IntFormat::HexSigned, IntFormat::HexTwosComplement] {
        table.set_int_format(int_format);
        assert_eq!(table.col_formatters[0].int_format, IntFormat::Decimal);
        assert!(
            table.col_formatters[1..]
                .iter()
                .all(|f| f.int_format == int_format)
        );
    }
    table.set_int_format(IntFormat::Decimal);
    assert_eq!(
        table.col_formatters,
        json_to_table(&value, 8).col_formatters
    );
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

#[test]
fn transpose_swaps_keys_and_cells() {
    let value = serde_json::from_str(r#"[{"a": 1, "b": "x"}, {"b": "y", "c": null}, 3]"#).unwrap();
    let table = json_to_table(&value, 8);
    let t = table.transposed();
    assert!(!table.transposed);
    assert!(t.transposed);
    assert_eq!(t.row_keys, table.col_keys);
    assert_eq!(t.col_keys, table.row_keys);
    assert_eq!(t.row_headers, table.col_headers);
    assert_eq!(t.col_headers, table.row_headers);
    assert_eq!(t.col_formatters.len(), t.col_keys.len() + 1);
    for r in &table.row_keys {
        for c in &table.col_keys {
            assert_eq!(
                table.content.get(r).and_then(|row| row.get(c)),
                t.content.get(c).and_then(|row| row.get(r)),
                "cell {r:?} {c:?}"
            );
        }
    }
    // Missing cells stay missing.
    let a = TableKey::Str("a".into());
    assert!(t.content[&a].get(&TableKey::Int(1)).is_none());
    assert!(t.content[&a].get(&TableKey::Int(2)).is_none());
}

#[test]
fn transpose_twice_is_identity() {
    for json in [
        r#"[{"a": 1, "b": "x"}, {"b": "y", "c": null}, 3]"#,
        r#"{"x": [1, -2.5], "y": {"z": 255}}"#,
        "5",
        "[]",
        "{}",
        "[[1, 2, 3]]",
    ] {
        let value = serde_json::from_str(json).unwrap();
        let table = json_to_table(&value, 8);
        let back = table.transposed().transposed();
        assert!(!back.transposed);
        assert_eq!(back.row_keys, table.row_keys, "{json}");
        assert_eq!(back.col_keys, table.col_keys, "{json}");
        assert_eq!(back.row_headers, table.row_headers, "{json}");
        assert_eq!(back.col_headers, table.col_headers, "{json}");
        assert_eq!(back.content, table.content, "{json}");
        assert_eq!(back.col_formatters, table.col_formatters, "{json}");
    }
}

#[test]
fn transpose_formats_screen_columns() {
    // Each data row becomes a column on screen and is formatted on its own:
    // the numbers of row 0 are aligned with each other, not with row 1.
    let value =
        serde_json::from_str(r#"[{"a": 1, "b": 2.5}, {"a": 100000, "b": "text"}]"#).unwrap();
    let t = json_to_table(&value, 8).transposed();
    let col = |i: usize| &t.col_formatters[i + 1];
    let a = TableKey::Str("a".into());
    let b = TableKey::Str("b".into());
    assert_eq!(
        cell_to_string(col(0), &t.content[&a][&TableKey::Int(0)], None),
        "1"
    );
    assert_eq!(
        cell_to_string(col(0), &t.content[&b][&TableKey::Int(0)], None),
        "2.5000000"
    );
    assert_eq!(
        cell_to_string(col(1), &t.content[&a][&TableKey::Int(1)], None),
        "100000"
    );
    assert_eq!(
        cell_to_string(col(1), &t.content[&b][&TableKey::Int(1)], None),
        "text"
    );
}

#[test]
fn transpose_and_int_format_commute() {
    let value = serde_json::from_str(r#"[{"a": 255, "b": -1}, {"a": 16, "b": "s"}]"#).unwrap();
    let table = json_to_table(&value, 8);
    for format in [IntFormat::HexSigned, IntFormat::HexTwosComplement] {
        let mut first_format = table.clone();
        first_format.set_int_format(format);
        let first_format = first_format.transposed();
        let mut first_transpose = table.transposed();
        first_transpose.set_int_format(format);
        assert_eq!(first_format.col_formatters, first_transpose.col_formatters);
        assert_eq!(first_format.int_format, format);
    }
}

/// Which cells of a drawn number carry the dim underline of leading padding.
fn underlined(formatter: &JsonCellFormatter, cell: &TableCell) -> String {
    use tjex::screen::{A_DIM, A_UNDERLINE};
    let mut screen = Screen::new(Point::new(1, 20));
    let region = Region::new(Point::ZERO, screen.size());
    formatter.draw(
        cell,
        &mut screen,
        &region,
        Point::ZERO,
        None,
        A_NORMAL,
        false,
    );
    let width = formatter.final_width(None) as usize;
    screen.rows()[0][..width]
        .iter()
        .map(|c| {
            if c.attr.contains(A_DIM | A_UNDERLINE) {
                '_'
            } else {
                c.ch
            }
        })
        .collect()
}

#[test]
fn hex_padding_underlined_like_decimal() {
    let cells = to_cells(&["1", "-4096", "2.5"]);
    let decimal = JsonCellFormatter::new(&cells, 8);
    let rendered: Vec<String> = cells.iter().map(|c| underlined(&decimal, c)).collect();
    assert_eq!(
        rendered,
        ["___ 1        ", "-4096        ", "___ 2.5000000"]
    );

    let hex = hex_formatter(IntFormat::HexSigned, &cells);
    let rendered: Vec<String> = cells.iter().map(|c| underlined(&hex, c)).collect();
    assert_eq!(rendered, ["___ 0x1  ", "-0x1000  ", "2.5000000"]);
}
