//! Lossless CMake parser, derived from the tree-sitter-cmake grammar.
//!
//! The AST mirrors the grammar's block structure exactly:
//! `if/endif`, `foreach/endforeach`, `while/endwhile`,
//! `function/endfunction`, `macro/endmacro`, and `block/endblock` are
//! represented as proper block nodes containing a `Vec<Node>` body.
//! All other commands are [`CommandInvocation`] leaf nodes.
//!
//! # Argument types (from the grammar)
//!
//! | Kind      | Grammar rule       | Example              |
//! |-----------|-------------------|----------------------|
//! | Bracket   | `bracket_argument` | `[[raw string]]`     |
//! | Quoted    | `quoted_argument`  | `"hello ${WORLD}"`   |
//! | Unquoted  | `unquoted_argument`| `src/main.cpp`       |
//!
//! Nested `(…)` argument groups ([`_paren_argument`] in the grammar) are
//! **flattened** into the surrounding argument list.
//!
//! Variable references (`${V}`, `$ENV{V}`, `$CACHE{V}`) are preserved
//! verbatim in [`Arg::value`] — this parser does not evaluate them.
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
    Then    { condition: &'a [Arg], body: &'a [Node] },
    /// An `elseif(condition)` branch.
    ElseIf  { condition: &'a [Arg], body: &'a [Node] },
    /// The `else()` branch.
    Else    {                        body: &'a [Node] },
}

impl IfBlock {
    /// Iterate over all branches in source order: `then`, zero or more `elseif`, optional `else`.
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
    /// Variable references (`${V}`, `$ENV{V}`, `$CACHE{V}`) are preserved verbatim.
    pub value: String,
    /// Original source text including delimiters.
    pub raw: String,
}

impl Arg {
    /// Split this argument's value on `;`, as CMake does when expanding list variables.
    ///
    /// `\;` in the original source is decoded to a literal `;` during parsing and
    /// will be treated as a list separator here. Filter empty strings to handle
    /// leading/trailing/double semicolons that CMake ignores.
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
    Parser::new(src).parse_file()
}

// ── Helpers on CMakeFile ──────────────────────────────────────────────────────

impl CMakeFile {
    /// Iterate over all [`CommandInvocation`] nodes in the file, recursing into
    /// block bodies. Block-opening/closing commands themselves are not yielded —
    /// their data lives in the block node's fields.
    pub fn all_commands(&self) -> impl Iterator<Item = &CommandInvocation> {
        AllCommands::new(&self.nodes)
    }

    /// Iterate over top-level nodes with the given command name (case-insensitive).
    /// Only searches the top level; use [`CMakeFile::all_commands_named`] for a deep search.
    pub fn commands_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a CommandInvocation> {
        let lower = name.to_lowercase();
        self.nodes.iter().filter_map(move |n| {
            if let Node::Command(c) = n {
                if c.name == lower { return Some(c); }
            }
            None
        })
    }

    /// Iterate over **all** [`CommandInvocation`] nodes with the given name,
    /// recursing into block bodies (case-insensitive). Skips `Function`/`Macro` bodies.
    pub fn all_commands_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a CommandInvocation> {
        let lower = name.to_lowercase();
        self.all_commands().filter(move |c| c.name == lower)
    }
}

/// Depth-first iterator over all [`CommandInvocation`] nodes in a node slice,
/// recursing into block bodies.
///
/// `Function` and `Macro` bodies are skipped — they are template definitions,
/// not executable code. All other block types (`If`, `Foreach`, `While`, `Block`)
/// are descended into.
///
/// Obtain via [`CMakeFile::all_commands`] or construct directly with [`AllCommands::new`]
/// to iterate over an arbitrary `&[Node]` (e.g. a block body).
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
                            // Push else, then elseif branches (reversed), then then_body
                            if let Some(e) = &b.else_nodes {
                                self.stack.push(e.iter());
                            }
                            for (_, ei_body) in b.elseif_branches.iter().rev() {
                                self.stack.push(ei_body.iter());
                            }
                            &b.then_nodes
                        }
                        Node::Foreach(b) => &b.body,
                        Node::While(b) => &b.body,
                        Node::Function(_) | Node::Macro(_) => { continue; }
                        Node::Block(b) => &b.body,
                    };
                    self.stack.push(body.iter());
                }
            }
        }
    }
}

