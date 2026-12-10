# AGENTS.md

Guidance for AI coding agents working on **tjex** (Tabular Json EXplorer), a
Rust TUI that lets you navigate JSON by interactively building a jq filter.

Start with [`docs/THEORY_OF_OPERATION.md`](docs/THEORY_OF_OPERATION.md): it
has the architecture, data flow and a source map of every file in `src/`.

## Core design rule

tjex has no JSON query engine of its own. **The jq filter in the prompt is the
single source of truth.** Table actions that navigate or transform data
(enter cell, expand, delete, sort, …) must be implemented by *editing the
prompt text*, which re-runs an external `jq`/`jaq`/`gojq` in the background.
Purely visual state (cursor, scrolling, hex display, transpose) lives in the
table panel and must not change the filter.

Generated jq must work with all three implementations (jq, jaq, gojq).

## Toolchain and commands

- Rust edition 2024, MSRV 1.85 (`Cargo.toml`).
- Runtime/test dependencies: `jq`; CI also installs `jaq` and `gojq`.

Before finishing, run what CI runs (`.github/workflows/test.yml`):

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

Tests that need a jq implementation which isn't installed are skipped locally;
CI sets `TJEX_REQUIRE_ALL_JQS=1` so they fail instead.

## Tests

- Unit tests live next to the code in `src/`.
- `tests/proptest_*.rs`: property-based tests (shared generators in
  `tests/common/mod.rs`).
- `tests/test_json_table.rs`: cell formatting and key ordering.
- `tests/integration_test.rs`: runs the real app against scripted cases in
  `tests/cases/integration_*.json` (screen size, inputs, optional config, and
  `input` / `type` / `sleep` / `expect` steps). To (re-)record expected
  screens, run with `TJEX_UPDATE_CASES=1`, optionally limited by
  `TJEX_UPDATE_PATTERN=<regex>`, then **review the diff** of the case file.
- `tests/readme.rs`: the README hotkey tables are generated from the key
  bindings. After adding or changing a binding or its description, regenerate
  with:

  ```bash
  TJEX_UPDATE_README=1 cargo test --test readme
  ```

New user-visible behaviour should come with an integration case (with a
`description`) and, where it fits, unit or property tests.

## Conventions

- Key bindings are data (`src/bindings.rs`): a named function with a
  description and an action enum value. The same data drives dispatch, config
  rebinding, the generated example config and the README tables, so give new
  functions a clear name and description. Use readable key aliases from
  `src/keys.rs` (`C-g`, `M-<right>`, …).
- Errors and status messages go to the status line (`TjexError`,
  `Event::Status`); don't panic on bad user input or jq failures.
- jq runs are asynchronous and cancellable; never block the UI loop on jq.
- Keep `docs/THEORY_OF_OPERATION.md` in sync when changing architecture,
  adding modules, config options or test infrastructure, and update the
  README for user-facing changes.
- Don't commit `target/` or `*.log` files.
