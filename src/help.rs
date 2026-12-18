//! The help overlay: the hotkeys that are available right now.

use crate::bindings::{FunctionInfo, KeyBindings};
use crate::keys::reverse_alias;
use crate::point::Point;
use crate::screen::{A_BOLD, A_DIM, A_NORMAL, A_UNDERLINE, Attr, Region, Screen};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelpAction {
    Up,
    Down,
    NextPage,
    PrevPage,
    First,
    Last,
    Close,
}

pub fn help_bindings() -> KeyBindings<HelpAction> {
    use HelpAction::*;
    let mut b = KeyBindings::default();
    b.add(&["KEY_UP", "p", "C-p"], "up", None, Up);
    b.add(&["KEY_DOWN", "n", "C-n"], "down", None, Down);
    b.add(&["KEY_NPAGE"], "next_page", None, NextPage);
    b.add(&["KEY_PPAGE"], "prev_page", None, PrevPage);
    b.add(
        &["M-<", "KEY_HOME"],
        "first",
        Some("Jump to the top"),
        First,
    );
    b.add(
        &["M->", "KEY_END"],
        "last",
        Some("Jump to the bottom"),
        Last,
    );
    b.add(
        &["ESC", "q", "?", "KEY_F(1)", "M-?"],
        "close",
        Some("Close the help overlay"),
        Close,
    );
    b
}

/// Whether the prompt inserts `key` as text instead of passing it on to the
/// global bindings (see `Tjex::panel_handle_key`).
pub fn prompt_inserts(key: &str) -> bool {
    let mut chars = key.chars();
    matches!((chars.next(), chars.next()), (Some(c), None) if c != '\n' && !c.is_control())
}

/// The functions of the active panel and the global functions, each with only
/// the keys that actually trigger it while that panel is active: a global key
/// is shadowed by a panel binding of the same key and, in the prompt, by text
/// input. Functions without any such key are left out.
pub fn available_bindings(
    panel: Vec<FunctionInfo>,
    global: Vec<FunctionInfo>,
    in_prompt: bool,
) -> (Vec<FunctionInfo>, Vec<FunctionInfo>) {
    let shadowed = |key: &str| {
        (in_prompt && prompt_inserts(key)) || panel.iter().any(|f| f.keys.iter().any(|k| k == key))
    };
    let global = global
        .into_iter()
        .map(|f| FunctionInfo {
            keys: f.keys.into_iter().filter(|k| !shadowed(k)).collect(),
            ..f
        })
        .filter(|f| !f.keys.is_empty())
        .collect();
    let panel = panel.into_iter().filter(|f| !f.keys.is_empty()).collect();
    (panel, global)
}

/// A readable name for a key, e.g. `RET`, `C-g`, `M-<right>` or `<pgdn>`.
pub fn display_key(key: &str) -> String {
    let key = reverse_alias(key);
    if let Some(rest) = key.strip_prefix("M-")
        && !rest.is_empty()
    {
        return format!("M-{}", display_key(rest));
    }
    let special = match key {
        "\n" => "RET",
        "\t" => "TAB",
        " " => "SPC",
        "KEY_UP" => "<up>",
        "KEY_DOWN" => "<down>",
        "KEY_LEFT" => "<left>",
        "KEY_RIGHT" => "<right>",
        "KEY_NPAGE" => "<pgdn>",
        "KEY_PPAGE" => "<pgup>",
        "KEY_HOME" => "<home>",
        "KEY_END" => "<end>",
        "KEY_DC" => "<delete>",
        "KEY_IC" => "<insert>",
        "KEY_BACKSPACE" => "<backspace>",
        "KEY_BTAB" => "<backtab>",
        _ => "",
    };
    if !special.is_empty() {
        return special.to_string();
    }
    if let Some(n) = key
        .strip_prefix("KEY_F(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return format!("<f{n}>");
    }
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && c.is_control()
    {
        return match c as u32 {
            0 => "C-SPC".to_string(),
            n @ 1..=26 => format!("C-{}", char::from(b'a' + n as u8 - 1)),
            0x1b => "ESC".to_string(),
            n => format!("<{n:#04x}>"),
        };
    }
    key.to_string()
}

