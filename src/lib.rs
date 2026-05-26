//! Lossless CMake parser backed by [tree-sitter-cmake].
//!
//! The AST mirrors the grammar's block structure:
//! `if/endif`, `foreach/endforeach`, `while/endwhile`,
//! `function/endfunction`, `macro/endmacro`, and `block/endblock` are
//! represented as proper block nodes containing a `Vec<Node>` body.
//! Comments are preserved as [`Node::Comment`] nodes.
//! All other commands are [`CommandInvocation`] leaf nodes.
//!
//! # Argument types
//!
//! | Kind      | Source syntax        | Example              |
//! |-----------|---------------------|----------------------|
//! | Bracket   | `[=*[…]=*]`         | `[[raw string]]`     |
//! | Quoted    | `"…"`               | `"hello ${WORLD}"`   |
//! | Unquoted  | bare word / path    | `src/main.cpp`       |
//!
//! Nested `(…)` argument groups are **flattened** into the surrounding
//! argument list.  Variable references (`${V}`, `$ENV{V}`, `$CACHE{V}`)
//! and generator expressions (`$<…>`) are preserved verbatim in
//! [`Arg::value`] — this library does not evaluate them.
//!
//! # Example
//!
//! ```
//! let src = r#"
//! project(myapp VERSION 1.2.3 LANGUAGES CXX)
//! if(WIN32)
//!     target_link_libraries(myapp ws2_32)
//! endif()
//! add_executable(myexe
//!     src/main.cpp
//!     src/foo.cpp)
//! "#;
//!
//! use cmake_lossless::{parse, Node};
//! let file = parse(src).unwrap();
//! // project + if-block + add_executable = 3 top-level nodes
//! assert_eq!(file.nodes.len(), 3);
//! assert!(matches!(file.nodes[1], Node::If(_)));
//! ```

pub mod emit;
pub mod eval;
pub mod vars;

// ── Public AST ────────────────────────────────────────────────────────────────

/// A parsed CMake file.
#[derive(Debug, Clone)]
pub struct CMakeFile {
    pub nodes: Vec<Node>,
}

/// A top-level or body-level node.
#[derive(Debug, Clone)]
pub enum Node {
    /// A regular command invocation (not a block-opening keyword).
    Command(CommandInvocation),
    /// `if(…) … [elseif(…) …] [else() …] endif()`
    If(IfBlock),
    /// `foreach(…) … endforeach()`
    Foreach(ForeachBlock),
    /// `while(…) … endwhile()`
    While(WhileBlock),
    /// `function(name …) … endfunction()`
    Function(FunctionDef),
    /// `macro(name …) … endmacro()`
    Macro(MacroDef),
    /// `block(…) … endblock()`
    Block(BlockDef),
    /// A line comment (`# …`) or bracket comment (`#[[ … ]]`).
    /// Stored verbatim (without the leading indent whitespace).
    Comment(String),
}

/// A single `identifier(…)` command invocation (leaf node).
#[derive(Debug, Clone)]
pub struct CommandInvocation {
    /// Command name, lowercased for case-insensitive matching.
    pub name: String,
    /// Original case of the command name in the source.
    pub name_raw: String,
    /// Flat argument list. Nested `(…)` groups are flattened in document order.
    pub args: Vec<Arg>,
    /// 1-based line number of the command name in the source.
    pub line: usize,
}

impl CommandInvocation {
    /// Return argument values as `Vec<&str>` (semantic values, escapes decoded).
    pub fn arg_values(&self) -> Vec<&str> {
        self.args.iter().map(|a| a.value.as_str()).collect()
    }
}

/// `if(condition) then_nodes [elseif(condition) nodes…] [else() nodes] endif()`
#[derive(Debug, Clone)]
pub struct IfBlock {
    /// Argument list of the opening `if(…)`.
    pub condition: Vec<Arg>,
    pub then_nodes: Vec<Node>,
    /// Each `(condition_args, body_nodes)` pair for `elseif` branches.
    pub elseif_branches: Vec<(Vec<Arg>, Vec<Node>)>,
    /// Body of the `else()` branch, if present.
    pub else_nodes: Option<Vec<Node>>,
    pub line: usize,
}

