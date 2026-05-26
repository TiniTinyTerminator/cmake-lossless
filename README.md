# cmake-lossless

A hand-written recursive-descent CMake parser that produces a structured AST
mirroring the CMake grammar's block structure.  Arguments are preserved
verbatim (via `Arg::raw`) so the AST can be re-emitted without lossy
whitespace re-formatting.  Semantic values (escapes decoded, delimiters
stripped) are available via `Arg::value`.

Used by [`vcpkg-converter`](../vcpkg-converter) for portfile analysis and by
the `freight migrate cmake` sub-command in [`freight`](../freight).

---

## Quick start

```rust
use cmake_lossless::{parse, Node};

let src = r#"
cmake_minimum_required(VERSION 3.15)
project(myapp LANGUAGES CXX)
if(WIN32)
    target_link_libraries(myapp ws2_32)
endif()
add_executable(myapp src/main.cpp src/util.cpp)
"#;

let file = parse(src).unwrap();
// cmake_minimum_required  +  project  +  if-block  +  add_executable  = 4
assert_eq!(file.nodes.len(), 4);

// Walk every command invocation regardless of nesting depth.
for cmd in file.all_commands() {
    println!("{} (line {})", cmd.name, cmd.line);
}

// Access a specific command by name (case-insensitive).
for cmd in file.all_commands_named("add_executable") {
    let target = &cmd.args[0].value;
    let sources: Vec<&str> = cmd.args[1..].iter().map(|a| a.value.as_str()).collect();
    println!("target: {target}  sources: {sources:?}");
}
```

---

## AST

### `CMakeFile`

The root node returned by `parse()`.

```rust
pub struct CMakeFile {
    pub nodes: Vec<Node>,
}
```

`Node` is one of seven variants:

| Variant | CMake construct |
|---------|----------------|
| `Node::Command(CommandInvocation)` | Any command that is not a block keyword |
| `Node::If(IfBlock)` | `if(…) … [elseif…] [else…] endif()` |
| `Node::Foreach(ForeachBlock)` | `foreach(…) … endforeach()` |
| `Node::While(WhileBlock)` | `while(…) … endwhile()` |
| `Node::Function(FunctionDef)` | `function(…) … endfunction()` |
| `Node::Macro(MacroDef)` | `macro(…) … endmacro()` |
| `Node::Block(BlockDef)` | `block(…) … endblock()` |

Block-opening and block-closing commands (`if`, `endif`, `foreach`,
`endforeach`, …) are **not** `Command` nodes — their data lives directly in
the corresponding block struct.

### `CommandInvocation`

```rust
pub struct CommandInvocation {
    pub name:     String,   // lowercased for case-insensitive matching
    pub name_raw: String,   // original casing (e.g. "ADD_EXECUTABLE")
    pub args:     Vec<Arg>, // flat; nested (…) groups are flattened
    pub line:     usize,    // 1-based source line
}
```

`cmd.arg_values()` is a convenience that returns `Vec<&str>` of semantic
values (`Arg::value`).

### `IfBlock`

```rust
pub struct IfBlock {
    pub condition:       Vec<Arg>,
    pub then_nodes:      Vec<Node>,
    pub elseif_branches: Vec<(Vec<Arg>, Vec<Node>)>,  // (condition, body)
    pub else_nodes:      Option<Vec<Node>>,
    pub line:            usize,
}
```

`IfBlock::branches()` iterates all branches in source order, yielding
`Branch::Then`, `Branch::ElseIf`, or `Branch::Else`.

### `Arg`

```rust
pub struct Arg {
    pub kind:  ArgKind,  // Unquoted | Quoted | Bracket
    pub value: String,   // semantic value: escapes decoded, delimiters stripped
    pub raw:   String,   // verbatim source text including delimiters
}
```

The three CMake argument kinds:

| `ArgKind` | Source syntax | Notes |
|-----------|--------------|-------|
| `Unquoted` | `src/main.cpp`, `${VAR}` | Terminates at whitespace / `(` / `)` / `#` |
| `Quoted` | `"hello ${WORLD}"` | Escape sequences decoded; variable refs preserved verbatim |
| `Bracket` | `[[raw string]]`, `[=[has]=]` | No interpretation; content is verbatim |

`Arg::as_list()` splits `value` on `;`, emulating CMake list variable
expansion (filters empty segments from leading/trailing/double semicolons).

