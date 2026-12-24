//! User configuration (`$XDG_CONFIG_HOME/tjex/config.toml`, by default
//! `~/.config/tjex/config.toml`).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use indexmap::IndexMap;
use serde::{Deserialize, Deserializer};

use crate::bindings::FunctionInfo;
use crate::error::{Result, TjexError};
use crate::json::dumps_str;
use crate::keys::reverse_alias;
use crate::screen::Color;
use crate::search::DEFAULT_SEARCH_BACKGROUND;

/// The default `jq_command`. Packagers can change it at build time, e.g. the
/// nix flake builds tjex with `TJEX_DEFAULT_JQ_COMMAND=jaq`.
pub const DEFAULT_JQ_COMMAND: &str = match option_env!("TJEX_DEFAULT_JQ_COMMAND") {
    Some(command) => command,
    None => "jq",
};

/// Default name of the file with the user's own jq functions, next to the
/// config file.
pub const FUNCTIONS_FILE: &str = "functions.jq";

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// Panel name -> key -> function name
    pub bindings: IndexMap<String, IndexMap<String, String>>,
    pub float_precision: i32,
    pub max_cell_width: i32,
    pub copy_command: Option<String>,
    pub append_history_command: String,
    pub start_at_prompt: bool,
    pub jq_command: String,
    /// See [`Config::functions_path`].
    pub functions_file: Option<String>,
    #[serde(deserialize_with = "deserialize_color")]
    pub highlight_background: Color,
    #[serde(deserialize_with = "deserialize_color")]
    pub search_background: Color,
}

/// Parse a color: a number 0-255 (one of the terminal's 256 colors) or
/// `"#rrggbb"`.
pub fn parse_color(s: &str) -> std::result::Result<Color, String> {
    let err = || format!("invalid color {s:?}: expected 0-255 or \"#rrggbb\"");
    if let Some(hex) = s.strip_prefix('#') {
        if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(err());
        }
        let n = u32::from_str_radix(hex, 16).map_err(|_| err())?;
        Ok(Color::Rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
    } else {
        s.parse().map(Color::Ansi).map_err(|_| err())
    }
}

fn format_color(color: Color) -> String {
    match color {
        Color::Ansi(c) => c.to_string(),
        Color::Rgb(r, g, b) => format!("\"#{r:02x}{g:02x}{b:02x}\""),
    }
}

fn deserialize_color<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Color, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        Int(i64),
        Str(String),
    }
    let s = match Raw::deserialize(d)? {
        Raw::Int(i) => i.to_string(),
        Raw::Str(s) => s,
    };
    parse_color(&s).map_err(serde::de::Error::custom)
}

impl Default for Config {
    fn default() -> Self {
        Config {
            bindings: IndexMap::new(),
            float_precision: 8,
            max_cell_width: 50,
            copy_command: None,
            append_history_command: "atuin history end --exit 0 -- $(atuin history start -- {})"
                .to_string(),
            start_at_prompt: false,
            jq_command: DEFAULT_JQ_COMMAND.to_string(),
            functions_file: None,
            highlight_background: Color::Ansi(236),
            search_background: DEFAULT_SEARCH_BACKGROUND,
        }
    }
}