/// One branch of an `if`/`elseif`/`else` block.
#[derive(Debug)]
pub enum Branch<'a> {
    /// The opening `if(condition)` branch.
    Then   { condition: &'a [Arg], body: &'a [Node] },
    /// An `elseif(condition)` branch.
    ElseIf { condition: &'a [Arg], body: &'a [Node] },
    /// The `else()` branch.
    Else   {                        body: &'a [Node] },
}

impl IfBlock {
    /// Iterate over all branches in source order: `then`, zero or more
    /// `elseif`, optional `else`.
    pub fn branches(&self) -> impl Iterator<Item = Branch<'_>> {
        let then_it = std::iter::once(Branch::Then {
            condition: &self.condition,
            body: &self.then_nodes,
        });
        let elseif_it = self.elseif_branches.iter().map(|(cond, body)| {
            Branch::ElseIf { condition: cond, body }
        });
        let else_it = self.else_nodes.iter().map(|body| Branch::Else { body });
        then_it.chain(elseif_it).chain(else_it)
    }
}

#[derive(Debug, Clone)]
pub struct ForeachBlock {
    /// Arguments of the opening `foreach(…)`.
    pub args: Vec<Arg>,
    pub body: Vec<Node>,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct WhileBlock {
    pub condition: Vec<Arg>,
    pub body: Vec<Node>,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct FunctionDef {
    /// First arg is the function name; rest are parameter names.
    pub args: Vec<Arg>,
    pub body: Vec<Node>,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct MacroDef {
    pub args: Vec<Arg>,
    pub body: Vec<Node>,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct BlockDef {
    pub args: Vec<Arg>,
    pub body: Vec<Node>,
    pub line: usize,
}

/// A single argument.
#[derive(Debug, Clone, PartialEq)]
pub struct Arg {
    pub kind: ArgKind,
    /// Semantic value: escapes decoded, bracket/quote delimiters stripped.
    /// Variable references (`${V}`, `$ENV{V}`, `$CACHE{V}`) and generator
    /// expressions (`$<…>`) are preserved verbatim.
    pub value: String,
    /// Original source text including delimiters.
    pub raw: String,
}

impl Arg {
    /// Split this argument's value on `;`, as CMake does when expanding list
    /// variables.  Empty segments (from leading/trailing/consecutive `;`) are
    /// filtered out.
    pub fn as_list(&self) -> Vec<&str> {
        self.value.split(';').filter(|s| !s.is_empty()).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgKind {
    /// Word, path, variable ref, flag — terminates at whitespace/`(`/`)`/`#`
    Unquoted,
    /// `"…"` string with escape sequences.
    Quoted,
    /// `[=*[…]=*]` raw string — no interpretation inside.
    Bracket,
}

// ── Error type ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    pub message: String,
    pub line: usize,
    pub column: usize,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cmake parse error at {}:{}: {}", self.line, self.column, self.message)
    }
}

impl std::error::Error for ParseError {}

// ── Entry point ───────────────────────────────────────────────────────────────

/// Parse a `CMakeLists.txt` source string into a [`CMakeFile`].
pub fn parse(src: &str) -> Result<CMakeFile, ParseError> {
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&tree_sitter_cmake::LANGUAGE.into())
        .map_err(|e| ParseError { message: e.to_string(), line: 0, column: 0 })?;

    let tree = parser
        .parse(src, None)
        .ok_or_else(|| ParseError { message: "tree-sitter returned no tree".into(), line: 0, column: 0 })?;

    let root = tree.root_node();
    if root.has_error() {
        if let Some(e) = first_parse_error(root, src) {
            return Err(e);
        }
    }

    Ok(translate_file(src, root))
}

// ── Helpers on CMakeFile ──────────────────────────────────────────────────────

impl CMakeFile {
    /// Iterate over all [`CommandInvocation`] nodes in the file, recursing
    /// into block bodies.  `Function`/`Macro` bodies and `Comment` nodes are
    /// not yielded.
    pub fn all_commands(&self) -> impl Iterator<Item = &CommandInvocation> {
        AllCommands::new(&self.nodes)
    }

    /// Iterate over top-level `Command` nodes with the given name
    /// (case-insensitive).  Does not recurse into block bodies.
    pub fn commands_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a CommandInvocation> {
        let lower = name.to_lowercase();
        self.nodes.iter().filter_map(move |n| {
            if let Node::Command(c) = n {
                if c.name == lower { return Some(c); }
            }
            None
        })
    }

    /// Iterate over **all** `Command` nodes with the given name, recursing
    /// into block bodies (case-insensitive).  `Function`/`Macro` bodies are
    /// skipped.
    pub fn all_commands_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a CommandInvocation> {
        let lower = name.to_lowercase();
        self.all_commands().filter(move |c| c.name == lower)
    }
}

/// Depth-first iterator over all [`CommandInvocation`] nodes, recursing into
/// block bodies.
///
/// `Function` and `Macro` bodies are skipped — they are template definitions.
/// `Comment` nodes are skipped — they carry no command data.
///
/// Obtain via [`CMakeFile::all_commands`] or directly with
/// [`AllCommands::new`] to iterate an arbitrary `&[Node]`.
pub struct AllCommands<'a> {
    stack: Vec<std::slice::Iter<'a, Node>>,
}

impl<'a> AllCommands<'a> {
    /// Create an iterator over the given node slice.
    pub fn new(nodes: &'a [Node]) -> Self {
        Self { stack: vec![nodes.iter()] }
    }
}

impl<'a> Iterator for AllCommands<'a> {
    type Item = &'a CommandInvocation;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let top = self.stack.last_mut()?;
            match top.next() {
                None => { self.stack.pop(); }
                Some(node) => {
                    let body: &'a [Node] = match node {
                        Node::Command(c) => return Some(c),
                        Node::If(b) => {
                            if let Some(e) = &b.else_nodes {
                                self.stack.push(e.iter());
                            }
                            for (_, ei_body) in b.elseif_branches.iter().rev() {
                                self.stack.push(ei_body.iter());
                            }
                            &b.then_nodes
                        }
                        Node::Foreach(b) => &b.body,
                        Node::While(b)   => &b.body,
                        Node::Block(b)   => &b.body,
                        // Skip bodies of template definitions and comments.
                        Node::Function(_) | Node::Macro(_) | Node::Comment(_) => continue,
                    };
                    self.stack.push(body.iter());
                }
            }
        }
    }
}

