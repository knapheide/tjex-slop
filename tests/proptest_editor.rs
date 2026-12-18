//! Property-based tests for the prompt editor, its kill ring and history.

use proptest::prelude::*;

use tjex::history::History;
use tjex::kill_ring::KillRing;
use tjex::point::Point;
use tjex::screen::Region;
use tjex::text_panel::{PromptAction, TextEditPanel};

#[derive(Clone, Copy, Debug)]
enum Op {
    Insert(char),
    Action(PromptAction),
}

fn arb_char() -> impl Strategy<Value = char> {
    prop::sample::select(vec!['a', 'b', '_', '-', '.', ' ', '|', '(', ')', 'é', '"'])
}

fn arb_text() -> impl Strategy<Value = String> {
    prop::collection::vec(arb_char(), 0..12).prop_map(|c| c.into_iter().collect())
}

/// Actions that edit or move, i.e. everything but undo, redo, yank and copy.
const EDITS: &[PromptAction] = &[
    PromptAction::KillLine,
    PromptAction::DeleteNextChar,
    PromptAction::DeleteNextWord,
    PromptAction::DeletePrevChar,
    PromptAction::DeletePrevWord,
    PromptAction::ForwardChar,
    PromptAction::ForwardWord,
    PromptAction::BackwardChar,
    PromptAction::BackwardWord,
    PromptAction::End,
    PromptAction::Home,
];

const KILLS: &[PromptAction] = &[
    PromptAction::KillLine,
    PromptAction::DeleteNextWord,
    PromptAction::DeletePrevWord,
];

fn arb_edit_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        arb_char().prop_map(Op::Insert),
        prop::sample::select(EDITS).prop_map(Op::Action),
    ]
}

fn arb_any_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => arb_edit_op(),
        1 => prop::sample::select(vec![
            PromptAction::Undo,
            PromptAction::Redo,
            PromptAction::Yank,
            PromptAction::Rotate,
            PromptAction::Copy,
        ])
        .prop_map(Op::Action),
    ]
}

fn apply(panel: &mut TextEditPanel, op: Op) {
    match op {
        Op::Insert(c) => panel.insert_char(c),
        Op::Action(a) => panel.do_action(a),
    }
}

/// A straightforward reference implementation of the editing operations.
#[derive(Debug)]
struct Model {
    content: Vec<char>,
    cursor: usize,
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

impl Model {
    fn next_word(&self) -> usize {
        let rest = &self.content[self.cursor..];
        let gap = rest.iter().take_while(|c| !is_word_char(**c)).count();
        let word = rest[gap..].iter().take_while(|c| is_word_char(**c)).count();
        self.cursor + gap + word
    }

    fn prev_word(&self) -> usize {
        let before = &self.content[..self.cursor];
        let gap = before
            .iter()
            .rev()
            .take_while(|c| !is_word_char(**c))
            .count();
        let word = before[..before.len() - gap]
            .iter()
            .rev()
            .take_while(|c| is_word_char(**c))
            .count();
        self.cursor - gap - word
    }

    fn delete_to(&mut self, to: usize) {
        let (lo, hi) = (self.cursor.min(to), self.cursor.max(to));
        self.content.drain(lo..hi);
        self.cursor = lo;
    }