// ── Parser ────────────────────────────────────────────────────────────────────

struct Parser<'a> {
    src: &'a [u8],
    pos: usize,
    line: usize,
    col: usize,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self { src: src.as_bytes(), pos: 0, line: 1, col: 1 }
    }

    // ── Primitives ────────────────────────────────────────────────────────────

    fn peek(&self) -> Option<u8> { self.src.get(self.pos).copied() }

    #[allow(dead_code)]
    fn peek2(&self) -> Option<u8> { self.src.get(self.pos + 1).copied() }

    fn at_end(&self) -> bool { self.pos >= self.src.len() }

    fn advance(&mut self) -> Option<u8> {
        let b = self.src.get(self.pos).copied()?;
        self.pos += 1;
        if b == b'\n' { self.line += 1; self.col = 1; } else { self.col += 1; }
        Some(b)
    }

    fn expect(&mut self, ch: u8) -> Result<(), ParseError> {
        match self.peek() {
            Some(b) if b == ch => { self.advance(); Ok(()) }
            other => Err(self.err(format!(
                "expected {:?} but found {}",
                ch as char,
                other.map(|b| format!("{:?}", b as char)).unwrap_or_else(|| "EOF".into()),
            ))),
        }
    }

    fn err(&self, msg: impl Into<String>) -> ParseError {
        ParseError { message: msg.into(), line: self.line, column: self.col }
    }

    fn slice(&self, start: usize, end: usize) -> &str {
        std::str::from_utf8(&self.src[start..end]).unwrap_or("")
    }

    // ── Whitespace / comment skipping ─────────────────────────────────────────

    /// Skip spaces and tabs only (no newlines).
    fn skip_hspace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t')) { self.advance(); }
    }

    /// Skip all separation: spaces, tabs, newlines, and comments.
    fn skip_sep(&mut self) {
        loop {
            match self.peek() {
                Some(b' ' | b'\t' | b'\n' | b'\r') => { self.advance(); }
                Some(b'#') => self.skip_comment(),
                _ => break,
            }
        }
    }

    fn skip_comment(&mut self) {
        debug_assert_eq!(self.peek(), Some(b'#'));
        self.advance(); // '#'
        if self.peek() == Some(b'[') {
            if let Some(level) = self.probe_bracket_open() {
                self.consume_bracket_open();
                self.skip_bracket_body(level);
                return;
            }
        }
        while !matches!(self.peek(), None | Some(b'\n')) { self.advance(); }
    }

    // ── Bracket open/close ────────────────────────────────────────────────────

    fn probe_bracket_open(&self) -> Option<usize> {
        let mut i = self.pos;
        if self.src.get(i).copied() != Some(b'[') { return None; }
        i += 1;
        let level_start = i;
        while self.src.get(i).copied() == Some(b'=') { i += 1; }
        let level = i - level_start;
        if self.src.get(i).copied() == Some(b'[') { Some(level) } else { None }
    }

    fn consume_bracket_open(&mut self) -> usize {
        self.advance(); // '['
        let mut level = 0;
        while self.peek() == Some(b'=') { self.advance(); level += 1; }
        self.advance(); // second '['
        level
    }

    fn skip_bracket_body(&mut self, level: usize) {
        loop {
            match self.peek() {
                None => break,
                Some(b']') => {
                    self.advance();
                    let mut cnt = 0;
                    while self.peek() == Some(b'=') && cnt < level { self.advance(); cnt += 1; }
                    if cnt == level && self.peek() == Some(b']') { self.advance(); break; }
                }
                _ => { self.advance(); }
            }
        }
    }

    // ── Argument parsers ──────────────────────────────────────────────────────

    /// `[=*[content]=*]` — content is preserved verbatim.
    fn parse_bracket_arg(&mut self) -> Result<Arg, ParseError> {
        let start = self.pos;
        let level = self.consume_bracket_open();

        // Strip the optional leading newline (CMake grammar rule).
        if self.peek() == Some(b'\n') { self.advance(); }
        else if self.peek() == Some(b'\r') {
            self.advance();
            if self.peek() == Some(b'\n') { self.advance(); }
        }

        let value_start = self.pos;
        loop {
            match self.peek() {
                None => return Err(self.err(format!("unterminated bracket argument [{}[", "=".repeat(level)))),
                Some(b']') => {
                    let close_start = self.pos;
                    self.advance();
                    let mut cnt = 0;
                    while self.peek() == Some(b'=') && cnt < level { self.advance(); cnt += 1; }
                    if cnt == level && self.peek() == Some(b']') {
                        self.advance();
                        let value = self.slice(value_start, close_start).to_string();
                        let raw   = self.slice(start, self.pos).to_string();
                        return Ok(Arg { kind: ArgKind::Bracket, value, raw });
                    }
                }
                _ => { self.advance(); }
            }
        }
    }

    /// `"…"` — escape sequences are decoded; variable refs preserved verbatim.
    ///
    /// Grammar: `quoted_element := variable_ref | _quoted_text | escape_sequence`
    /// `_quoted_text := /[^\\"]/+`  (any char except backslash and quote)
    fn parse_quoted_arg(&mut self) -> Result<Arg, ParseError> {
        let start = self.pos;
        self.expect(b'"')?;
        let mut value = String::new();

        loop {
            match self.peek() {
                None => return Err(self.err("unterminated quoted argument")),
                Some(b'"')  => { self.advance(); break; }
                Some(b'\\') => {
                    self.advance();
                    match self.peek() {
                        None           => return Err(self.err("unexpected EOF in escape sequence")),
                        // Quoted continuation: backslash + newline → nothing
                        Some(b'\n')    => { self.advance(); }
                        Some(b'\r')    => { self.advance(); if self.peek() == Some(b'\n') { self.advance(); } }
                        Some(b't')     => { self.advance(); value.push('\t'); }
                        Some(b'r')     => { self.advance(); value.push('\r'); }
                        Some(b'n')     => { self.advance(); value.push('\n'); }
                        Some(b';')     => { self.advance(); value.push(';'); }
                        Some(b)        => { self.advance(); value.push(b as char); }
                    }
                }
                Some(b) => { self.advance(); value.push(b as char); }
            }
        }
        let raw = self.slice(start, self.pos).to_string();
        Ok(Arg { kind: ArgKind::Quoted, value, raw })
    }

    /// Unquoted argument — terminates at whitespace, `(`, `)`, `#`, `"`.
    ///
    /// Grammar: `unquoted_argument := (variable_ref | _unquoted_text | escape_sequence)+`
    /// `_unquoted_text := /[^()#"\\]/+`
    fn parse_unquoted_arg(&mut self) -> Result<Arg, ParseError> {
        let start = self.pos;
        let mut value = String::new();

        loop {
            match self.peek() {
                // Grammar: terminating characters for unquoted_argument
                None | Some(b' ' | b'\t' | b'\n' | b'\r' | b'(' | b')' | b'"' | b'#') => break,
                Some(b'\\') => {
                    self.advance();
                    match self.peek() {
                        None           => return Err(self.err("unexpected EOF in escape")),
                        Some(b'\n')    => { self.advance(); }
                        Some(b'\r')    => { self.advance(); if self.peek() == Some(b'\n') { self.advance(); } }
                        Some(b't')     => { self.advance(); value.push('\t'); }
                        Some(b'r')     => { self.advance(); value.push('\r'); }
                        Some(b'n')     => { self.advance(); value.push('\n'); }
                        Some(b';')     => { self.advance(); value.push(';'); }
                        Some(b)        => { self.advance(); value.push(b as char); }
                    }
                }
                Some(b) => { self.advance(); value.push(b as char); }
            }
        }
        let raw = self.slice(start, self.pos).to_string();
        Ok(Arg { kind: ArgKind::Unquoted, value, raw })
    }

    /// Parse the argument list inside `(…)`, flattening nested `(…)` groups.
    ///
    /// Grammar:
    /// ```text
    /// arguments           := argument? separated_arguments*
    /// separated_arguments := separation+ argument?
    ///                      | separation* '(' arguments ')'
    /// ```
    /// Nested `(…)` groups are flattened: args inside are appended in order.
    fn parse_args(&mut self) -> Result<Vec<Arg>, ParseError> {
        let mut args = Vec::new();
        loop {
            self.skip_sep();
            match self.peek() {
                None => break,
                Some(b')') => { self.advance(); break; }
                Some(b'(') => {
                    // Nested paren group — recurse and flatten (grammar: _paren_argument)
                    self.advance();
                    args.extend(self.parse_args()?);
                }
                Some(b'[') if self.probe_bracket_open().is_some() => {
                    args.push(self.parse_bracket_arg()?);
                }
                Some(b'"') => {
                    args.push(self.parse_quoted_arg()?);
                }
                _ => {
                    let arg = self.parse_unquoted_arg()?;
                    if !arg.value.is_empty() { args.push(arg); }
                }
            }
        }
        Ok(args)
    }

    // ── Command name peek (without advancing) ─────────────────────────────────

    /// Peek at the identifier that would be the next command name.
    /// Returns `None` if there is no identifier next (e.g. only whitespace/EOF).
    fn peek_command_name(&self) -> Option<String> {
        let mut i = self.pos;
        // Skip whitespace and comments (rough inline skip — doesn't need to be exact)
        while i < self.src.len() && matches!(self.src[i], b' ' | b'\t' | b'\n' | b'\r') {
            i += 1;
        }
        // Skip a line comment if present
        if self.src.get(i).copied() == Some(b'#') {
            while i < self.src.len() && self.src[i] != b'\n' { i += 1; }
            // After comment, recurse (but just advance past it for the peek)
            while i < self.src.len() && matches!(self.src[i], b' ' | b'\t' | b'\n' | b'\r') {
                i += 1;
            }
        }
        // Grammar: identifier = /[A-Za-z_][A-Za-z0-9_]*/
        let start = i;
        if !matches!(self.src.get(i).copied(), Some(b) if b.is_ascii_alphabetic() || b == b'_') {
            return None;
        }
        while matches!(self.src.get(i).copied(), Some(b) if b.is_ascii_alphanumeric() || b == b'_') {
            i += 1;
        }
        if i == start { return None; }
        Some(std::str::from_utf8(&self.src[start..i]).unwrap_or("").to_lowercase())
    }

    // ── Command invocation ────────────────────────────────────────────────────

    /// Parse `identifier whitespace* '(' args ')'`.
    fn parse_command(&mut self) -> Result<CommandInvocation, ParseError> {
        let cmd_line = self.line;
        let name_start = self.pos;

        // Grammar: identifier = /[A-Za-z_][A-Za-z0-9_]*/
        match self.peek() {
            Some(b) if b.is_ascii_alphabetic() || b == b'_' => {}
            other => return Err(self.err(format!(
                "expected command name, found {}",
                other.map(|b| format!("{:?}", b as char)).unwrap_or_else(|| "EOF".into()),
            ))),
        }
        while matches!(self.peek(), Some(b) if b.is_ascii_alphanumeric() || b == b'_') {
            self.advance();
        }
        let name_raw = self.slice(name_start, self.pos).to_string();
        let name = name_raw.to_lowercase();

        self.skip_hspace(); // grammar: `repeat(/[\t ]/)`
        self.expect(b'(')?;
        let args = self.parse_args()?;

        Ok(CommandInvocation { name, name_raw, args, line: cmd_line })
    }

    // ── Block parsers ─────────────────────────────────────────────────────────

    /// Parse a body, stopping (without consuming) when the next command name is
    /// one of `stop_at`. Handles nested blocks recursively.
    fn parse_body(&mut self, stop_at: &[&str]) -> Result<Vec<Node>, ParseError> {
        let mut nodes = Vec::new();
        loop {
            self.skip_sep();
            if self.at_end() { break; }
            match self.peek_command_name().as_deref() {
                Some(name) if stop_at.contains(&name) => break,
                None => break,
                _ => {}
            }
            nodes.push(self.parse_node()?);
        }
        Ok(nodes)
    }

    /// Parse a single node (command or block).
    fn parse_node(&mut self) -> Result<Node, ParseError> {
        self.skip_sep();
        let name = self.peek_command_name()
            .ok_or_else(|| self.err("expected command"))?;

        match name.as_str() {
            "if"       => Ok(Node::If(self.parse_if()?)),
            "foreach"  => Ok(Node::Foreach(self.parse_foreach()?)),
            "while"    => Ok(Node::While(self.parse_while()?)),
            "function" => Ok(Node::Function(self.parse_function()?)),
            "macro"    => Ok(Node::Macro(self.parse_macro()?)),
            "block"    => Ok(Node::Block(self.parse_block()?)),
            _          => Ok(Node::Command(self.parse_command()?)),
        }
    }

    fn parse_if(&mut self) -> Result<IfBlock, ParseError> {
        let cmd = self.parse_command()?; // if(…)
        let line = cmd.line;
        let condition = cmd.args;

        let then_nodes = self.parse_body(&["elseif", "else", "endif"])?;

        let mut elseif_branches = Vec::new();
        loop {
            self.skip_sep();
            if !matches!(self.peek_command_name().as_deref(), Some("elseif")) { break; }
            let ei = self.parse_command()?;
            let ei_body = self.parse_body(&["elseif", "else", "endif"])?;
            elseif_branches.push((ei.args, ei_body));
        }

        let else_nodes = if matches!(self.peek_command_name().as_deref(), Some("else")) {
            self.parse_command()?; // else()
            Some(self.parse_body(&["endif"])?)
        } else {
            None
        };

        self.skip_sep();
        // Consume endif(…) — tolerate missing endif at EOF
        if matches!(self.peek_command_name().as_deref(), Some("endif")) {
            self.parse_command()?;
        }

        Ok(IfBlock { condition, then_nodes, elseif_branches, else_nodes, line })
    }

    fn parse_foreach(&mut self) -> Result<ForeachBlock, ParseError> {
        let cmd = self.parse_command()?;
        let line = cmd.line;
        let body = self.parse_body(&["endforeach"])?;
        self.skip_sep();
        if matches!(self.peek_command_name().as_deref(), Some("endforeach")) {
            self.parse_command()?;
        }
        Ok(ForeachBlock { args: cmd.args, body, line })
    }

    fn parse_while(&mut self) -> Result<WhileBlock, ParseError> {
        let cmd = self.parse_command()?;
        let line = cmd.line;
        let body = self.parse_body(&["endwhile"])?;
        self.skip_sep();
        if matches!(self.peek_command_name().as_deref(), Some("endwhile")) {
            self.parse_command()?;
        }
        Ok(WhileBlock { condition: cmd.args, body, line })
    }

    fn parse_function(&mut self) -> Result<FunctionDef, ParseError> {
        let cmd = self.parse_command()?;
        let line = cmd.line;
        let body = self.parse_body(&["endfunction"])?;
        self.skip_sep();
        if matches!(self.peek_command_name().as_deref(), Some("endfunction")) {
            self.parse_command()?;
        }
        Ok(FunctionDef { args: cmd.args, body, line })
    }

    fn parse_macro(&mut self) -> Result<MacroDef, ParseError> {
        let cmd = self.parse_command()?;
        let line = cmd.line;
        let body = self.parse_body(&["endmacro"])?;
        self.skip_sep();
        if matches!(self.peek_command_name().as_deref(), Some("endmacro")) {
            self.parse_command()?;
        }
        Ok(MacroDef { args: cmd.args, body, line })
    }

    fn parse_block(&mut self) -> Result<BlockDef, ParseError> {
        let cmd = self.parse_command()?;
        let line = cmd.line;
        let body = self.parse_body(&["endblock"])?;
        self.skip_sep();
        if matches!(self.peek_command_name().as_deref(), Some("endblock")) {
            self.parse_command()?;
        }
        Ok(BlockDef { args: cmd.args, body, line })
    }

    // ── File ──────────────────────────────────────────────────────────────────

    fn parse_file(&mut self) -> Result<CMakeFile, ParseError> {
        let mut nodes = Vec::new();
        loop {
            self.skip_sep();
            if self.at_end() { break; }
            nodes.push(self.parse_node()?);
        }
        Ok(CMakeFile { nodes })
    }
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
    fn line_comment_ignored() {
        let f = p("project(foo) # comment\nadd_executable(bar baz.c)");
        assert_eq!(f.nodes.len(), 2);
    }

    #[test]
    fn bracket_comment_ignored() {
        let f = p("#[[ this whole\nblock is a comment ]]\nproject(foo)");
        assert_eq!(f.nodes.len(), 1);
    }

    #[test]
    fn inline_comment_in_args() {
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
        let f = p("if(A AND (B OR C))");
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
    fn only_comments() {
        assert!(p("# comment\n#[[ bracket ]]\n").nodes.is_empty());
    }
}
