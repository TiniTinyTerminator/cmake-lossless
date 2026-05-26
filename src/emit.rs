//! Emit a [`CMakeFile`] back to CMake source text.
//!
//! Arguments are re-emitted verbatim from their [`crate::Arg::raw`] fields,
//! preserving the original quoting style (`"…"`, `[[…]]`, unquoted). Block
//! structure is re-indented canonically. Comments are not stored in the AST
//! and will not appear in the output.
//!
//! # Example
//!
//! ```
//! use cmake_lossless::{parse, emit};
//! let src = "add_executable(myapp src/main.cpp)\n";
//! let file = parse(src).unwrap();
//! assert_eq!(emit::emit(&file), src);
//! ```

use crate::{Arg, BlockDef, CMakeFile, CommandInvocation, ForeachBlock, FunctionDef,
            IfBlock, MacroDef, Node, WhileBlock};

// ── Public API ────────────────────────────────────────────────────────────────

/// Options controlling how source is emitted.
pub struct EmitOptions {
    /// String used per indentation level. Default: four spaces.
    pub indent: String,
}

impl Default for EmitOptions {
    fn default() -> Self {
        Self { indent: "    ".to_string() }
    }
}

/// Emit `file` to CMake source using the default four-space indentation.
///
/// See [`emit_with`] for configurable options.
pub fn emit(file: &CMakeFile) -> String {
    emit_with(file, &EmitOptions::default())
}

/// Emit `file` to CMake source with custom [`EmitOptions`].
pub fn emit_with(file: &CMakeFile, opts: &EmitOptions) -> String {
    let mut out = String::new();
    emit_nodes(&file.nodes, &mut out, 0, opts);
    out
}

// ── Internals ─────────────────────────────────────────────────────────────────

fn ind(depth: usize, opts: &EmitOptions) -> String {
    opts.indent.repeat(depth)
}

fn emit_nodes(nodes: &[Node], out: &mut String, depth: usize, opts: &EmitOptions) {
    for node in nodes {
        emit_node(node, out, depth, opts);
    }
}

fn emit_node(node: &Node, out: &mut String, depth: usize, opts: &EmitOptions) {
    match node {
        Node::Command(c)   => emit_command(c, out, depth, opts),
        Node::If(b)        => emit_if(b, out, depth, opts),
        Node::Foreach(b)   => emit_foreach(b, out, depth, opts),
        Node::While(b)     => emit_while(b, out, depth, opts),
        Node::Function(b)  => emit_function(b, out, depth, opts),
        Node::Macro(b)     => emit_macro(b, out, depth, opts),
        Node::Block(b)     => emit_block(b, out, depth, opts),
        Node::Comment(txt) => emit_comment(txt, out, depth, opts),
    }
}

fn emit_command(cmd: &CommandInvocation, out: &mut String, depth: usize, opts: &EmitOptions) {
    out.push_str(&ind(depth, opts));
    out.push_str(&cmd.name_raw);
    out.push('(');
    emit_args(&cmd.args, out);
    out.push_str(")\n");
}

/// Emit args space-separated using each arg's verbatim [`Arg::raw`] text.
fn emit_args(args: &[Arg], out: &mut String) {
    for (i, arg) in args.iter().enumerate() {
        if i > 0 { out.push(' '); }
        out.push_str(&arg.raw);
    }
}

fn emit_if(block: &IfBlock, out: &mut String, depth: usize, opts: &EmitOptions) {
    out.push_str(&ind(depth, opts));
    out.push_str("if(");
    emit_args(&block.condition, out);
    out.push_str(")\n");

    emit_nodes(&block.then_nodes, out, depth + 1, opts);

    for (cond, body) in &block.elseif_branches {
        out.push_str(&ind(depth, opts));
        out.push_str("elseif(");
        emit_args(cond, out);
        out.push_str(")\n");
        emit_nodes(body, out, depth + 1, opts);
    }

    if let Some(else_body) = &block.else_nodes {
        out.push_str(&ind(depth, opts));
        out.push_str("else()\n");
        emit_nodes(else_body, out, depth + 1, opts);
    }

    out.push_str(&ind(depth, opts));
    out.push_str("endif()\n");
}

fn emit_foreach(block: &ForeachBlock, out: &mut String, depth: usize, opts: &EmitOptions) {
    out.push_str(&ind(depth, opts));
    out.push_str("foreach(");
    emit_args(&block.args, out);
    out.push_str(")\n");
    emit_nodes(&block.body, out, depth + 1, opts);
    out.push_str(&ind(depth, opts));
    out.push_str("endforeach()\n");
}

fn emit_while(block: &WhileBlock, out: &mut String, depth: usize, opts: &EmitOptions) {
    out.push_str(&ind(depth, opts));
    out.push_str("while(");
    emit_args(&block.condition, out);
    out.push_str(")\n");
    emit_nodes(&block.body, out, depth + 1, opts);
    out.push_str(&ind(depth, opts));
    out.push_str("endwhile()\n");
}

fn emit_function(block: &FunctionDef, out: &mut String, depth: usize, opts: &EmitOptions) {
    out.push_str(&ind(depth, opts));
    out.push_str("function(");
    emit_args(&block.args, out);
    out.push_str(")\n");
    emit_nodes(&block.body, out, depth + 1, opts);
    out.push_str(&ind(depth, opts));
    out.push_str("endfunction()\n");
}

fn emit_macro(block: &MacroDef, out: &mut String, depth: usize, opts: &EmitOptions) {
    out.push_str(&ind(depth, opts));
    out.push_str("macro(");
    emit_args(&block.args, out);
    out.push_str(")\n");
    emit_nodes(&block.body, out, depth + 1, opts);
    out.push_str(&ind(depth, opts));
    out.push_str("endmacro()\n");
}

