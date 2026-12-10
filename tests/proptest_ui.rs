//! Property-based tests for the table panel, key names and the whole app.

mod common;

use std::collections::{HashSet, VecDeque};
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use proptest::prelude::*;

use common::*;
use tjex::app::{Tjex, Ui, default_bindings_info};
use tjex::config::Config;
use tjex::json_table::json_to_table;
use tjex::keys::{KEY_ALIASES, key_name, resolve_alias, reverse_alias};
use tjex::point::Point;
use tjex::screen::{A_REVERSE, Attr, Color, Region, Screen};
use tjex::table_panel::{TableAction, TablePanel};
use tjex::tempfiles::TmpFiles;

/// The table actions the panel handles by itself.
const TABLE_ACTIONS: &[TableAction] = &[
    TableAction::Up,
    TableAction::Down,
    TableAction::Left,
    TableAction::Right,
    TableAction::FirstRow,
    TableAction::LastRow,
    TableAction::NextPage,
    TableAction::PrevPage,
    TableAction::LastCol,
    TableAction::FirstCol,
    TableAction::FullWidth,
    TableAction::IncWidth,
    TableAction::DecWidth,
    TableAction::Transpose,
    TableAction::HighlightCross,
];

const HIGHLIGHT: Color = Color::Ansi(236);

/// `attr` with the highlight background.
fn with_highlight(attr: Attr) -> Attr {
    Attr {
        bg: Some(HIGHLIGHT),
        ..attr
    }
}

/// Draw `panel` on a fresh screen of the panel's size.
fn render(panel: &TablePanel, size: Point) -> Screen {
    let mut screen = Screen::new(size);
    panel.draw(&mut screen);
    screen
}

/// One line per screen row: `#` for cells with the highlight background,
/// `R` for the (reversed) cursor, `.` otherwise.
fn highlight_mask(screen: &Screen) -> Vec<String> {
    screen
        .rows()
        .iter()
        .map(|row| {
            row.iter()
                .map(|c| {
                    if c.attr.bg == Some(HIGHLIGHT) {
                        '#'
                    } else if c.attr.contains(A_REVERSE) {
                        'R'
                    } else {
                        '.'
                    }
                })
                .collect()
        })
        .collect()
}

#[test]
fn highlight_cross_marks_row_and_column() {
    let value: serde_json::Value = serde_json::from_str(
        r#"[{"a": 1, "bb": true, "c": "xyz"}, {"a": 22}, {"a": 3, "bb": false, "c": null}]"#,
    )
    .unwrap();
    let size = Point::new(5, 24);
    let mut panel = TablePanel::new(10);
    panel.highlight_background = HIGHLIGHT;
    panel.active = true;
    panel.resize(Region::new(Point::ZERO, size));
    panel.update(json_to_table(&value, 8), None);
    panel.do_action(TableAction::Down);
    panel.do_action(TableAction::Right);
    panel.clamp_cursor();

    let plain = render(&panel, size);
    assert_eq!(
        plain.lines(),
        [
            "↓     a  bb    c",
            "0 {…}  1 true  xyz",
            "1 {…} 22",
            "2 {…}  3 false null",
            "",
        ]
        .map(|l| format!("{l:24}"))
    );
    assert!(panel.do_action(TableAction::HighlightCross));
    let highlighted = render(&panel, size);
    // The row (with its header and the empty cells) and the column (with its
    // header) get the background; the cursor itself stays reversed.
    assert_eq!(
        highlight_mask(&highlighted),
        [
            "......##................",
            "......##................",
            "######RR###########.....",
            "......##................",
            "........................",
        ]
    );
    // Only the background changes.
    assert_eq!(highlighted.lines(), plain.lines());
    for (a, b) in highlighted.rows().iter().zip(plain.rows()) {
        for (ca, cb) in a.iter().zip(b) {
            assert!(ca.attr == cb.attr || ca.attr == with_highlight(cb.attr));
        }
    }

    // Transposed, the highlight follows the cursor on screen.
    panel.do_action(TableAction::Transpose);
    let transposed = render(&panel, size);
    assert_eq!(
        transposed.lines(),
        [
            "→→ 0    1   2",
            "   {…}  {…} {…}",
            "a  1    22  3",
            "bb true     false",
            "c  xyz      null",
        ]
        .map(|l| format!("{l:24}"))
    );
    assert_eq!(
        highlight_mask(&transposed),
        [
            "........###.............",
            "........###.............",
            "########RRR######.......",
            "........###.............",
            "........###.............",
        ]
    );

    // Toggling again, or leaving the table, removes it.
    panel.do_action(TableAction::HighlightCross);
    assert!(!highlight_mask(&render(&panel, size)).concat().contains('#'));
    panel.do_action(TableAction::HighlightCross);
    panel.active = false;
    assert!(!highlight_mask(&render(&panel, size)).concat().contains('#'));
}