    fn apply(&mut self, op: Op) {
        use PromptAction::*;
        let len = self.content.len();
        match op {
            Op::Insert(c) => {
                self.content.insert(self.cursor, c);
                self.cursor += 1;
            }
            Op::Action(a) => match a {
                KillLine => self.delete_to(len),
                DeleteNextChar => self.delete_to((self.cursor + 1).min(len)),
                DeleteNextWord => self.delete_to(self.next_word()),
                DeletePrevChar => self.delete_to(self.cursor.saturating_sub(1)),
                DeletePrevWord => self.delete_to(self.prev_word()),
                ForwardChar => self.cursor = (self.cursor + 1).min(len),
                ForwardWord => self.cursor = self.next_word(),
                BackwardChar => self.cursor = self.cursor.saturating_sub(1),
                BackwardWord => self.cursor = self.prev_word(),
                End => self.cursor = len,
                Home => self.cursor = 0,
                _ => unreachable!(),
            },
        }
    }
}

fn panel_with_width(text: &str, width: i32) -> TextEditPanel {
    let mut panel = TextEditPanel::new(text);
    panel.resize(Region::new(Point::ZERO, Point::new(1, width)));
    panel
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1000))]

    /// Editing and movement match the reference model.
    #[test]
    fn editor_matches_model(text in arb_text(), ops in prop::collection::vec(arb_edit_op(), 0..30)) {
        let mut panel = TextEditPanel::new(&text);
        let mut model = Model { content: text.chars().collect(), cursor: text.chars().count() };
        for op in ops {
            apply(&mut panel, op);
            model.apply(op);
            prop_assert_eq!(panel.content(), model.content.iter().collect::<String>(), "after {:?}", op);
            prop_assert_eq!(panel.cursor, model.cursor, "after {:?}", op);
        }
    }

    /// Whatever happens, the cursor stays within the content and inside the
    /// visible part of the prompt.
    #[test]
    fn cursor_stays_visible(
        text in arb_text(),
        width in 1i32..8,
        ops in prop::collection::vec(arb_any_op(), 0..40),
    ) {
        let mut panel = panel_with_width(&text, width);
        for op in ops {
            apply(&mut panel, op);
            let len = panel.content().chars().count();
            prop_assert!(panel.cursor <= len, "cursor {} beyond {} after {:?}", panel.cursor, len, op);
            let offset = panel.region.offset.x as usize;
            prop_assert!(
                offset <= panel.cursor && panel.cursor < offset + width as usize,
                "cursor {} not in view {}..{} after {:?}", panel.cursor, offset, offset + width as usize, op
            );
        }
    }

    /// A run of consecutive kills, followed by a yank at the same spot,
    /// restores the original content.
    #[test]
    fn kill_then_yank_restores(
        text in arb_text(),
        cursor in any::<prop::sample::Index>(),
        kills in prop::collection::vec(prop::sample::select(KILLS), 1..5),
    ) {
        let mut panel = TextEditPanel::new(&text);
        panel.set_cursor(cursor.index(text.chars().count() + 1));
        for kill in kills {
            panel.do_action(kill);
        }
        panel.do_action(PromptAction::Yank);
        prop_assert_eq!(panel.content(), text);
    }

    /// Undoing everything gets back to the initial content.
    #[test]
    fn undo_everything(text in arb_text(), ops in prop::collection::vec(arb_any_op(), 0..30)) {
        let mut panel = TextEditPanel::new(&text);
        for &op in &ops {
            apply(&mut panel, op);
        }
        for _ in 0..=ops.len() {
            panel.undo();
        }
        prop_assert_eq!(panel.content(), text);
    }

    /// Without undo in between, redoing everything after undoing everything
    /// gets back to the final content.
    #[test]
    fn undo_redo_everything(text in arb_text(), ops in prop::collection::vec(
        prop_oneof![
            4 => arb_edit_op(),
            1 => prop::sample::select(vec![PromptAction::Yank, PromptAction::Rotate])
                .prop_map(Op::Action),
        ],
        0..30,
    )) {
        let mut panel = TextEditPanel::new(&text);
        for &op in &ops {
            apply(&mut panel, op);
        }
        let last = panel.content();
        for _ in 0..=ops.len() {
            panel.undo();
        }
        for _ in 0..=ops.len() {
            panel.redo();
        }
        prop_assert_eq!(panel.content(), last);
    }

    /// Each run of typing at a different place is its own undo step.
    #[test]
    fn typing_runs_undo_separately(
        text in arb_text(),
        runs in prop::collection::vec(
            (any::<prop::sample::Index>(), prop::collection::vec(arb_char(), 1..4)),
            1..6,
        ),
    ) {
        let mut panel = TextEditPanel::new(&text);
        let mut states = vec![panel.content()];
        let mut last_end = None;
        for (pos, chars) in &runs {
            let pos = pos.index(panel.content().chars().count() + 1);
            panel.set_cursor(pos);
            for &c in chars {
                panel.insert_char(c);
            }
            if last_end == Some(pos) {
                // Typing right where the previous run ended continues it.
                states.pop();
            }
            states.push(panel.content());
            last_end = Some(panel.cursor);
        }
        for expected in states.iter().rev().skip(1) {
            panel.undo();
            prop_assert_eq!(&panel.content(), expected);
        }
        panel.undo();
        prop_assert_eq!(panel.content(), text);
    }

    /// Consecutive kills are joined in one entry, and rotating cycles
    /// through all entries.
    #[test]
    fn kill_ring_entries(runs in prop::collection::vec(
        prop::collection::vec(("[a-z]{1,3}", any::<bool>()), 1..4), 1..6,
    )) {
        let mut ring = KillRing::default();
        let mut expected = Vec::new();
        for run in &runs {
            let mut entry = String::new();
            for (text, prepend) in run {
                ring.kill(text, *prepend);
                if *prepend {
                    entry.insert_str(0, text);
                } else {
                    entry.push_str(text);
                }
            }
            ring.kill_done();
            expected.push(entry);
        }
        prop_assert_eq!(ring.yank(), expected.last().unwrap());
        for i in (0..expected.len()).rev().cycle().skip(1).take(2 * expected.len()) {
            prop_assert_eq!(ring.rotate(), &expected[i]);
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