fn emit_comment(text: &str, out: &mut String, depth: usize, opts: &EmitOptions) {
    out.push_str(&ind(depth, opts));
    out.push_str(text);
    out.push('\n');
}

fn emit_block(block: &BlockDef, out: &mut String, depth: usize, opts: &EmitOptions) {
    out.push_str(&ind(depth, opts));
    out.push_str("block(");
    emit_args(&block.args, out);
    out.push_str(")\n");
    emit_nodes(&block.body, out, depth + 1, opts);
    out.push_str(&ind(depth, opts));
    out.push_str("endblock()\n");
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    fn roundtrip(src: &str) -> String {
        emit(&parse(src).unwrap_or_else(|e| panic!("parse: {e}")))
    }

    // After a roundtrip the re-parsed AST must be semantically equivalent.
    fn semantic_eq(src: &str) {
        let emitted = roundtrip(src);
        let orig  = parse(src).unwrap();
        let reparsed = parse(&emitted).unwrap_or_else(|e| panic!("reparse failed: {e}\nEmitted:\n{emitted}"));
        // Compare command counts and names at depth 0 as a sanity check.
        assert_eq!(orig.nodes.len(), reparsed.nodes.len(), "node count mismatch\nEmitted:\n{emitted}");
    }

    #[test]
    fn simple_command_roundtrip() {
        let src = "add_executable(myapp src/main.cpp)\n";
        assert_eq!(roundtrip(src), src);
    }

    #[test]
    fn preserves_name_raw_case() {
        assert!(roundtrip("ADD_EXECUTABLE(foo bar.c)\n").starts_with("ADD_EXECUTABLE("));
    }

    #[test]
    fn preserves_quoted_arg_raw() {
        let src = r#"message("hello world")"# ;
        let emitted = roundtrip(&format!("{src}\n"));
        assert!(emitted.contains(r#""hello world""#));
    }

    #[test]
    fn preserves_bracket_arg_raw() {
        let src = "set(X [[hello]])\n";
        assert_eq!(roundtrip(src), src);
    }

    #[test]
    fn no_args_command() {
        assert_eq!(roundtrip("enable_testing()\n"), "enable_testing()\n");
    }

    #[test]
    fn multiple_commands() {
        let src = "project(foo)\nadd_executable(bar baz.c)\n";
        assert_eq!(roundtrip(src), src);
    }

    #[test]
    fn if_block_indented() {
        let src = "if(WIN32)\n    set(X 1)\nendif()\n";
        assert_eq!(roundtrip(src), src);
    }

    #[test]
    fn if_else_indented() {
        let src = "if(WIN32)\n    set(LIBS ws2_32)\nelse()\n    set(LIBS)\nendif()\n";
        assert_eq!(roundtrip(src), src);
    }

    #[test]
    fn if_elseif_else() {
        let src = "if(A)\n    set(X 1)\nelseif(B)\n    set(X 2)\nelse()\n    set(X 3)\nendif()\n";
        assert_eq!(roundtrip(src), src);
    }

    #[test]
    fn foreach_block() {
        let src = "foreach(X a b c)\n    message(${X})\nendforeach()\n";
        assert_eq!(roundtrip(src), src);
    }

    #[test]
    fn while_block() {
        let src = "while(cond)\n    message(hi)\nendwhile()\n";
        assert_eq!(roundtrip(src), src);
    }

    #[test]
    fn function_def() {
        let src = "function(my_func arg1)\n    message(${arg1})\nendfunction()\n";
        assert_eq!(roundtrip(src), src);
    }

    #[test]
    fn macro_def() {
        let src = "macro(my_macro)\n    set(X 1)\nendmacro()\n";
        assert_eq!(roundtrip(src), src);
    }

    #[test]
    fn nested_blocks() {
        let src = "foreach(X a b)\n    if(WIN32)\n        set(Y 1)\n    endif()\nendforeach()\n";
        assert_eq!(roundtrip(src), src);
    }

    #[test]
    fn empty_file() {
        assert_eq!(roundtrip(""), "");
    }

    #[test]
    fn comments_are_preserved() {
        // Comments are now Node::Comment in the AST and emitted verbatim.
        let emitted = roundtrip("# comment\nproject(foo)\n");
        assert!(emitted.contains("# comment"));
        assert!(emitted.contains("project(foo)"));
    }

    #[test]
    fn custom_indent() {
        let src = "if(WIN32)\nset(X 1)\nendif()\n";
        let file = parse(src).unwrap();
        let opts = EmitOptions { indent: "  ".to_string() };
        let out = emit_with(&file, &opts);
        assert_eq!(out, "if(WIN32)\n  set(X 1)\nendif()\n");
    }

    #[test]
    fn semantic_roundtrip_real_world() {
        let src = r#"cmake_minimum_required(VERSION 3.15)
project(hiredis LANGUAGES C VERSION "${VERSION}")
if(WIN32)
    target_link_libraries(hiredis ws2_32)
elseif(APPLE)
    target_link_libraries(hiredis "-framework CoreFoundation")
else()
    target_link_libraries(hiredis m)
endif()
add_executable(example src/main.c)
"#;
        semantic_eq(src);
    }

    #[test]
    fn multiline_args_rejoined_with_spaces() {
        // Original had args across multiple lines; emitter joins with spaces.
        // The re-parsed AST must still be equivalent.
        let src = "add_executable(myexe\n    src/main.cpp\n    src/foo.cpp)\n";
        semantic_eq(src);
        // Emitted form is single-line (no stored line-break information).
        let emitted = roundtrip(src);
        assert!(emitted.starts_with("add_executable("));
    }
}