fn arb_modifiers() -> impl Strategy<Value = KeyModifiers> {
    (0u8..8).prop_map(|bits| {
        let mut m = KeyModifiers::NONE;
        if bits & 1 != 0 {
            m |= KeyModifiers::SHIFT;
        }
        if bits & 2 != 0 {
            m |= KeyModifiers::ALT;
        }
        if bits & 4 != 0 {
            m |= KeyModifiers::CONTROL;
        }
        m
    })
}

fn special_keys() -> Vec<KeyCode> {
    let mut keys = vec![
        KeyCode::Enter,
        KeyCode::Tab,
        KeyCode::BackTab,
        KeyCode::Backspace,
        KeyCode::Esc,
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Left,
        KeyCode::Right,
        KeyCode::Home,
        KeyCode::End,
        KeyCode::PageUp,
        KeyCode::PageDown,
        KeyCode::Delete,
        KeyCode::Insert,
    ];
    keys.extend((1..=12).map(KeyCode::F));
    keys
}

fn arb_key_code() -> impl Strategy<Value = KeyCode> {
    prop_oneof![
        any::<char>().prop_map(KeyCode::Char),
        prop::sample::select(special_keys()),
    ]
}

/// Every key event a terminal can plausibly send, for exhaustive checks.
fn all_key_events() -> Vec<KeyEvent> {
    let mut codes: Vec<KeyCode> = (' '..='~').map(KeyCode::Char).collect();
    codes.extend(special_keys());
    let mut events = Vec::new();
    for code in codes {
        for bits in 0u8..8 {
            let mut m = KeyModifiers::NONE;
            for (bit, modifier) in [
                (1, KeyModifiers::SHIFT),
                (2, KeyModifiers::ALT),
                (4, KeyModifiers::CONTROL),
            ] {
                if bits & bit != 0 {
                    m |= modifier;
                }
            }
            events.push(KeyEvent::new(code, m));
        }
    }
    events
}

#[test]
fn every_bound_function_is_reachable() {
    let reachable: HashSet<String> = all_key_events().iter().filter_map(key_name).collect();
    for (panel, functions) in default_bindings_info() {
        for f in functions {
            assert!(
                f.keys.iter().any(|k| reachable.contains(resolve_alias(k))),
                "no key press triggers {panel}.{} (bound to {:?})",
                f.name,
                f.keys
            );
        }
    }
}