/// The displayed keys of a function, without duplicates.
fn display_keys(keys: &[String]) -> Vec<String> {
    let mut res: Vec<String> = Vec::new();
    for k in keys {
        let d = display_key(k);
        if !res.contains(&d) {
            res.push(d);
        }
    }
    res
}

#[derive(Clone, Debug)]
enum Entry {
    Header(String),
    Function {
        keys: Vec<String>,
        name: &'static str,
        description: String,
    },
}

fn truncate(s: &str, width: usize) -> String {
    if s.chars().count() <= width {
        s.to_string()
    } else if width == 0 {
        String::new()
    } else {
        s.chars().take(width - 1).chain(['…']).collect()
    }
}

/// A box over the main area listing hotkeys, scrollable.
#[derive(Clone, Debug)]
pub struct HelpOverlay {
    title: String,
    /// Hint in the bottom border, e.g. how to close the overlay.
    footer: String,
    entries: Vec<Entry>,
    /// The area the box is centered in.
    area: Region,
    /// Laid out lines for the current width.
    lines: Vec<Vec<(String, Attr)>>,
    scroll: i32,
}

const KEY_ATTR: Attr = A_BOLD;
const NAME_ATTR: Attr = A_NORMAL;
const DESCRIPTION_ATTR: Attr = A_DIM;
const HEADER_ATTR: Attr = Attr {
    flags: A_BOLD.flags | A_UNDERLINE.flags,
    ..A_NORMAL
};

impl HelpOverlay {
    /// `sections` are titled lists of functions with the keys to show.
    pub fn new(title: &str, footer: &str, sections: &[(&str, Vec<FunctionInfo>)]) -> HelpOverlay {
        let mut entries = Vec::new();
        for (i, (name, functions)) in sections.iter().enumerate() {
            if functions.is_empty() {
                continue;
            }
            if i > 0 && !entries.is_empty() {
                entries.push(Entry::Header(String::new()));
            }
            entries.push(Entry::Header(name.to_string()));
            for f in functions {
                entries.push(Entry::Function {
                    keys: display_keys(&f.keys),
                    name: f.name,
                    description: f
                        .description
                        .unwrap_or("")
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                });
            }
        }
        HelpOverlay {
            title: title.to_string(),
            footer: footer.to_string(),
            entries,
            area: Region::default(),
            lines: Vec::new(),
            scroll: 0,
        }
    }

    /// The outer size of the box.
    fn box_size(&self) -> Point {
        Point::new(
            (self.lines.len() as i32 + 2).min(self.area.height()),
            self.area.width().min(100),
        )
    }

    /// Number of lines visible at once.
    fn page(&self) -> i32 {
        (self.box_size().y - 2).max(1)
    }

    fn max_scroll(&self) -> i32 {
        (self.lines.len() as i32 - self.page()).max(0)
    }

    pub fn resize(&mut self, area: Region) {
        self.area = area;
        let inner = (area.width().min(100) - 4).max(0) as usize;
        self.lines = self.layout(inner);
        self.scroll = self.scroll.clamp(0, self.max_scroll());
    }

    /// Lay out the entries for an inner width of `width` columns: keys in
    /// the first column (wrapped if there are many), then name and
    /// description, truncated to fit.
    fn layout(&self, width: usize) -> Vec<Vec<(String, Attr)>> {
        let max_keys = self
            .entries
            .iter()
            .filter_map(|e| match e {
                Entry::Function { keys, .. } => Some(keys.join(" ").chars().count()),
                Entry::Header(_) => None,
            })
            .max()
            .unwrap_or(0);
        let keys_width = max_keys.min((width / 3).max(10)).min(width);
        let max_name = self
            .entries
            .iter()
            .filter_map(|e| match e {
                Entry::Function { name, .. } => Some(name.chars().count()),
                Entry::Header(_) => None,
            })
            .max()
            .unwrap_or(0);

        let mut lines = Vec::new();
        for entry in &self.entries {
            match entry {
                Entry::Header(h) => lines.push(vec![(truncate(h, width), HEADER_ATTR)]),
                Entry::Function {
                    keys,
                    name,
                    description,
                } => {
                    // Wrap the keys into rows of at most `keys_width` columns.
                    let mut rows: Vec<String> = Vec::new();
                    for k in keys {
                        let k = truncate(k, keys_width);
                        match rows.last_mut() {
                            Some(row)
                                if row.chars().count() + 1 + k.chars().count() <= keys_width =>
                            {
                                row.push(' ');
                                row.push_str(&k);
                            }
                            _ => rows.push(k),
                        }
                    }
                    if rows.is_empty() {
                        rows.push(String::new());
                    }
                    for (i, row) in rows.into_iter().enumerate() {
                        let mut line = vec![(format!("{row:keys_width$}"), KEY_ATTR)];
                        if i == 0 {
                            let rest = width.saturating_sub(keys_width + 2);
                            let name = truncate(name, rest);
                            let name_len = name.chars().count();
                            line.push(("  ".to_string(), A_NORMAL));
                            line.push((format!("{name:max_name$}"), NAME_ATTR));
                            if !description.is_empty() {
                                let rest = rest.saturating_sub(max_name.max(name_len) + 2);
                                if rest > 0 {
                                    line.push(("  ".to_string(), A_NORMAL));
                                    line.push((truncate(description, rest), DESCRIPTION_ATTR));
                                }
                            }
                        }
                        lines.push(line);
                    }
                }
            }
        }
        lines
    }

