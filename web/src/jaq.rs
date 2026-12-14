//! Running filters with jaq, in-process (the browser has no jq to spawn).

use jaq_core::load::{self, Arena, File, Loader};
use jaq_core::{Compiler, Ctx, Vars, data, unwrap_valr};
use jaq_json::Val;
use serde_json::Value;
use tjex::jq::PRELUDE;

/// Parse the input: all JSON values in each file.
///
/// As in the terminal version, several files (or `slurp`) give a single
/// array of all values.
pub fn parse_inputs(files: &[String], slurp: bool) -> Result<Vec<Val>, String> {
    let mut values = Vec::new();
    for (i, text) in files.iter().enumerate() {
        for v in jaq_json::read::parse_many(text.as_bytes()) {
            let v = v.map_err(|e| {
                let prefix = if files.len() > 1 {
                    format!("file {}: ", i + 1)
                } else {
                    String::new()
                };
                format!("{prefix}invalid JSON: {e}")
            })?;
            values.push(v);
        }
    }
    if slurp || files.len() > 1 {
        Ok(vec![values.into_iter().collect()])
    } else {
        Ok(values)
    }
}

/// Line and column (1-based) of `part`, a slice of `whole`, counted in the
/// user's filter (i.e. after the prelude).
fn position(whole: &str, part: &str) -> String {
    let offset = load::span(whole, part).start;
    let filter = &whole[PRELUDE.len().min(offset)..offset];
    let line = filter.matches('\n').count() + 1;
    let col = filter.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    if line == 1 {
        format!("column {col}")
    } else {
        format!("line {line}, column {col}")
    }
}

fn found(part: &str) -> String {
    match part.chars().next() {
        None => "end of filter".to_string(),
        Some(_) => {
            let s: String = part.chars().take(12).collect();
            format!("{s:?}")
        }
    }
}

fn load_error(code: &str, e: load::Error<&str>) -> String {
    let msgs: Vec<String> = match e {
        load::Error::Io(errs) => errs.into_iter().map(|(p, e)| format!("{p}: {e}")).collect(),
        load::Error::Lex(errs) => errs
            .into_iter()
            .map(|(expect, part)| {
                format!(
                    "{}: expected {}, found {}",
                    position(code, part),
                    expect.as_str(),
                    found(part)
                )
            })
            .collect(),
        load::Error::Parse(errs) => errs
            .into_iter()
            .map(|(expect, part)| {
                format!(
                    "{}: expected {}, found {}",
                    position(code, part),
                    expect.as_str(),
                    found(part)
                )
            })
            .collect(),
    };
    format!("jaq: syntax error\n{}", msgs.join("\n"))
}

/// Run `filter` (with tjex's prelude) on every input and collect all
/// outputs.
pub fn run(filter: &str, inputs: &[Val]) -> Result<Vec<Val>, String> {
    let filter = if filter.trim().is_empty() {
        "."
    } else {
        filter
    };
    let code = format!("{PRELUDE}{filter}");
    let program = File {
        code: code.as_str(),
        path: (),
    };

    let defs = jaq_core::defs()
        .chain(jaq_std::defs())
        .chain(jaq_json::defs());
    let funs = jaq_core::funs()
        .chain(jaq_std::funs())
        .chain(jaq_json::funs());
    let loader = Loader::new(defs);
    let arena = Arena::default();
    let modules = loader.load(&arena, program).map_err(|errs| {
        errs.into_iter()
            .map(|(_, e)| load_error(&code, e))
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    let compiled = Compiler::default()
        .with_funs(funs)
        .compile(modules)
        .map_err(|errs| {
            let msgs: Vec<String> = errs
                .into_iter()
                .flat_map(|(_, es)| es)
                .map(|(name, undefined)| {
                    format!(
                        "{}: undefined {} {name}",
                        position(&code, name),
                        undefined.as_str()
                    )
                })
                .collect();
            format!("jaq: compile error\n{}", msgs.join("\n"))
        })?;

    let mut outputs = Vec::new();
    for input in inputs {
        let ctx = Ctx::<data::JustLut<Val>>::new(&compiled.lut, Vars::new([]));
        for out in compiled.id.run((ctx, input.clone())).map(unwrap_valr) {
            outputs.push(out.map_err(|e| format!("jaq: error: {e}"))?);
        }
    }
    Ok(outputs)
}

/// Convert a jaq value to the `serde_json` value the tjex core works with,
/// keeping numbers exactly as jaq prints them.
pub fn to_json(v: &Val) -> Result<Value, String> {
    use jaq_json::Num;
    Ok(match v {
        Val::Null => Value::Null,
        Val::Bool(b) => Value::Bool(*b),
        // Like jq: NaN is printed as null, infinities as the largest floats.
        Val::Num(Num::Float(x)) if x.is_nan() => Value::Null,
        Val::Num(Num::Float(x)) if x.is_infinite() => Value::from(x.signum() * f64::MAX),
        Val::Num(n) => Value::Number(
            n.to_string()
                .parse()
                .map_err(|e| format!("invalid number {n}: {e}"))?,
        ),
        Val::TStr(s) | Val::BStr(s) => Value::String(String::from_utf8_lossy(s).into_owned()),
        Val::Arr(a) => Value::Array(a.iter().map(to_json).collect::<Result<_, _>>()?),
        Val::Obj(o) => Value::Object(
            o.iter()
                .map(|(k, v)| {
                    let k = match k {
                        Val::TStr(s) | Val::BStr(s) => String::from_utf8_lossy(s).into_owned(),
                        k => k.to_string(),
                    };
                    Ok((k, to_json(v)?))
                })
                .collect::<Result<_, String>>()?,
        ),
    })
}