#[test]
fn aliases_are_consistent() {
    for &(alias, key) in KEY_ALIASES {
        assert_eq!(resolve_alias(alias), key);
        assert_eq!(resolve_alias(reverse_alias(key)), key, "alias {alias}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1000))]

    /// `key_name` never panics, and follows the curses conventions for
    /// meta and control characters.
    #[test]
    fn key_names(code in arb_key_code(), mods in arb_modifiers()) {
        let name = key_name(&KeyEvent::new(code, mods));
        let (alt, ctrl) = (mods.contains(KeyModifiers::ALT), mods.contains(KeyModifiers::CONTROL));
        if let (KeyCode::Char(c), Some(name)) = (code, &name) {
            if c.is_ascii_lowercase() && ctrl {
                let control = char::from(c as u8 - b'a' + 1).to_string();
                let expected = if alt { format!("M-{control}") } else { control };
                prop_assert_eq!(name, &expected);
            } else if !ctrl {
                let expected = if alt { format!("M-{c}") } else { c.to_string() };
                prop_assert_eq!(name, &expected);
            }
        }
        let plain = matches!(
            code,
            KeyCode::Char(_) | KeyCode::Enter | KeyCode::Tab | KeyCode::Backspace | KeyCode::Esc
        );
        if plain || !alt {
            return Ok(());
        }
        // Modified special keys never use the `M-` prefix.
        if let Some(name) = name {
            prop_assert!(!name.starts_with("M-"), "{:?} {:?} -> {}", code, mods, name);
        }
    }

    /// After any sequence of movements, the cursor is inside the table and
    /// the selected cell is visible, and drawing does not panic.
    #[test]
    fn table_cursor_stays_visible(
        value in arb_json(),
        size in (2i32..12, 4i32..60),
        max_cell_width in 1i32..30,
        actions in prop::collection::vec(prop::sample::select(TABLE_ACTIONS), 0..30),
    ) {
        let table = json_to_table(&value, 8);
        let mut panel = TablePanel::new(max_cell_width);
        panel.resize(Region::new(Point::ZERO, Point::new(size.0, size.1)));
        panel.update(table, None);
        let mut screen = Screen::new(Point::new(size.0, size.1));

        for action in actions {
            prop_assert!(panel.do_action(action));
            panel.clamp_cursor();
            screen.erase();
            panel.draw(&mut screen);
            // Rows and columns swap on `Transpose`.
            let rows = panel.table.row_keys.len() as i32;
            let cols = panel.table.col_keys.len() as i32;
            if rows == 0 || cols == 0 {
                continue;
            }
            let cursor = panel.cursor;
            prop_assert!((0..rows).contains(&cursor.y), "row {} of {} after {:?}", cursor.y, rows, action);
            prop_assert!((0..cols).contains(&cursor.x), "col {} of {} after {:?}", cursor.x, cols, action);

            let base = panel.state().content_base;
            let max_width = panel.max_cell_width();
            let formatters = &panel.table.col_formatters;
            let header = formatters[0].final_width(max_width) + 1;
            let (view_height, view_width) = (size.0 - 1, size.1 - header);
            if view_height > 0 {
                prop_assert!(
                    base.y <= cursor.y && cursor.y < base.y + view_height,
                    "row {} not in view {}..{} after {:?}", cursor.y, base.y, base.y + view_height, action
                );
            }
            // Formatter `i + 1` belongs to column `i`; each column is followed by a space.
            let start: i32 = formatters[1..=cursor.x as usize]
                .iter()
                .map(|f| f.final_width(max_width) + 1)
                .sum();
            let width = formatters[cursor.x as usize + 1].final_width(max_width);
            if width <= view_width {
                prop_assert!(
                    base.x <= start && start + width <= base.x + view_width,
                    "column {}..{} not in view {}..{} after {:?}",
                    start, start + width, base.x, base.x + view_width, action
                );
            }
        }
    }
}

proptest! {
    /// The highlight only changes backgrounds, and only on the cursor's
    /// screen row and column; the cursor cell keeps its own style.
    #[test]
    fn highlight_cross_only_marks_cursor_row_and_column(
        value in arb_json(),
        size in (2i32..12, 4i32..60),
        moves in prop::collection::vec(prop::sample::select(TABLE_ACTIONS), 0..20),
    ) {
        let size = Point::new(size.0, size.1);
        let mut panel = TablePanel::new(10);
        panel.highlight_background = HIGHLIGHT;
        panel.active = true;
        panel.resize(Region::new(Point::ZERO, size));
        panel.update(json_to_table(&value, 8), None);
        for action in moves {
            panel.do_action(action);
            panel.clamp_cursor();
        }
        panel.highlight_cross = false;
        let plain = render(&panel, size);
        panel.highlight_cross = true;
        let highlighted = render(&panel, size);
        prop_assert_eq!(highlighted.lines(), plain.lines());

        let empty = panel.table.row_keys.is_empty() || panel.table.col_keys.is_empty();
        // Screen position of the cursor cell.
        let max_width = panel.max_cell_width();
        let formatters = &panel.table.col_formatters;
        let base = panel.state().content_base;
        let header = formatters[0].final_width(max_width) + 1;
        let cursor = panel.cursor;
        let col_start = header - base.x
            + formatters[1..=cursor.x as usize]
                .iter()
                .map(|f| f.final_width(max_width) + 1)
                .sum::<i32>();
        let col_end = col_start + formatters.get(cursor.x as usize + 1).map_or(0, |f| f.final_width(max_width));
        let row = 1 + cursor.y - base.y;

        for (y, (a, b)) in highlighted.rows().iter().zip(plain.rows()).enumerate() {
            for (x, (ca, cb)) in a.iter().zip(b).enumerate() {
                if ca.attr == cb.attr {
                    continue;
                }
                prop_assert!(!empty);
                prop_assert_eq!(ca.attr, with_highlight(cb.attr));
                prop_assert!(!cb.attr.contains(A_REVERSE));
                let (y, x) = (y as i32, x as i32);
                prop_assert!(
                    y == row || (col_start..col_end).contains(&x),
                    "({}, {}) highlighted, cursor row {} column {}..{}", y, x, row, col_start, col_end
                );
            }
        }
    }

    /// Transposing twice gives back the original table.
    #[test]
    fn transpose_is_an_involution(value in arb_json()) {
        let table = json_to_table(&value, 8);
        let back = table.transposed().transposed();
        prop_assert_eq!(&back.row_keys, &table.row_keys);
        prop_assert_eq!(&back.col_keys, &table.col_keys);
        prop_assert_eq!(&back.content, &table.content);
        prop_assert_eq!(&back.col_formatters, &table.col_formatters);
        prop_assert!(!back.transposed);
    }

    /// Transposing keeps the selected data cell, swaps its position on
    /// screen, and toggling twice returns to the original view.
    #[test]
    fn transpose_keeps_selected_cell(
        value in arb_json(),
        size in (2i32..12, 4i32..60),
        moves in prop::collection::vec(prop::sample::select(TABLE_ACTIONS), 0..20),
    ) {
        let mut panel = TablePanel::new(10);
        panel.resize(Region::new(Point::ZERO, Point::new(size.0, size.1)));
        panel.update(json_to_table(&value, 8), None);
        for action in moves {
            panel.do_action(action);
            panel.clamp_cursor();
        }
        let was_transposed = panel.transposed();
        let keys = (panel.row_key().ok().cloned(), panel.col_key().ok().cloned());
        let cursor = panel.cursor;
        let state = panel.state();

        panel.do_action(TableAction::Transpose);
        prop_assert_eq!(panel.transposed(), !was_transposed);
        prop_assert_eq!(panel.table.transposed, !was_transposed);
        prop_assert_eq!(
            (panel.row_key().ok().cloned(), panel.col_key().ok().cloned()),
            keys.clone()
        );
        prop_assert_eq!(panel.state().cursor, state.cursor);
        if keys.0.is_some() {
            prop_assert_eq!(panel.cursor, Point::new(cursor.x, cursor.y));
        }

        panel.do_action(TableAction::Transpose);
        prop_assert_eq!(panel.transposed(), was_transposed);
        prop_assert_eq!(panel.cursor, cursor);
        prop_assert_eq!(
            (panel.row_key().ok().cloned(), panel.col_key().ok().cloned()),
            keys
        );
    }

    /// A saved state restores orientation and selected cell for a new copy
    /// of the same table (as when returning to a jq filter); no state means
    /// not transposed.
    #[test]
    fn state_restores_orientation(
        value in arb_json(),
        moves in prop::collection::vec(prop::sample::select(TABLE_ACTIONS), 0..20),
    ) {
        let mut panel = TablePanel::new(10);
        panel.resize(Region::new(Point::ZERO, Point::new(10, 40)));
        panel.update(json_to_table(&value, 8), None);
        for action in moves {
            panel.do_action(action);
            panel.clamp_cursor();
        }
        let state = panel.state();
        let keys = (panel.row_key().ok().cloned(), panel.col_key().ok().cloned());

        let mut other = TablePanel::new(10);
        other.resize(Region::new(Point::ZERO, Point::new(10, 40)));
        other.update(json_to_table(&value, 8), Some(state));
        prop_assert_eq!(other.transposed(), state.transposed);
        prop_assert_eq!(other.state().cursor, state.cursor);
        prop_assert_eq!(
            (other.row_key().ok().cloned(), other.col_key().ok().cloned()),
            keys
        );

        other.update(json_to_table(&value, 8), None);
        prop_assert!(!other.transposed());
    }
}

/// Feeds a fixed sequence of keys to tjex, then quits. `None` in `keys`
/// pauses for a few idle cycles, so that jq has time to finish.
struct FuzzUi {
    size: Point,
    keys: VecDeque<Option<String>>,
    waiting: u32,
    quit_sent: bool,
}

impl Ui for FuzzUi {
    fn next_key(&mut self) -> Option<String> {
        if self.waiting > 0 {
            return None;
        }
        match self.keys.pop_front() {
            Some(Some(key)) => Some(key),
            Some(None) => {
                self.waiting = 25;
                None
            }
            None => {
                assert!(!self.quit_sent, "tjex did not quit");
                self.quit_sent = true;
                Some(resolve_alias("C-g").to_string())
            }
        }
    }

    fn idle(&mut self) {
        self.waiting = self.waiting.saturating_sub(1);
        std::thread::sleep(Duration::from_millis(2));
    }

    fn size(&mut self) -> Point {
        self.size
    }

    fn present(&mut self, _screen: &Screen) {}
}

/// Bound keys (except those that quit), typed characters, and pauses (`None`)
/// that give jq time to finish.
fn arb_fuzz_key() -> impl Strategy<Value = Option<String>> {
    let quit: HashSet<&str> = ["C-g", "C-d"].iter().map(|k| resolve_alias(k)).collect();
    let bound: Vec<String> = default_bindings_info()
        .into_iter()
        .flat_map(|(_, functions)| functions)
        .flat_map(|f| f.keys)
        .map(|k| resolve_alias(&k).to_string())
        .filter(|k| !quit.contains(k.as_str()))
        .collect();
    prop_oneof![
        4 => prop::sample::select(bound).prop_map(Some),
        2 => prop::sample::select(".[]|ab0 \"()".chars().collect::<Vec<_>>())
            .prop_map(|c| Some(c.to_string())),
        1 => Just(None),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(40))]

    /// No sequence of key presses makes tjex panic or hang.
    #[test]
    fn app_survives_random_keys(
        inputs in prop::collection::vec(arb_json(), 1..3),
        slurp in any::<bool>(),
        size in (3i32..20, 10i32..80),
        keys in prop::collection::vec(arb_fuzz_key(), 0..60),
    ) {
        if !jq_available() {
            return Ok(());
        }
        let config = Config {
            copy_command: Some("cat > /dev/null".to_string()),
            append_history_command: "true".to_string(),
            ..Config::default()
        };
        let mut tmp = TmpFiles::default();
        let files = inputs
            .iter()
            .map(|v| tmp.create(v.to_string().as_bytes()).unwrap())
            .collect();
        let mut tjex = Tjex::new(config, files, "", slurp).unwrap();
        let mut ui = FuzzUi {
            size: Point::new(size.0, size.1),
            keys: keys.into(),
            waiting: 0,
            quit_sent: false,
        };
        prop_assert_eq!(tjex.run(&mut ui), 0);
    }
}