Variable references (`${V}`, `$ENV{V}`, `$CACHE{V}`) and generator
expressions (`$<TARGET_FILE:foo>`) are **preserved verbatim** in both
`value` and `raw` — this parser does not evaluate them.

Nested `(…)` argument groups are **flattened** into the surrounding arg
list in document order.

---

## Iterators

### `CMakeFile::all_commands()`

Depth-first iterator over every `CommandInvocation` in the file, recursing
into all block bodies.  `Function` and `Macro` bodies are **skipped** — they
are template definitions, not runtime code.

```rust
// Collect every find_package call anywhere in the file.
let pkgs: Vec<&str> = file
    .all_commands_named("find_package")
    .filter_map(|c| c.args.first().map(|a| a.value.as_str()))
    .collect();
```

### `CMakeFile::commands_named(name)`

Top-level search only (does not recurse into blocks).  Useful when you need
the top-level `project()` or `cmake_minimum_required()`.

### `AllCommands::new(nodes)`

Construct the same iterator over an arbitrary `&[Node]` slice — useful for
examining a block body directly without going through `CMakeFile`.

---

## Semantic modules

### `eval` — condition evaluator

```rust
use cmake_lossless::eval;

// Statically evaluate a constant condition.
let result: Option<bool> = eval::eval_condition(&if_block.condition, &vars);

// Map a platform predicate to a freight OS name.
let os: Option<&'static str> = eval::platform_condition(&if_block.condition);
// => Some("windows") for WIN32 / MSVC / WINDOWS
// => Some("macos")   for APPLE / MACOS / CMAKE_SYSTEM_NAME STREQUAL Darwin
// => Some("linux")   for CMAKE_SYSTEM_NAME STREQUAL Linux
// => Some("unix")    for UNIX
// => Some("android") for ANDROID
// => None            for compound / unknown conditions
```

`eval_condition` handles: boolean constants (`TRUE`/`YES`/`ON`/`1`,
`FALSE`/`NO`/`OFF`/`0`/`""`/`NOTFOUND`/`*-NOTFOUND`), `NOT`/`AND`/`OR`,
`STREQUAL`, `DEFINED`.  Everything else (variable refs, `EXISTS`,
`VERSION_GREATER`, regex `MATCHES`, …) returns `None`.

`platform_condition` recognises only **simple** one-token or three-token
predicates.  Compound conditions like `WIN32 AND NOT MSVC` return `None`.

### `vars` — variable tracker

```rust
use cmake_lossless::vars;

let table: std::collections::HashMap<String, String> = vars::collect(&file);
let version = table.get("VERSION").map(String::as_str);
```

Walks `set()` and `unset()` calls in document order (last write wins).
Handles:
- `set(VAR value)` → records `VAR = "value"`
- `set(VAR v1 v2 v3)` → records `VAR = "v1;v2;v3"` (CMake list join)
- `set(VAR)` or `unset(VAR)` → removes `VAR`
- `set(VAR val CACHE STRING "doc")` / `set(VAR val PARENT_SCOPE)` — strips
  trailing keywords, records value as-is

Variable references in values are **not** expanded; the stored string is the
literal text from source.  `Function`/`Macro` bodies are skipped.

### `emit` — pretty-printer

```rust
use cmake_lossless::emit;

let output: String = emit::emit(&file);

// Custom indentation:
let opts = emit::EmitOptions { indent: "  ".to_string() };
let output = emit::emit_with(&file, &opts);
```

Arguments are re-emitted verbatim from `Arg::raw` (preserving original
quoting style).  Block structure is re-indented with canonical 4-space
indentation by default.  Multi-line argument lists are collapsed to a single
space per gap — original line breaks inside `(…)` are not stored in the AST.
**Comments are not stored in the AST and will not appear in the output.**

---

## Key invariants

| Invariant | Detail |
|-----------|--------|
| `cmd.name` is lowercase | Always; use for matching. |
| `cmd.name_raw` has original case | Use when re-emitting. |
| `Arg::value` has escapes decoded | `\t` → tab, `\;` → `;`, `\"` → `"`. |
| `Arg::raw` is verbatim | Includes delimiters (`"…"`, `[[…]]`). |
| Variable refs preserved | `${V}`, `$ENV{V}`, `$CACHE{V}` appear literally in `value`. |
| Comments dropped | No comment representation in the AST. |
| `Function`/`Macro` bodies skipped | By `AllCommands`, `all_commands()`, `all_commands_named()`. |
| Nested `(…)` flattened | `if(A AND (B OR C))` → args `[A, AND, B, OR, C]`. |