// ── tree-sitter translation ───────────────────────────────────────────────────

fn translate_file(src: &str, root: tree_sitter::Node) -> CMakeFile {
    let mut nodes = Vec::new();
    for i in 0..root.child_count() {
        if let Some(n) = translate_node(src, root.child(i).unwrap()) {
            nodes.push(n);
        }
    }
    CMakeFile { nodes }
}

fn translate_node(src: &str, node: tree_sitter::Node) -> Option<Node> {
    match node.kind() {
        "normal_command"  => Some(Node::Command(translate_command(src, node))),
        "if_condition"    => Some(Node::If(translate_if(src, node))),
        "foreach_loop"    => Some(Node::Foreach(translate_foreach(src, node))),
        "while_loop"      => Some(Node::While(translate_while(src, node))),
        "function_def"    => Some(Node::Function(translate_function(src, node))),
        "macro_def"       => Some(Node::Macro(translate_macro(src, node))),
        "block_def"       => Some(Node::Block(translate_block_def(src, node))),
        "line_comment" | "bracket_comment"
                          => Some(Node::Comment(node_text(src, node).to_string())),
        _                 => None,
    }
}

fn translate_command(src: &str, node: tree_sitter::Node) -> CommandInvocation {
    let line = node.start_position().row + 1;
    let mut name_raw = String::new();
    let mut args = Vec::new();
    for i in 0..node.child_count() {
        let child = node.child(i).unwrap();
        match child.kind() {
            "identifier"    => name_raw = node_text(src, child).to_string(),
            "argument_list" => args = translate_argument_list(src, child),
            _ => {}
        }
    }
    CommandInvocation { name: name_raw.to_lowercase(), name_raw, args, line }
}

