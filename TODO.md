# cmake-lossless TODO

## API

- ~~**Expose `AllCommands` as a public type.**~~  
  Done. `AllCommands::new(&[Node])` is now public.

- ~~**Add `CMakeFile::deep_commands_named(name)`.**~~  
  Done as `all_commands_named(name)`.

- ~~**Add `IfBlock::all_branches()`.**~~  
  Done as `IfBlock::branches()` returning `Branch<'_>` enum items.

- ~~**Add `Arg::as_list()`.**~~  
  Done. Splits on `;`, filters empty segments.

## Semantics

- ~~**Basic variable tracker.**~~  
  Done in `src/vars.rs` — `vars::collect(file)` returns `HashMap<String, String>`.

- ~~**`if` condition evaluator.**~~  
  Done in `src/eval.rs`:
  - `eval::eval_condition(args, vars)` → `Option<bool>` for constant predicates
  - `eval::platform_condition(args)` → `Option<&'static str>` mapping `WIN32` / `UNIX` / `APPLE` / etc. to freight OS names

## Round-trip / output

- ~~**Pretty-printer / emitter.**~~  
  Done in `src/emit.rs` — `emit::emit(file)` and `emit::emit_with(file, opts)`.
  Args re-emitted verbatim from `Arg::raw`; canonical 4-space indentation; block
  structure (if/elseif/else/foreach/while/function/macro/block) reconstructed.
  Comments are not stored in the AST and are dropped. Inter-arg whitespace
  (multi-line arg lists) is collapsed to a single space per gap.

## Tests

- ~~**Generator expression in argument position**~~ — added in `tests/parser.rs`.
- ~~**Semicolon list in unquoted arg**~~ — added in `tests/parser.rs`.
- ~~**`cmake_parse_arguments` call**~~ — added in `tests/parser.rs`.
- **`block()` / `endblock()` nesting** — already parsed, confirm iterator visits body. *(existing test covers this via `block_def` test)*
- ~~**CRLF line endings**~~ — already covered by `crlf_line_endings` test.

---

## Open work

### eval.rs

- **`VERSION_*` comparison operators** — `VERSION_LESS`, `VERSION_GREATER`,
  `VERSION_EQUAL`, `VERSION_LESS_EQUAL`, `VERSION_GREATER_EQUAL` are listed in
  `is_operator()` but `parse_atom` has no arm for them.  They're common in
  `cmake_minimum_required` guards and feature-detection blocks.

- **`IN_LIST` operator** — `IN_LIST` is in `is_operator()` but unimplemented.
  Evaluate `<val> IN_LIST <var>` by splitting the list variable on `;` and
  checking membership.

- **`MATCHES` regex operator** — currently always returns `None` with the note
  "We don't want to pull in a regex crate."  Consider a minimal `regex-lite`
  dep or a fallback that returns `None` only when the pattern contains special
  characters (covering literal-equality patterns like `STREQUAL` already does).

- **Compound `platform_condition`** — `platform_condition()` returns `None`
  for anything more than a single predicate.  Common patterns like
  `UNIX AND NOT APPLE` (→ `"linux"`) or `WIN32 AND MSVC` (→ `"windows"`)
  could be handled by a small decision table without full evaluation.

- **`option()` tracking in vars** — `option(VAR "doc" DEFAULT)` sets a cache
  variable; `vars::collect` currently ignores it.  Add an arm alongside `set`.

### vars.rs

- **`list(APPEND …)` / `list(PREPEND …)`** — `list()` commands that append or
  prepend to a variable are not tracked.  The common pattern is
  `set(SRCS a.c b.c)` followed by `list(APPEND SRCS c.c)`.

- **`string(REPLACE …)` and friends** — `string()` manipulation commands are
  untracked.  At minimum, `string(TOLOWER/TOUPPER VAR)` could be evaluated for
  literal inputs.

- **`file(GLOB VAR …)`** — not tracked; would require filesystem access.
  Could store `None` / unknown marker rather than leaving the variable absent.

### Traversal

- **`include()` following** — `include(some_module.cmake)` pulls in another
  CMake file.  Currently the parser ignores it.  An optional `FileResolver`
  callback would let callers feed included file content back into the AST.

- **`add_subdirectory()` following** — similar to `include()`; needed for
  cmake_probe to analyse projects that split their CMakeLists across
  subdirectories.  Currently `cmake_probe` only reads the root
  `CMakeLists.txt`.

### Emitter

- **Preserve original inter-arg whitespace** — multi-line argument lists are
  re-emitted with a single space between args because no whitespace is stored
  in the AST.  A `Whitespace` token between args (or a per-arg `leading_ws:
  Option<String>` field) would allow true lossless round-trips.

- **Comment preservation** — comments are currently dropped at parse time.
  A `Node::Comment(String)` variant (line comments) and `Node::BlockComment`
  (bracket comments) would allow tooling to preserve or rewrite comments.
