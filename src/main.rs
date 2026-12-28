use std::io::{self, IsTerminal, Read, Stdout, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::Parser;
use crossterm::event::{self, Event as TermEvent, KeyEventKind};
use crossterm::style::{
    Attribute, Color, Print, SetAttribute, SetBackgroundColor, SetForegroundColor,
};
use crossterm::{cursor, execute, queue, terminal};

use tjex::app::{Tjex, Ui, default_bindings_info};
use tjex::config::Config;
use tjex::keys::key_name;
use tjex::live_input::LiveInput;
use tjex::point::Point;
use tjex::screen::{self, A_BOLD, A_DIM, A_REVERSE, A_UNDERLINE, Attr, Cell, Screen};
use tjex::tempfiles::TmpFiles;

/// A tabular json explorer.
#[derive(Parser, Debug)]
#[command(version, about)]
struct Args {
    /// Input files. If none are given, read from stdin.
    file: Vec<PathBuf>,
    /// Initial jq filter
    #[arg(short, long, default_value = "")]
    command: String,
    /// Configuration file [default: $XDG_CONFIG_HOME/tjex/config.toml or ~/.config/tjex/config.toml]
    #[arg(long)]
    config: Option<PathBuf>,
    /// Write debug log to this file
    #[arg(long)]
    logfile: Option<PathBuf>,
    #[arg(short = 'w', long)]
    max_cell_width: Option<i32>,
    /// Pass --slurp to jq. When reading from stdin, the table is updated as
    /// more values arrive.
    #[arg(short, long)]
    slurp: bool,
    /// Use `null` as input
    #[arg(short, long)]
    null_input: bool,
    /// Print the jq module with the tjex builtins (`include "tjex";`) and exit
    #[arg(long)]
    print_module: bool,
}

/// Renders to the terminal using crossterm.
struct TerminalUi {
    out: Stdout,
    last: Vec<Vec<Cell>>,
}

fn restore_terminal() {
    let _ = execute!(io::stdout(), cursor::Show, terminal::LeaveAlternateScreen);
    let _ = terminal::disable_raw_mode();
}

impl TerminalUi {
    fn new() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        let mut out = io::stdout();
        execute!(out, terminal::EnterAlternateScreen, cursor::Hide)?;
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            default_hook(info);
        }));
        Ok(TerminalUi {
            out,
            last: Vec::new(),
        })
    }

    fn write_attr(&mut self, attr: Attr) -> io::Result<()> {
        queue!(self.out, SetAttribute(Attribute::Reset))?;
        for (flag, a) in [
            (A_BOLD, Attribute::Bold),
            (A_DIM, Attribute::Dim),
            (A_UNDERLINE, Attribute::Underlined),
            (A_REVERSE, Attribute::Reverse),
        ] {
            if attr.contains(flag) {
                queue!(self.out, SetAttribute(a))?;
            }
        }
        if let Some(c) = attr.fg {
            queue!(self.out, SetForegroundColor(Color::AnsiValue(c)))?;
        }
        match attr.bg {
            None => {}
            Some(screen::Color::Ansi(c)) => {
                queue!(self.out, SetBackgroundColor(Color::AnsiValue(c)))?
            }
            Some(screen::Color::Rgb(r, g, b)) => {
                queue!(self.out, SetBackgroundColor(Color::Rgb { r, g, b }))?
            }
        }
        Ok(())
    }

    fn draw(&mut self, screen: &Screen) -> io::Result<()> {
        let rows = screen.rows();
        if self.last.len() != rows.len()
            || self.last.first().map(Vec::len) != rows.first().map(Vec::len)
        {
            self.last.clear();
            queue!(self.out, terminal::Clear(terminal::ClearType::All))?;
        }
        queue!(self.out, terminal::BeginSynchronizedUpdate)?;
        for (y, row) in rows.iter().enumerate() {
            if self.last.get(y) == Some(row) {
                continue;
            }
            queue!(self.out, cursor::MoveTo(0, y as u16))?;
            let mut attr = None;
            for cell in row {
                if attr != Some(cell.attr) {
                    self.write_attr(cell.attr)?;
                    attr = Some(cell.attr);
                }
                let ch = if cell.ch.is_control() { ' ' } else { cell.ch };
                queue!(self.out, Print(ch))?;
            }
            queue!(self.out, SetAttribute(Attribute::Reset))?;
        }
        queue!(self.out, terminal::EndSynchronizedUpdate)?;
        self.out.flush()?;
        self.last = rows.to_vec();
        Ok(())
    }
}

