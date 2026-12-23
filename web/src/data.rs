//! The data side, in the Web Worker: runs filters and has their output, as a
//! table and for the raw view.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tjex::config::Config;
use tjex::json::{copy_text, dumps};
use tjex::json_table::{Table, TableCell, TableKey, json_to_table};
use tjex::point::Point;
use tjex::raw_view::RawDoc;
use tjex::screen::{A_BOLD, A_NORMAL, Attr, Region, Screen};
use tjex::search::Matcher;
use tjex::session::Panel;
use tjex::table_actions::{rewrite, rewrites_prompt};
use tjex::table_nav::{TableState, TableView};
use tjex::table_panel::{TableAction, outer_keys_arrow};

use crate::{Response, jaq, to_value};

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Set the input: the text of each file.
    Load {
        files: Vec<String>,
        #[serde(default)]
        slurp: bool,
    },
    /// Run a filter and show its output as a table.
    Run { filter: String, view: TableView },
    /// Layout of the current table.
    Layout { view: TableView },
    /// Rendered rows `start..start + count` of the current table.
    Rows {
        view: TableView,
        start: usize,
        count: usize,
    },
    /// Apply a table action to the prompt.
    Rewrite {
        action: TableAction,
        prompt: String,
        state: TableState,
    },
    /// The text to copy for a cell (in data coordinates).
    Cell { cursor: Point },
    /// The latest output as compact JSON, as `copy_content` (`M-w`) copies
    /// it in the terminal's table.
    Output,
    /// Lines `start..start + count` of the raw view of the latest output.
    RawLines { start: usize, count: usize },
    /// The raw view's content as text, for copying.
    RawText,
    /// `prompt` with the selector of the value on `line` of the raw view
    /// appended, or `null` for the root and for a plain string.
    RawEnter { prompt: String, line: usize },
    /// A search step (see `tjex::session::Effect::Search`).
    Search {
        panel: Panel,
        query: String,
        from: Point,
        forward: bool,
        view: TableView,
    },
}

/// Text with a style, as `[text, style]`. `style` packs the attribute flags
/// (bit 0 bold, 1 dim, 2 underline, 3 reverse) and the foreground color
/// (`style >> 4`: 0 for none, else 1 red, 2 green, 3 yellow, 4 blue,
/// 5 magenta).
#[derive(Serialize)]
pub struct Span(String, u8);

fn style(attr: Attr) -> u8 {
    (attr.flags & 0x0f) | (attr.fg.unwrap_or(0).min(15) << 4)
}

/// Draw `cell` like the terminal version does, and read it back as styled
/// spans.
fn render(
    screen: &mut Screen,
    table: &Table,
    view: TableView,
    formatter: usize,
    cell: &TableCell,
    attr: Attr,
    force_left: bool,
) -> Vec<Span> {
    let f = &table.col_formatters[formatter];
    let width = f.final_width(view.max_cell_width).max(1);
    let size = Point::new(1, width);
    if screen.size() != size {
        screen.resize(size);
    }
    screen.erase();
    let region = Region::new(Point::ZERO, size);
    f.draw(
        cell,
        screen,
        &region,
        Point::ZERO,
        view.max_cell_width,
        attr,
        force_left,
    );
    let mut spans: Vec<Span> = Vec::new();
    for c in &screen.rows()[0] {
        let s = style(c.attr);
        match spans.last_mut() {
            Some(Span(text, last)) if *last == s => text.push(c.ch),
            _ => spans.push(Span(c.ch.to_string(), s)),
        }
    }
    // Trailing blanks carry no information.
    if let Some(Span(text, 0)) = spans.last_mut() {
        let trimmed = text.trim_end().len();
        text.truncate(trimmed);
        if text.is_empty() {
            spans.pop();
        }
    }
    spans
}

#[derive(Default)]
pub struct Data {
    inputs: Vec<jaq_json::Val>,
    /// The output shown as a table.
    data: Option<Arc<RawDoc>>,
    /// The latest output, for the raw view: `data`, or a later `null`.
    doc: Option<Arc<RawDoc>>,
    /// The current output as a table, untransposed and in decimal.
    table: Option<Table>,
    /// `table` as shown in a view.
    shown: Option<(TableView, Table)>,
    screen: Screen,
}

impl Data {
    fn doc(&self) -> Result<&RawDoc, String> {
        self.doc.as_deref().ok_or_else(|| "no output".to_string())
    }

    fn table(&self) -> Result<&Table, String> {
        self.table
            .as_ref()
            .ok_or_else(|| "Table is empty".to_string())
    }

