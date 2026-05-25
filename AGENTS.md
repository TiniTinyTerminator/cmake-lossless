# AGENTS.md — cmake-lossless

A hand-written recursive-descent parser that turns a CMake source file into a
typed AST with no information loss. No external parser dependencies.

See `TODO.md` for open work.

---

## Architecture

Everything lives in `src/lib.rs`. There is intentionally no module split — the file
is ~1 000 lines and straightforward to navigate.

```
parse(src: &str) -> Result<CMakeFile, ParseError>
    └── Parser (private struct)
            parse_file()       → Vec<Node>
            parse_node()       → Node
            parse_command()    → CommandInvocation
            parse_if()         → IfBlock
            parse_foreach()    → ForeachBlock
            parse_while()      → WhileBlock
            parse_function()   → FunctionDef
            parse_macro()      → MacroDef
            parse_block()      → BlockDef
            parse_args()       → Vec<Arg>
            parse_bracket_arg()
            parse_quoted_arg()
            parse_unquoted_arg()
```

`AllCommands` is a depth-first stack-based iterator over `CommandInvocation`
nodes. It recurses into `If`, `Foreach`, `While`, and `Block` bodies but **skips
`Function` and `Macro` bodies** — those are templates, not executed code.

---

## Key invariants

| Invariant | Where enforced |
|---|---|
| Command names are always lowercase in `name`; original case in `name_raw` | `parse_command` |
| Nested `(…)` argument groups are flattened into the parent arg list | `parse_args` |
| `Arg::raw` always contains the original source text verbatim | all `parse_*_arg` fns |
| `Arg::value` has escapes decoded and delimiters stripped, but variable refs (`${V}`) are preserved as-is | `parse_quoted_arg`, `parse_unquoted_arg` |
| `Function` and `Macro` bodies are parsed but skipped by `AllCommands` | `AllCommands::next` |
| `ParseError` always carries a 1-based line and column | `Parser::advance` |

**Lossless** means every byte of the original input is recoverable from the `raw`
fields of the nodes. Do not strip or transform `raw` during parsing.

---

## Adding to the public API

The parser is the only thing that should change `Arg`, `Node`, and block structs.
New public methods belong on `CMakeFile`, `CommandInvocation`, `IfBlock`, or `Arg`
as inherent `impl` blocks in the public-AST section at the top of `lib.rs`.

When making `AllCommands` public (see TODO), follow the naming convention used for
`std::slice::Iter` — a public struct with a `pub fn new(nodes: &'a [Node])` constructor.

---

## Adding semantic layers (variable tracker, `if` evaluator)

These are **analysis passes over the already-parsed AST**, not changes to the parser.
Implement them as:

- A free function `fn analyse(file: &CMakeFile) -> AnalysisResult`  
  or a method `CMakeFile::analyse(&self) -> AnalysisResult`

Keep them in separate files (`src/eval.rs`, `src/vars.rs`) rather than in `lib.rs`
once they exceed ~100 lines. Re-export from `lib.rs` so the public API surface
stays in one place.

**Important for the `if` evaluator:** return `Option<bool>` — `None` means "could
not determine statically". Never guess; callers must handle the unknown case.
Common constant predicates to handle first: `WIN32`, `UNIX`, `APPLE`, `MSVC`,
`CMAKE_SYSTEM_NAME STREQUAL "<OS>"`, and `NOT` / `AND` / `OR` of the above.

---

## Testing

Tests live in `tests/parser.rs` (integration-style: parse a string, assert AST shape)
and in `#[cfg(test)]` blocks at the bottom of `lib.rs` (unit-style: smaller helpers).

Pattern for a new parser test:

```rust
#[test]
fn my_new_case() {
    let src = r#"
my_command(ARG1 "quoted" [[bracket]])
"#;
    let file = parse(src).unwrap();
    let cmds: Vec<_> = file.all_commands().collect();
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].name, "my_command");
    assert_eq!(cmds[0].arg_values(), vec!["ARG1", "quoted", "bracket"]);
}
```

When testing error cases, assert on `ParseError::line` and `ParseError::column`
so regressions in error location are caught.

---

## What not to change

- Do not add external dependencies. The crate is intentionally zero-dep.
- Do not evaluate variable references inside the parser — that is an analysis
  pass, not a parsing concern.
- Do not change `Arg::raw` or `Arg::value` semantics without updating every
  consumer (`freight/src/migration/cmake.rs`, `vcpkg-converter/src/cmake_probe.rs`).