impl Drop for TerminalUi {
    fn drop(&mut self) {
        restore_terminal();
    }
}

impl Ui for TerminalUi {
    fn next_key(&mut self) -> Option<String> {
        if !event::poll(Duration::ZERO).unwrap_or(false) {
            return None;
        }
        match event::read().ok()? {
            TermEvent::Key(key) if key.kind != KeyEventKind::Release => key_name(&key),
            TermEvent::Resize(_, _) => Some("KEY_RESIZE".to_string()),
            _ => None,
        }
    }

    fn idle(&mut self) {
        let _ = event::poll(Duration::from_millis(10));
    }

    fn size(&mut self) -> Point {
        let (w, h) = terminal::size().unwrap_or((80, 24));
        Point::new(h as i32, w as i32)
    }

    fn present(&mut self, screen: &Screen) {
        let _ = self.draw(screen);
    }
}

fn run(args: Args) -> Result<i32, String> {
    if args.print_module {
        print!("{}", tjex::jq::MODULE);
        return Ok(0);
    }
    tjex::log::setup(args.logfile.as_deref()).map_err(|e| format!("logfile: {e}"))?;

    let mut tmp = TmpFiles::default();
    let mut tmpfile = |content: &[u8]| tmp.create(content).map_err(|e| e.to_string());

    let mut files = args.file;
    let mut live = None;
    if args.null_input {
        files = vec![tmpfile(b"null")?];
    }
    if files.is_empty() {
        if io::stdin().is_terminal() {
            return Err("no input files given and stdin is a terminal".to_string());
        }
        if args.slurp {
            let path = tmpfile(b"")?;
            files = vec![path.clone()];
            live = Some(LiveInput::start(io::stdin(), path).map_err(|e| format!("stdin: {e}"))?);
        } else {
            let mut input = Vec::new();
            io::stdin()
                .read_to_end(&mut input)
                .map_err(|e| format!("stdin: {e}"))?;
            files = vec![tmpfile(&input)?];
        }
    }
    for file in &mut files {
        if !file.is_file() {
            let content = std::fs::read(&*file).map_err(|e| format!("{}: {e}", file.display()))?;
            *file = tmpfile(&content)?;
        }
    }

    let config_path = args
        .config
        .or_else(tjex::xdg::default_config_path)
        .unwrap_or_else(|| {
            // Neither HOME nor XDG_CONFIG_HOME is set.
            PathBuf::from(".config").join("tjex").join("config.toml")
        });
    let mut config =
        Config::load_file(&config_path, &default_bindings_info()).map_err(|e| e.msg)?;
    if let Some(width) = args.max_cell_width {
        config.max_cell_width = width;
    }
    let functions = config.functions_path(&config_path).map_err(|e| e.msg)?;

    let mut tjex = Tjex::new(config, files, &args.command, args.slurp).map_err(|e| e.msg)?;
    tjex.argv = std::env::args().collect();
    tjex.set_jq_prelude(tjex::jq::setup_prelude());
    tjex.set_jq_functions(functions);
    if let Some(live) = live {
        tjex.set_live_input(live);
    }

    let mut ui = TerminalUi::new().map_err(|e| format!("terminal: {e}"))?;
    let code = tjex.run(&mut ui);
    drop(ui);
    drop(tmp);
    Ok(code)
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(code) => ExitCode::from(code as u8),
        Err(msg) => {
            eprintln!("tjex: {msg}");
            ExitCode::FAILURE
        }
    }
}