fn translate_argument_list(src: &str, node: tree_sitter::Node) -> Vec<Arg> {
    let mut args = Vec::new();
    for i in 0..node.child_count() {
        let child = node.child(i).unwrap();
        // Collect argument nodes; skip "(" ")" (nested paren delimiters — their
        // argument children are already siblings, so flattening is automatic)
        // and inline comments (line_comment / bracket_comment inside the arg list).
        if child.kind() == "argument" {
            if let Some(arg) = translate_argument(src, child) {
                args.push(arg);
            }
        }
    }
    args
}

fn translate_argument(src: &str, node: tree_sitter::Node) -> Option<Arg> {
    for i in 0..node.child_count() {
        let child = node.child(i).unwrap();
        match child.kind() {
            "unquoted_argument" => {
                let raw = node_text(src, child).to_string();
                let value = decode_unquoted(&raw);
                return Some(Arg { kind: ArgKind::Unquoted, value, raw });
            }
            "quoted_argument" => {
                let raw = node_text(src, child).to_string();
                let value = decode_quoted(&raw);
                return Some(Arg { kind: ArgKind::Quoted, value, raw });
            }
            "bracket_argument" => {
                let raw = node_text(src, child).to_string();
                // tree-sitter-cmake strips the optional leading newline from
                // bracket_argument_content (per the CMake grammar rule).
                let value = bracket_content(src, child);
                return Some(Arg { kind: ArgKind::Bracket, value, raw });
            }
            _ => {}
        }
    }
    None
}

fn bracket_content(src: &str, node: tree_sitter::Node) -> String {
    for i in 0..node.child_count() {
        let child = node.child(i).unwrap();
        if child.kind() == "bracket_argument_content" {
            return node_text(src, child).to_string();
        }
    }
    String::new()
}

// ── Block translators ─────────────────────────────────────────────────────────

fn translate_if(src: &str, node: tree_sitter::Node) -> IfBlock {
    let line = node.start_position().row + 1;
    let mut condition = Vec::new();
    let mut then_nodes = Vec::new();
    let mut elseif_branches: Vec<(Vec<Arg>, Vec<Node>)> = Vec::new();
    let mut else_nodes: Option<Vec<Node>> = None;

    // Walk children, tracking which header command was last seen so the
    // following `body` node knows where to go.
    enum Last { If, ElseIf, Else }
    let mut last = Last::If;
    let mut pending_elseif_cond: Vec<Arg> = Vec::new();

    for i in 0..node.child_count() {
        let child = node.child(i).unwrap();
        match child.kind() {
            "if_command"     => { condition = get_arg_list(src, child); last = Last::If; }
            "elseif_command" => { pending_elseif_cond = get_arg_list(src, child); last = Last::ElseIf; }
            "else_command"   => { last = Last::Else; }
            "body" => {
                let body_nodes = translate_body(src, child);
                match last {
                    Last::If     => then_nodes = body_nodes,
                    Last::ElseIf => elseif_branches.push((std::mem::take(&mut pending_elseif_cond), body_nodes)),
                    Last::Else   => else_nodes = Some(body_nodes),
                }
            }
            "endif_command" => {}
            _ => {}
        }
    }
    IfBlock { condition, then_nodes, elseif_branches, else_nodes, line }
}

fn translate_foreach(src: &str, node: tree_sitter::Node) -> ForeachBlock {
    let line = node.start_position().row + 1;
    let mut args = Vec::new();
    let mut body = Vec::new();
    for i in 0..node.child_count() {
        let child = node.child(i).unwrap();
        match child.kind() {
            "foreach_command"    => args = get_arg_list(src, child),
            "body"               => body = translate_body(src, child),
            "endforeach_command" => {}
            _ => {}
        }
    }
    ForeachBlock { args, body, line }
}