    pub fn handle(&mut self, request: Request) -> Response {
        match request {
            Request::Load { files, slurp } => {
                *self = Data::default();
                self.inputs = jaq::parse_inputs(&files, slurp)?;
                Ok(json!({ "inputs": self.inputs.len() }))
            }
            Request::Run { filter, view } => self.run(&filter, view),
            Request::Layout { view } => self.layout(view),
            Request::Rows { view, start, count } => self.rows(view, start, count),
            Request::Rewrite {
                action,
                prompt,
                state,
            } => {
                if !rewrites_prompt(action) {
                    return Err(format!("{action:?} does not rewrite the prompt"));
                }
                let rewritten = rewrite(self.table()?, action, &prompt, state);
                to_value(rewritten.map_err(|e| e.msg)?)
            }
            Request::Cell { cursor } => {
                let (row, col) = self.table()?.keys_at(cursor).map_err(|e| e.msg)?;
                let value = self.data.as_ref().ok_or("no output")?.value();
                let cell = index(index(value, row)?, col)?;
                Ok(json!({ "text": copy_text(cell) }))
            }
            Request::Output => Ok(json!({ "text": dumps(self.doc()?.value()) })),
            Request::RawLines { start, count } => {
                let lines: Vec<Vec<Span>> = (self.doc()?.lines(start, count).into_iter())
                    .map(|line| {
                        (line.into_iter())
                            .map(|(text, attr)| Span(text, style(attr)))
                            .collect()
                    })
                    .collect();
                Ok(json!({ "start": start, "lines": lines }))
            }
            Request::RawEnter { prompt, line } => {
                Ok(json!({ "prompt": self.doc()?.enter(&prompt, line) }))
            }
            Request::RawText => Ok(json!({ "text": self.doc()?.text() })),
            Request::Search {
                panel,
                query,
                from,
                forward,
                view,
            } => {
                let matcher = Matcher::new(&query);
                let found = match panel {
                    Panel::Table => self.shown(view)?.search(&matcher, from, forward),
                    Panel::RawView => self.doc()?.search(&matcher, from, forward),
                    Panel::Prompt => None,
                };
                Ok(json!({ "found": found }))
            }
        }
    }

    fn run(&mut self, filter: &str, view: TableView) -> Response {
        let outputs = jaq::run(filter, &self.inputs)?;
        let value = match outputs.as_slice() {
            [] => return Err("The filter produced no output.".to_string()),
            [v] => jaq::to_json(v)?,
            vs => {
                return Err(format!(
                    "The filter produced {} outputs; wrap it in [...] to see them as a table.",
                    vs.len()
                ));
            }
        };
        if value.is_null() {
            // Like the terminal version: say so, and keep the previous table.
            let doc = Arc::new(RawDoc::new(value));
            let lines = doc.len();
            self.doc = Some(doc);
            return Ok(json!({ "message": "null", "lines": lines }));
        }
        self.shown = None;
        self.table = Some(json_to_table(&value, Config::default().float_precision));
        let doc = Arc::new(RawDoc::new(value));
        let lines = doc.len();
        self.data = Some(doc.clone());
        self.doc = Some(doc);
        let layout = self.layout(view)?;
        Ok(json!({ "message": "", "layout": layout, "lines": lines }))
    }

    /// The current table as shown in `view`.
    fn shown(&mut self, view: TableView) -> Result<&Table, String> {
        let table = self.table.as_ref().ok_or("Table is empty")?;
        // Cell widths are only applied when drawing.
        let key = TableView {
            max_cell_width: None,
            ..view
        };
        if key == TableView::default() {
            return Ok(table);
        }
        if self.shown.as_ref().is_none_or(|(v, _)| *v != key) {
            let mut table = table.clone();
            table.set_view(view);
            self.shown = Some((key, table));
        }
        Ok(&self.shown.as_ref().unwrap().1)
    }

    fn layout(&mut self, view: TableView) -> Response {
        let mut screen = std::mem::take(&mut self.screen);
        let table = self.shown(view)?;
        let shape = table.shape(view);
        let headers: Vec<Vec<Span>> = (table.col_headers.iter().enumerate())
            .map(|(i, h)| render(&mut screen, table, view, i + 1, h, A_BOLD, true))
            .collect();
        let response = json!({
            "corner": outer_keys_arrow(shape.widths[0].max(1) as usize, view.transposed),
            "shape": to_value(shape)?,
            "col_headers": headers,
        });
        self.screen = screen;
        Ok(response)
    }

    fn rows(&mut self, view: TableView, start: usize, count: usize) -> Response {
        let mut screen = std::mem::take(&mut self.screen);
        let table = self.shown(view)?;
        let end = (start + count).min(table.row_keys.len());
        let mut rows = Vec::with_capacity(end.saturating_sub(start));
        for i in start..end {
            let mut cell = |formatter, cell, attr| {
                render(&mut screen, table, view, formatter, cell, attr, false)
            };
            let header = cell(0, &table.row_headers[i], A_BOLD);
            let row = table.content.get(&table.row_keys[i]);
            let cells: Vec<Option<Vec<Span>>> = (table.col_keys.iter().enumerate())
                .map(|(j, k)| Some(cell(j + 1, row?.get(k)?, A_NORMAL)))
                .collect();
            rows.push(json!({ "header": header, "cells": cells }));
        }
        self.screen = screen;
        Ok(json!({ "start": start, "rows": rows }))
    }
}

/// `v[key]` as in jq: `null` if there is no such key, an error if `v` can't
/// be indexed with it.
fn index<'a>(v: &'a Value, key: &TableKey) -> Result<&'a Value, String> {
    let found = match (v, key) {
        (_, TableKey::Undefined) => Some(v),
        (Value::Null, _) => None,
        (Value::Array(a), TableKey::Int(i)) => a.get(*i),
        (Value::Object(o), TableKey::Str(s)) => o.get(s),
        (_, TableKey::Int(_)) => {
            return Err(format!("Cannot index {} with number", type_name(v)));
        }
        (_, TableKey::Str(s)) => {
            let key = tjex::json::dumps_str(s);
            return Err(format!("Cannot index {} with string {key}", type_name(v)));
        }
    };
    Ok(found.unwrap_or(&Value::Null))
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}