const DOCS: &[(&str, &str)] = &[
    (
        "float_precision",
        "Number of significand digits for floating point numbers",
    ),
    ("max_cell_width", "Default maximum cell width"),
    (
        "copy_command",
        "Bash command to copy a string from stdin to the clipboard
e.g.
* \"osc\" (https://github.com/theimpostor/osc)
* \"wl-copy 2> /dev/null\"
  (It's important to pipe stderr to null, because `wl-copy` will stick around and make tjex hang otherwise)
By default, tjex just emits the plain OCS52 escape sequence.
For many setups, this wont work though.",
    ),
    (
        "append_history_command",
        "Format string that generates a bash command to append the given string to a shell history",
    ),
    (
        "start_at_prompt",
        "On startup, focus the jq prompt instead of the table panel",
    ),
    ("jq_command", "Name of or full path to the jq executable"),
    (
        "functions_file",
        "File with your own jq functions, for use in the prompt, e.g.
  def total(f): map(f) | add;
The name must end in .jq. Relative paths start at the directory of this config file.
By default, functions.jq in that directory is used, if it exists.",
    ),
    (
        "highlight_background",
        "Background of the selected row and column while highlight_cross (h) is on:
a number 0-255 (one of the terminal's 256 colors) or \"#rrggbb\".
The default, 236, is a slightly lighter background on dark themes.
For light themes, try e.g. 254 or \"#e8e8e8\".",
    ),
    (
        "search_background",
        "Background of the current match while searching (C-s, C-r):
a number 0-255 (one of the terminal's 256 colors) or \"#rrggbb\".",
    ),
];

fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

impl Config {
    pub fn from_toml(s: &str) -> Result<Config> {
        toml::from_str(s).map_err(|e| TjexError::new(e.to_string()))
    }

    /// Load the config file, or create an example config if it doesn't exist.
    pub fn load_file(path: &Path, bindings: &[(&str, Vec<FunctionInfo>)]) -> Result<Config> {
        if path.exists() {
            let content = fs::read_to_string(path)?;
            Config::from_toml(&content)
                .map_err(|e| TjexError::new(format!("{}: {}", path.display(), e.msg)))
        } else {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(path, make_example_config(bindings))?;
            Ok(Config::default())
        }
    }

    /// The absolute path of the file with the user's own jq functions:
    /// `functions_file`, relative to the directory of the config file, or
    /// [`FUNCTIONS_FILE`] there. Only the latter may be missing.
    pub fn functions_path(&self, config_path: &Path) -> Result<PathBuf> {
        let dir = std::path::absolute(config_path)?
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let Some(file) = &self.functions_file else {
            return Ok(dir.join(FUNCTIONS_FILE));
        };
        let path = match (file.strip_prefix("~/"), std::env::var_os("HOME")) {
            (Some(rest), Some(home)) => Path::new(&home).join(rest),
            _ => dir.join(file),
        };
        let err = |msg| TjexError::new(format!("functions_file: {}: {msg}", path.display()));
        // jq adds the extension to the name of the module itself.
        if path.extension().is_none_or(|e| e != "jq") {
            return Err(err("the file name must end in .jq"));
        }
        if !path.is_file() {
            return Err(err("no such file"));
        }
        Ok(path)
    }

    pub fn do_copy(&self, s: &str) -> Result<()> {
        match &self.copy_command {
            None => {
                let mut stdout = std::io::stdout();
                write!(stdout, "\x1b]52;c;{}\x07", base64(s.as_bytes()))?;
                stdout.flush()?;
                Ok(())
            }
            Some(cmd) => {
                let mut child = Command::new("bash")
                    .args(["-c", cmd])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()?;
                let mut stdin = child.stdin.take().unwrap();
                let input = format!("{s}\n");
                let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
                let output = child.wait_with_output()?;
                let _ = writer.join();
                if output.status.success() {
                    Ok(())
                } else {
                    Err(TjexError::new(String::from_utf8_lossy(&output.stderr)))
                }
            }
        }
    }
}

fn comment_out(s: &str) -> String {
    s.lines()
        .map(|l| {
            if l.is_empty() {
                "\n".to_string()
            } else {
                format!("# {l}\n")
            }
        })
        .collect()
}

pub fn make_example_config(bindings: &[(&str, Vec<FunctionInfo>)]) -> String {
    let defaults = Config::default();
    let mut res = String::from("# Example configuration for tjex");

    for (key, doc) in DOCS {
        let value = match *key {
            "float_precision" => Some(defaults.float_precision.to_string()),
            "max_cell_width" => Some(defaults.max_cell_width.to_string()),
            "copy_command" => defaults.copy_command.as_deref().map(dumps_str),
            "append_history_command" => Some(dumps_str(&defaults.append_history_command)),
            "start_at_prompt" => Some(defaults.start_at_prompt.to_string()),
            "jq_command" => Some(dumps_str(&defaults.jq_command)),
            "functions_file" => defaults.functions_file.as_deref().map(dumps_str),
            "highlight_background" => Some(format_color(defaults.highlight_background)),
            "search_background" => Some(format_color(defaults.search_background)),
            _ => unreachable!(),
        };
        res += "\n\n";
        res += &comment_out(doc);
        match value {
            None => res += &comment_out(&format!("{} = \"\"", dumps_str(key))),
            Some(v) => res += &format!("{} = {v}", dumps_str(key)),
        }
    }

    for (panel, functions) in bindings {
        res += &format!("\n\n[bindings.{panel}]");
        for f in functions {
            res += "\n";
            res += &comment_out(f.name);
            if let Some(description) = f.description {
                res += &comment_out(description);
            }
            for k in &f.keys {
                res += &format!("{} = {}\n", dumps_str(reverse_alias(k)), dumps_str(f.name));
            }
        }
    }

    comment_out(&res)
}

/// Markdown tables of all key bindings, as included in the README.
pub fn make_bindings_table(bindings: &[(&str, Vec<FunctionInfo>)]) -> String {
    let mut res = String::new();
    for (panel, functions) in bindings {
        res += "\n";
        res += &format!("### {panel}\n");
        res += "| Key | Function | Description |\n";
        res += "| --- | --- | --- |\n";
        for f in functions {
            let keys: Vec<String> = f
                .keys
                .iter()
                .map(|k| {
                    let s = serde_json::to_string(reverse_alias(k)).unwrap();
                    format!("`{}`", &s[1..s.len() - 1])
                })
                .collect();
            let description = f
                .description
                .unwrap_or("")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            // Python's `re.sub(r"\s+", " ", ...)` keeps a single space for trailing whitespace
            let trailing = if f
                .description
                .is_some_and(|d| d.ends_with(char::is_whitespace))
            {
                " "
            } else {
                ""
            };
            res += &format!(
                "| {} | {} | {description}{trailing} |\n",
                keys.join(" <br> "),
                f.name
            );
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_encoding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn example_config_parses() {
        let example = make_example_config(&[]);
        let uncommented: String = example
            .lines()
            .filter_map(|l| l.strip_prefix("# "))
            .map(|l| l.strip_prefix("# ").unwrap_or(l))
            .filter(|l| l.starts_with('"') || l.starts_with('['))
            .map(|l| format!("{l}\n"))
            .collect();
        let config = Config::from_toml(&uncommented).unwrap();
        assert_eq!(config.copy_command.as_deref(), Some(""));
        assert_eq!(config.max_cell_width, 50);
        assert_eq!(config.highlight_background, Color::Ansi(236));
    }

    #[test]
    fn functions_path() {
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.toml");
        let path = |toml: &str| {
            Config::from_toml(toml)
                .unwrap()
                .functions_path(&config_path)
                .map_err(|e| e.msg)
        };
        // The default does not need to exist.
        assert_eq!(path("").unwrap(), dir.path().join("functions.jq"));

        let mine = dir.path().join("mine.jq");
        let missing = path("functions_file = 'mine.jq'").unwrap_err();
        assert!(missing.ends_with("mine.jq: no such file"), "{missing}");
        fs::write(&mine, "").unwrap();
        assert_eq!(path("functions_file = 'mine.jq'").unwrap(), mine);
        let absolute = format!("functions_file = '{}'", mine.display());
        assert_eq!(path(&absolute).unwrap(), mine);

        fs::write(dir.path().join("mine.txt"), "").unwrap();
        let extension = path("functions_file = 'mine.txt'").unwrap_err();
        assert!(extension.ends_with("must end in .jq"), "{extension}");

        // jq needs an absolute search path, also for `--config config.toml`.
        let relative = Config::default().functions_path(Path::new("config.toml"));
        assert_eq!(
            relative.unwrap(),
            std::env::current_dir().unwrap().join("functions.jq")
        );
    }

    #[test]
    fn highlight_background_parses() {
        let parse = |s: &str| {
            Config::from_toml(&format!("highlight_background = {s}"))
                .map(|c| c.highlight_background)
        };
        assert_eq!(parse("0").unwrap(), Color::Ansi(0));
        assert_eq!(parse("254").unwrap(), Color::Ansi(254));
        assert_eq!(parse("\"17\"").unwrap(), Color::Ansi(17));
        assert_eq!(parse("\"#1a2B3c\"").unwrap(), Color::Rgb(0x1a, 0x2b, 0x3c));
        for bad in ["256", "-1", "\"#12345\"", "\"#12345g\"", "\"grey\"", "true"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        for color in [Color::Ansi(236), Color::Rgb(0, 0x80, 0xff)] {
            assert_eq!(parse(&format_color(color)).unwrap(), color);
        }
    }
}
