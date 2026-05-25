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