    pub fn do_action(&mut self, action: HelpAction) {
        let page = self.page();
        self.scroll = match action {
            HelpAction::Up => self.scroll - 1,
            HelpAction::Down => self.scroll + 1,
            HelpAction::NextPage => self.scroll + page,
            HelpAction::PrevPage => self.scroll - page,
            HelpAction::First => 0,
            HelpAction::Last => self.max_scroll(),
            HelpAction::Close => self.scroll,
        }
        .clamp(0, self.max_scroll());
    }

    pub fn draw(&self, screen: &mut Screen) {
        let size = self.box_size();
        if size.y < 2 || size.x < 4 {
            return;
        }
        let pos = Point::new(
            (self.area.height() - size.y) / 2,
            (self.area.width() - size.x) / 2,
        );
        let region = self.area.sub(pos, size);
        let inner = (size.x - 2) as usize;
        let horizontal = "─".repeat(inner);

        region.putstr(screen, Point::ZERO, &format!("┌{horizontal}┐"), A_NORMAL);
        let title = truncate(&format!(" {} ", self.title), inner.saturating_sub(2));
        region.putstr(screen, Point::new(0, 2), &title, A_BOLD);

        let blank = " ".repeat(inner);
        for i in 0..size.y - 2 {
            let y = i + 1;
            region.putstr(screen, Point::new(y, 0), &format!("│{blank}│"), A_NORMAL);
            let Some(line) = self.lines.get((self.scroll + i) as usize) else {
                continue;
            };
            let mut x = 2;
            for (text, attr) in line {
                let chars: Vec<char> = text.chars().collect();
                let n = (chars.len() as i32).min(size.x - 2 - x).max(0) as usize;
                region.putstr_chars(screen, Point::new(y, x), &chars[..n], *attr);
                x += n as i32;
            }
        }

        let bottom = size.y - 1;
        region.putstr(
            screen,
            Point::new(bottom, 0),
            &format!("└{horizontal}┘"),
            A_NORMAL,
        );
        let mut hints = vec![self.footer.clone()];
        if self.max_scroll() > 0 {
            let first = self.scroll + 1;
            let last = (self.scroll + self.page()).min(self.lines.len() as i32);
            hints.push(format!("{first}-{last}/{}", self.lines.len()));
        }
        let hint = format!(" {} ", hints.join(" · "));
        let hint = truncate(&hint, inner.saturating_sub(2));
        let x = size.x - 2 - hint.chars().count() as i32;
        region.putstr(screen, Point::new(bottom, x), &hint, A_DIM);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::resolve_alias;

    fn info(name: &'static str, keys: &[&str]) -> FunctionInfo {
        FunctionInfo {
            name,
            description: None,
            keys: keys.iter().map(|k| resolve_alias(k).to_string()).collect(),
        }
    }

    fn names_and_keys(fs: &[FunctionInfo]) -> Vec<(&str, Vec<String>)> {
        fs.iter()
            .map(|f| (f.name, f.keys.iter().map(|k| display_key(k)).collect()))
            .collect()
    }

    #[test]
    fn key_names() {
        assert_eq!(display_key("\n"), "RET");
        assert_eq!(display_key("M-\n"), "M-RET");
        assert_eq!(display_key("\t"), "TAB");
        assert_eq!(display_key(resolve_alias("C-g")), "C-g");
        assert_eq!(display_key("\x1f"), "C-_");
        assert_eq!(display_key("\x0c"), "C-l");
        assert_eq!(display_key("ESC"), "ESC");
        assert_eq!(display_key("KEY_NPAGE"), "<pgdn>");
        assert_eq!(display_key("M-KEY_DC"), "M-<delete>");
        assert_eq!(display_key("kRIT5"), "C-<right>");
        assert_eq!(display_key("KEY_F(1)"), "<f1>");
        assert_eq!(display_key("M-<"), "M-<");
        assert_eq!(display_key("M-"), "M-");
        assert_eq!(display_key("?"), "?");
    }

    #[test]
    fn duplicates_are_shown_once() {
        let keys = ["M-KEY_LEFT", "kLFT3", "M-b"].map(String::from);
        assert_eq!(display_keys(&keys), ["M-<left>", "M-b"]);
    }

    #[test]
    fn panel_keys_shadow_global_keys() {
        let panel = vec![info("enter_cell", &["\n"]), info("unbound", &[])];
        let global = vec![
            info("reload", &["g", "\n", "C-g"]),
            info("undo", &["\n"]),
            info("quit", &["C-q", "q"]),
        ];
        let (panel, global) = available_bindings(panel, global, false);
        assert_eq!(names_and_keys(&panel), [("enter_cell", vec!["RET".into()])]);
        assert_eq!(
            names_and_keys(&global),
            [
                ("reload", vec!["g".into(), "C-g".into()]),
                ("quit", vec!["C-q".into(), "q".into()]),
            ]
        );
    }

    #[test]
    fn prompt_text_input_shadows_global_keys() {
        let global = vec![
            info("quit", &["C-q", "q"]),
            info("help", &["?", "KEY_F(1)", "M-?"]),
            info("reload", &["g", "\n"]),
            info("toggle_raw_view", &["\t"]),
        ];
        let (_, global) = available_bindings(vec![], global, true);
        assert_eq!(
            names_and_keys(&global),
            [
                ("quit", vec!["C-q".into()]),
                ("help", vec!["<f1>".into(), "M-?".into()]),
                ("reload", vec!["RET".into()]),
                ("toggle_raw_view", vec!["TAB".into()]),
            ]
        );
    }

    fn screen_text(overlay: &HelpOverlay, size: Point) -> Vec<String> {
        let mut screen = Screen::new(size);
        overlay.draw(&mut screen);
        screen.lines()
    }

    #[test]
    fn overlay_layout_and_scrolling() {
        let functions = vec![
            FunctionInfo {
                description: Some("Do the first\nthing"),
                ..info("first", &["a", "KEY_UP"])
            },
            info("second", &["b"]),
            info("third", &["c"]),
        ];
        let mut overlay = HelpOverlay::new("Hotkeys", "q: close", &[("Table", functions)]);
        overlay.resize(Region::new(Point::ZERO, Point::new(5, 40)));
        assert_eq!(
            screen_text(&overlay, Point::new(5, 40)),
            [
                "┌─ Hotkeys ────────────────────────────┐",
                "│ Table                                │",
                "│ a <up>  first   Do the first thing   │",
                "│ b       second                       │",
                "└─────────────────── q: close · 1-3/4 ─┘",
            ]
        );
        overlay.do_action(HelpAction::NextPage);
        assert_eq!(
            screen_text(&overlay, Point::new(5, 40)),
            [
                "┌─ Hotkeys ────────────────────────────┐",
                "│ a <up>  first   Do the first thing   │",
                "│ b       second                       │",
                "│ c       third                        │",
                "└─────────────────── q: close · 2-4/4 ─┘",
            ]
        );
        overlay.do_action(HelpAction::First);
        assert_eq!(overlay.scroll, 0);
        overlay.do_action(HelpAction::Up);
        assert_eq!(overlay.scroll, 0);
        overlay.do_action(HelpAction::Last);
        assert_eq!(overlay.scroll, 1);
    }
}