fn translate_while(src: &str, node: tree_sitter::Node) -> WhileBlock {
    let line = node.start_position().row + 1;
    let mut condition = Vec::new();
    let mut body = Vec::new();
    for i in 0..node.child_count() {
        let child = node.child(i).unwrap();
        match child.kind() {
            "while_command"    => condition = get_arg_list(src, child),
            "body"             => body = translate_body(src, child),
            "endwhile_command" => {}
            _ => {}
        }
    }
    WhileBlock { condition, body, line }
}

fn translate_function(src: &str, node: tree_sitter::Node) -> FunctionDef {
    let line = node.start_position().row + 1;
    let mut args = Vec::new();
    let mut body = Vec::new();
    for i in 0..node.child_count() {
        let child = node.child(i).unwrap();
        match child.kind() {
            "function_command"    => args = get_arg_list(src, child),
            "body"                => body = translate_body(src, child),
            "endfunction_command" => {}
            _ => {}
        }
    }
    FunctionDef { args, body, line }
}

fn translate_macro(src: &str, node: tree_sitter::Node) -> MacroDef {
    let line = node.start_position().row + 1;
    let mut args = Vec::new();
    let mut body = Vec::new();
    for i in 0..node.child_count() {
        let child = node.child(i).unwrap();
        match child.kind() {
            "macro_command"    => args = get_arg_list(src, child),
            "body"             => body = translate_body(src, child),
            "endmacro_command" => {}
            _ => {}
        }
    }
    MacroDef { args, body, line }
}

fn translate_block_def(src: &str, node: tree_sitter::Node) -> BlockDef {
    let line = node.start_position().row + 1;
    let mut args = Vec::new();
    let mut body = Vec::new();
    for i in 0..node.child_count() {
        let child = node.child(i).unwrap();
        match child.kind() {
            "block_command"    => args = get_arg_list(src, child),
            "body"             => body = translate_body(src, child),
            "endblock_command" => {}
            _ => {}
        }
    }
    BlockDef { args, body, line }
}

fn translate_body(src: &str, node: tree_sitter::Node) -> Vec<Node> {
    let mut nodes = Vec::new();
    for i in 0..node.child_count() {
        if let Some(n) = translate_node(src, node.child(i).unwrap()) {
            nodes.push(n);
        }
    }
    nodes
}

/// Extract the `argument_list` from a block-opening command node (e.g.
/// `if_command`, `foreach_command`, …) and translate it to a flat `Vec<Arg>`.
fn get_arg_list(src: &str, node: tree_sitter::Node) -> Vec<Arg> {
    for i in 0..node.child_count() {
        let child = node.child(i).unwrap();
        if child.kind() == "argument_list" {
            return translate_argument_list(src, child);
        }
    }
    Vec::new()
}

fn node_text<'a>(src: &'a str, node: tree_sitter::Node) -> &'a str {
    &src[node.byte_range()]
}

// ── Error detection ───────────────────────────────────────────────────────────

fn first_parse_error(node: tree_sitter::Node, src: &str) -> Option<ParseError> {
    if node.is_error() {
        let pos = node.start_position();
        let snippet: String = src[node.byte_range()].chars().take(40).collect();
        return Some(ParseError {
            message: format!("unexpected {:?}", snippet),
            line:    pos.row + 1,
            column:  pos.column + 1,
        });
    }
    if node.is_missing() {
        let pos = node.start_position();
        return Some(ParseError {
            message: format!("missing {}", node.kind()),
            line:    pos.row + 1,
            column:  pos.column + 1,
        });
    }
    for i in 0..node.child_count() {
        if let Some(e) = first_parse_error(node.child(i).unwrap(), src) {
            return Some(e);
        }
    }
    None
}

// ── Escape decoding ───────────────────────────────────────────────────────────

/// Decode escape sequences in an unquoted argument's raw text.
fn decode_unquoted(raw: &str) -> String {
    let b = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 1 < b.len() {
            i += 1;
            match b[i] {
                b'\n' => {}                                          // line continuation
                b'\r' => { if i + 1 < b.len() && b[i + 1] == b'\n' { i += 1; } }
                b't'  => out.push('\t'),
                b'r'  => out.push('\r'),
                b'n'  => out.push('\n'),
                b';'  => out.push(';'),
                c     => out.push(c as char),
            }
        } else {
            out.push(b[i] as char);
        }
        i += 1;
    }
    out
}

/// Decode a quoted argument: strip surrounding `"` delimiters and decode
/// escape sequences (same rules as unquoted, plus line continuation inside
/// quotes).
fn decode_quoted(raw: &str) -> String {
    let inner = raw
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(raw);
    decode_unquoted(inner)
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn p(src: &str) -> CMakeFile {
        parse(src).unwrap_or_else(|e| panic!("parse failed: {e}"))
    }

    // ── Flat commands ─────────────────────────────────────────────────────────

    #[test]
    fn single_command_no_args() {
        let f = p("enable_testing()");
        assert_eq!(f.nodes.len(), 1);
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.name, "enable_testing");
        assert!(c.args.is_empty());
    }

    #[test]
    fn command_name_case_normalised() {
        let f = p("ADD_EXECUTABLE(foo bar.c)");
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.name, "add_executable");
        assert_eq!(c.name_raw, "ADD_EXECUTABLE");
    }

    #[test]
    fn multiple_flat_commands() {
        let f = p("project(foo)\nadd_executable(bar baz.c)\n");
        assert_eq!(f.nodes.len(), 2);
    }

    #[test]
    fn line_numbers() {
        let f = p("project(foo)\n\nadd_executable(bar baz.c)\n");
        let Node::Command(a) = &f.nodes[0] else { panic!() };
        let Node::Command(b) = &f.nodes[1] else { panic!() };
        assert_eq!(a.line, 1);
        assert_eq!(b.line, 3);
    }

    // ── Argument types ────────────────────────────────────────────────────────

    #[test]
    fn unquoted_args() {
        let f = p("add_executable(myexe src/main.cpp)");
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.arg_values(), vec!["myexe", "src/main.cpp"]);
    }

    #[test]
    fn unquoted_variable_ref() {
        let f = p("add_library(foo ${FOO_SRCS})");
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.arg_values(), vec!["foo", "${FOO_SRCS}"]);
    }

    #[test]
    fn env_and_cache_var_refs() {
        let f = p(r"set(X $ENV{PATH} $CACHE{Y})");
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.arg_values(), vec!["X", "$ENV{PATH}", "$CACHE{Y}"]);
    }

    #[test]
    fn generator_expression() {
        let f = p(r"target_link_libraries(foo $<TARGET_FILE:bar>)");
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.args[1].value, "$<TARGET_FILE:bar>");
        assert_eq!(c.args[1].kind, ArgKind::Unquoted);
    }

    #[test]
    fn unquoted_escape_identity() {
        let f = p(r"set(X \;)");
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.args[1].value, ";");
    }

    #[test]
    fn unquoted_escape_encoded() {
        let f = p(r"set(X \t\n)");
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.args[1].value, "\t\n");
    }

    #[test]
    fn quoted_arg() {
        let f = p(r#"message("hello world")"#);
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.args[0].value, "hello world");
        assert_eq!(c.args[0].kind, ArgKind::Quoted);
    }

    #[test]
    fn quoted_escape() {
        let f = p(r#"message("say \"hi\"")"#);
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.args[0].value, r#"say "hi""#);
    }

    #[test]
    fn quoted_continuation() {
        let f = p("message(\"hello \\\nworld\")");
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.args[0].value, "hello world");
    }

    #[test]
    fn quoted_var_ref_preserved() {
        let f = p(r#"message("value is ${MY_VAR}")"#);
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.args[0].value, "value is ${MY_VAR}");
    }

    #[test]
    fn bracket_arg_level0() {
        let f = p("set(X [[hello world]])");
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.args[1].value, "hello world");
        assert_eq!(c.args[1].kind, ArgKind::Bracket);
    }

    #[test]
    fn bracket_arg_level1() {
        let f = p("set(X [=[contains ] bracket]=])");
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.args[1].value, "contains ] bracket");
    }

    #[test]
    fn bracket_arg_leading_newline_stripped() {
        let f = p("set(X [[\nhello]])");
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.args[1].value, "hello");
    }

    // ── Comments ──────────────────────────────────────────────────────────────

    #[test]
    fn line_comment_is_comment_node() {
        // Top-level line comments become Node::Comment.
        let f = p("project(foo) # comment\nadd_executable(bar baz.c)");
        assert_eq!(f.nodes.len(), 3); // project + comment + add_executable
        assert!(matches!(f.nodes[1], Node::Comment(_)));
    }

    #[test]
    fn bracket_comment_is_comment_node() {
        let f = p("#[[ this whole\nblock is a comment ]]\nproject(foo)");
        assert_eq!(f.nodes.len(), 2); // bracket_comment + project
        assert!(matches!(f.nodes[0], Node::Comment(_)));
    }

    #[test]
    fn only_comments_gives_comment_nodes() {
        let f = p("# comment\n#[[ bracket ]]\n");
        assert_eq!(f.nodes.len(), 2);
        assert!(f.nodes.iter().all(|n| matches!(n, Node::Comment(_))));
    }

    #[test]
    fn inline_comment_in_args_skipped() {
        // Comments inside an argument list are not represented as arguments.
        let f = p("project(foo # name\n VERSION 1.0)");
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.arg_values(), vec!["foo", "VERSION", "1.0"]);
    }

    // ── Multi-line ────────────────────────────────────────────────────────────

    #[test]
    fn multiline_executable() {
        let f = p("add_executable(myexe\n    src/main.cpp\n    src/foo.cpp\n)");
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.arg_values(), vec!["myexe", "src/main.cpp", "src/foo.cpp"]);
    }

    // ── Nested paren groups ───────────────────────────────────────────────────

    #[test]
    fn nested_parens_flattened() {
        let f = p("if(A AND (B OR C))\nendif()");
        let Node::If(b) = &f.nodes[0] else { panic!() };
        let vals: Vec<&str> = b.condition.iter().map(|a| a.value.as_str()).collect();
        assert_eq!(vals, vec!["A", "AND", "B", "OR", "C"]);
    }

    // ── Block structures ──────────────────────────────────────────────────────

    #[test]
    fn if_block_basic() {
        let src = "if(WIN32)\n  target_link_libraries(app ws2_32)\nendif()";
        let f = p(src);
        assert_eq!(f.nodes.len(), 1);
        let Node::If(b) = &f.nodes[0] else { panic!("expected If") };
        assert_eq!(b.condition[0].value, "WIN32");
        assert_eq!(b.then_nodes.len(), 1);
        assert!(b.elseif_branches.is_empty());
        assert!(b.else_nodes.is_none());
    }

    #[test]
    fn if_else_block() {
        let src = "if(WIN32)\n  set(LIBS ws2_32)\nelse()\n  set(LIBS)\nendif()";
        let f = p(src);
        let Node::If(b) = &f.nodes[0] else { panic!() };
        assert_eq!(b.then_nodes.len(), 1);
        assert!(b.else_nodes.is_some());
        assert_eq!(b.else_nodes.as_ref().unwrap().len(), 1);
    }

    #[test]
    fn if_elseif_else_block() {
        let src = "if(A)\n  set(X 1)\nelseif(B)\n  set(X 2)\nelse()\n  set(X 3)\nendif()";
        let f = p(src);
        let Node::If(b) = &f.nodes[0] else { panic!() };
        assert_eq!(b.then_nodes.len(), 1);
        assert_eq!(b.elseif_branches.len(), 1);
        assert_eq!(b.elseif_branches[0].0[0].value, "B");
        assert!(b.else_nodes.is_some());
    }

    #[test]
    fn foreach_block() {
        let src = "foreach(X a b c)\n  message(${X})\nendforeach()";
        let f = p(src);
        assert_eq!(f.nodes.len(), 1);
        let Node::Foreach(b) = &f.nodes[0] else { panic!() };
        assert_eq!(b.args[0].value, "X");
        assert_eq!(b.body.len(), 1);
    }

    #[test]
    fn while_block() {
        let src = "while(cond)\n  message(hi)\nendwhile()";
        let f = p(src);
        let Node::While(b) = &f.nodes[0] else { panic!() };
        assert_eq!(b.condition[0].value, "cond");
        assert_eq!(b.body.len(), 1);
    }

    #[test]
    fn function_def() {
        let src = "function(my_func arg1)\n  message(${arg1})\nendfunction()";
        let f = p(src);
        let Node::Function(b) = &f.nodes[0] else { panic!() };
        assert_eq!(b.args[0].value, "my_func");
        assert_eq!(b.args[1].value, "arg1");
        assert_eq!(b.body.len(), 1);
    }

    #[test]
    fn macro_def() {
        let src = "macro(my_macro)\n  set(X 1)\nendmacro()";
        let f = p(src);
        let Node::Macro(b) = &f.nodes[0] else { panic!() };
        assert_eq!(b.args[0].value, "my_macro");
    }

    #[test]
    fn nested_if_inside_foreach() {
        let src = "foreach(X a b)\n  if(WIN32)\n    set(Y 1)\n  endif()\nendforeach()";
        let f = p(src);
        let Node::Foreach(fe) = &f.nodes[0] else { panic!() };
        assert_eq!(fe.body.len(), 1);
        let Node::If(_) = &fe.body[0] else { panic!("expected nested If") };
    }

    #[test]
    fn all_commands_iterator() {
        let src = "project(foo)\nif(WIN32)\n  set(X 1)\nendif()\nadd_executable(bar baz.c)";
        let f = p(src);
        let cmds: Vec<&str> = f.all_commands().map(|c| c.name.as_str()).collect();
        assert_eq!(cmds, vec!["project", "set", "add_executable"]);
    }

    #[test]
    fn commands_named_top_level() {
        let f = p("add_executable(a x.c)\nadd_executable(b y.c)");
        let names: Vec<&str> = f.commands_named("add_executable")
            .map(|c| c.args[0].value.as_str())
            .collect();
        assert_eq!(names, vec!["a", "b"]);
    }

    // ── Real-world patterns ───────────────────────────────────────────────────

    #[test]
    fn hiredis_set_sources() {
        let f = p("SET(hiredis_sources alloc.c async.c hiredis.c net.c)");
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.name, "set");
        assert_eq!(c.arg_values(),
            vec!["hiredis_sources", "alloc.c", "async.c", "hiredis.c", "net.c"]);
    }

    #[test]
    fn project_with_version_and_quoted_lang() {
        let f = p(r#"project(hiredis LANGUAGES "C" VERSION "${VERSION}")"#);
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.arg_values()[0], "hiredis");
        assert_eq!(c.arg_values()[2], "C");
        assert_eq!(c.arg_values()[4], "${VERSION}");
    }

    #[test]
    fn target_include_dirs_multiline_generator_exprs() {
        let src = "target_include_directories(mytarget\n    PUBLIC\n    $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>\n)";
        let f = p(src);
        let Node::Command(c) = &f.nodes[0] else { panic!() };
        assert_eq!(c.arg_values()[0], "mytarget");
        assert_eq!(c.arg_values()[1], "PUBLIC");
        assert_eq!(c.arg_values()[2], "$<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/include>");
    }

    #[test]
    fn empty_file() {
        assert!(p("").nodes.is_empty());
    }

    #[test]
    fn only_whitespace() {
        assert!(p("   \n\t\n  ").nodes.is_empty());
    }
}
