//! Static evaluation of CMake `if()` conditions.
//!
//! CMake is Turing-complete, so full evaluation is impossible without running it.
//! This module evaluates the subset of conditions that have a **statically
//! determinable** result:
//!
//! - Boolean constants: `TRUE`, `YES`, `ON`, `1` → true; `FALSE`, `NO`, `OFF`,
//!   `0`, `""`, `NOTFOUND`, `*-NOTFOUND` → false.
//! - String comparisons: `a STREQUAL b`, `a MATCHES re` (literal strings only).
//! - `DEFINED VAR` — looks up `VAR` in a provided variable table.
//! - Logical operators: `NOT expr`, `expr AND expr`, `expr OR expr`.
//!
//! Everything else — variable references (`${X}`), `EXISTS`, `IS_DIRECTORY`,
//! `VERSION_GREATER`, comparisons involving variable refs, etc. — returns `None`.
//!
//! A separate helper [`platform_condition`] maps common platform predicates
//! (`WIN32`, `UNIX`, `APPLE`, …) to freight OS names without evaluating them as
//! booleans.

use std::collections::HashMap;

use crate::Arg;

// ── Public API ────────────────────────────────────────────────────────────────

/// Evaluate an `if()` condition.
///
/// Returns `Some(true)` / `Some(false)` when the result is statically
/// determinable; `None` when it depends on runtime state.
///
/// `vars` is a variable table from [`crate::vars::collect`]. Pass an empty map
/// when variable lookup is not needed.
pub fn eval_condition(args: &[Arg], vars: &HashMap<String, String>) -> Option<bool> {
    let tokens: Vec<&str> = args.iter().map(|a| a.value.as_str()).collect();
    eval_tokens(&tokens, vars)
}

/// If `args` is a simple platform predicate, return the corresponding freight OS
/// name (e.g. `"windows"`, `"macos"`, `"linux"`, `"unix"`, `"android"`).
/// Returns `None` for compound conditions or unknown predicates.
///
/// This does **not** evaluate the condition as a boolean — use [`eval_condition`]
/// for that. It maps the semantic meaning to a freight platform name.
pub fn platform_condition(args: &[Arg]) -> Option<&'static str> {
    let tokens: Vec<&str> = args.iter().map(|a| a.value.as_str()).collect();
    match tokens.as_slice() {
        ["WIN32"] | ["WINDOWS"] | ["MSVC"]                 => Some("windows"),
        ["APPLE"] | ["MACOS"] | ["CMAKE_SYSTEM_NAME", "STREQUAL", "Darwin"]  => Some("macos"),
        ["ANDROID"]                                        => Some("android"),
        ["IOS"]                                            => Some("ios"),
        ["CMAKE_SYSTEM_NAME", "STREQUAL", "Linux"]         => Some("linux"),
        ["CMAKE_SYSTEM_NAME", "STREQUAL", "Windows"]       => Some("windows"),
        ["CMAKE_SYSTEM_NAME", "STREQUAL", "Android"]       => Some("android"),
        // UNIX covers Linux + macOS + BSD; we leave this as "unix" so callers
        // can decide how to expand it.
        ["UNIX"]                                           => Some("unix"),
        _ => None,
    }
}

// ── Internal tokenized evaluator ──────────────────────────────────────────────

fn eval_tokens(tokens: &[&str], vars: &HashMap<String, String>) -> Option<bool> {
    // Recursive-descent on a flat token list.
    // Grammar (simplified, left-recursive removed):
    //   expr  := or_expr
    //   or_expr  := and_expr ( OR and_expr )*
    //   and_expr := not_expr ( AND not_expr )*
    //   not_expr := NOT not_expr | atom
    //   atom     := DEFINED VAR | STREQUAL-expr | constant | '(' expr ')'

    let (result, rest) = parse_or(tokens, vars)?;
    if rest.is_empty() { Some(result) } else { None }
}

fn parse_or<'t>(tokens: &'t [&str], vars: &HashMap<String, String>) -> Option<(bool, &'t [&'t str])> {
    let (mut val, mut rest) = parse_and(tokens, vars)?;
    while rest.first() == Some(&"OR") {
        let (rhs, tail) = parse_and(&rest[1..], vars)?;
        val = val || rhs;
        rest = tail;
    }
    Some((val, rest))
}

fn parse_and<'t>(tokens: &'t [&str], vars: &HashMap<String, String>) -> Option<(bool, &'t [&'t str])> {
    let (mut val, mut rest) = parse_not(tokens, vars)?;
    while rest.first() == Some(&"AND") {
        let (rhs, tail) = parse_not(&rest[1..], vars)?;
        val = val && rhs;
        rest = tail;
    }
    Some((val, rest))
}

fn parse_not<'t>(tokens: &'t [&str], vars: &HashMap<String, String>) -> Option<(bool, &'t [&'t str])> {
    if tokens.first() == Some(&"NOT") {
        let (val, rest) = parse_not(&tokens[1..], vars)?;
        return Some((!val, rest));
    }
    parse_atom(tokens, vars)
}

fn parse_atom<'t>(tokens: &'t [&str], vars: &HashMap<String, String>) -> Option<(bool, &'t [&'t str])> {
    match tokens {
        [] => None,

        // DEFINED <var>
        ["DEFINED", var, rest @ ..] => {
            Some((vars.contains_key(*var), rest))
        }

        // <a> STREQUAL <b>
        [a, "STREQUAL", b, rest @ ..] if !is_operator(a) => {
            let lhs = resolve(a, vars);
            let rhs = resolve(b, vars);
            match (lhs, rhs) {
                (Some(l), Some(r)) => Some((l == r, rest)),
                _ => None,
            }
        }

        // <a> MATCHES <re> — only evaluate when both sides are literal
        [a, "MATCHES", _re, rest @ ..] if !is_operator(a) => {
            // We don't want to pull in a regex crate; return None for now.
            let _ = rest;
            None
        }

        // Parenthesised sub-expression — find the matching ')' and recurse.
        // CMake flattens nested parens in arg parsing, so we won't usually see
        // them here, but handle the case for completeness.
        ["(", rest @ ..] => {
            // Find matching ')'
            let mut depth = 1usize;
            let mut end = 0;
            for (i, &tok) in rest.iter().enumerate() {
                match tok {
                    "(" => depth += 1,
                    ")" => {
                        depth -= 1;
                        if depth == 0 { end = i; break; }
                    }
                    _ => {}
                }
            }
            if depth != 0 { return None; }
            let inner = &rest[..end];
            let after = &rest[end + 1..];
            let (val, leftover) = parse_or(inner, vars)?;
            if leftover.is_empty() { Some((val, after)) } else { None }
        }

        // Boolean constants / single token
        [tok, rest @ ..] => {
            Some((eval_constant(tok)?, rest))
        }
    }
}

fn is_operator(s: &str) -> bool {
    matches!(s, "NOT" | "AND" | "OR" | "STREQUAL" | "MATCHES"
        | "EQUAL" | "LESS" | "GREATER" | "LESS_EQUAL" | "GREATER_EQUAL"
        | "DEFINED" | "EXISTS" | "IS_DIRECTORY" | "IN_LIST")
}

/// Resolve a token: if it looks like a variable ref, look it up; otherwise
/// return the literal string.
fn resolve<'a>(tok: &'a str, vars: &'a HashMap<String, String>) -> Option<&'a str> {
    if tok.starts_with("${") && tok.ends_with('}') {
        let name = &tok[2..tok.len() - 1];
        vars.get(name).map(String::as_str)
    } else {
        Some(tok)
    }
}

/// Evaluate a single CMake boolean constant token.
/// Returns `None` for tokens that are not constants (variable refs, etc.).
fn eval_constant(tok: &str) -> Option<bool> {
    match tok.to_ascii_uppercase().as_str() {
        "TRUE" | "YES" | "ON"  => Some(true),
        "FALSE" | "NO" | "OFF" => Some(false),
        // Numeric: non-zero is true
        _ if tok.parse::<i64>().is_ok() => Some(tok.parse::<i64>().unwrap() != 0),
        // Empty string is false
        "" => Some(false),
        // *-NOTFOUND and bare NOTFOUND are false
        s if s == "NOTFOUND" || s.ends_with("-NOTFOUND") => Some(false),
        // Anything else (variable ref, platform var, path, …) is unknown
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    fn eval(src: &str) -> Option<bool> {
        let f = parse(&format!("if({src})\nendif()")).unwrap();
        let crate::Node::If(ib) = &f.nodes[0] else { panic!() };
        eval_condition(&ib.condition, &HashMap::new())
    }

    fn eval_with(src: &str, vars: &[(&str, &str)]) -> Option<bool> {
        let f = parse(&format!("if({src})\nendif()")).unwrap();
        let crate::Node::If(ib) = &f.nodes[0] else { panic!() };
        let map: HashMap<String, String> =
            vars.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        eval_condition(&ib.condition, &map)
    }

    #[test] fn constant_true()  { assert_eq!(eval("TRUE"),  Some(true)); }
    #[test] fn constant_yes()   { assert_eq!(eval("YES"),   Some(true)); }
    #[test] fn constant_on()    { assert_eq!(eval("ON"),    Some(true)); }
    #[test] fn constant_1()     { assert_eq!(eval("1"),     Some(true)); }
    #[test] fn constant_false() { assert_eq!(eval("FALSE"), Some(false)); }
    #[test] fn constant_no()    { assert_eq!(eval("NO"),    Some(false)); }
    #[test] fn constant_off()   { assert_eq!(eval("OFF"),   Some(false)); }
    #[test] fn constant_0()     { assert_eq!(eval("0"),     Some(false)); }
    #[test] fn constant_empty() { assert_eq!(eval(r#""""#), Some(false)); }
    #[test] fn notfound()       { assert_eq!(eval("NOTFOUND"),       Some(false)); }
    #[test] fn dash_notfound()  { assert_eq!(eval("Foo-NOTFOUND"),   Some(false)); }

    #[test] fn not_true()  { assert_eq!(eval("NOT TRUE"),  Some(false)); }
    #[test] fn not_false() { assert_eq!(eval("NOT FALSE"), Some(true)); }
    #[test] fn not_not()   { assert_eq!(eval("NOT NOT TRUE"), Some(true)); }

    #[test] fn and_tt() { assert_eq!(eval("TRUE AND TRUE"),   Some(true)); }
    #[test] fn and_tf() { assert_eq!(eval("TRUE AND FALSE"),  Some(false)); }
    #[test] fn or_ff()  { assert_eq!(eval("FALSE OR FALSE"),  Some(false)); }
    #[test] fn or_tf()  { assert_eq!(eval("TRUE OR FALSE"),   Some(true)); }

    #[test]
    fn strequal_literals() {
        assert_eq!(eval(r#""hello" STREQUAL "hello""#), Some(true));
        assert_eq!(eval(r#""hello" STREQUAL "world""#), Some(false));
    }

    #[test]
    fn defined_present() {
        assert_eq!(eval_with("DEFINED MY_VAR", &[("MY_VAR", "1")]), Some(true));
    }

    #[test]
    fn defined_absent() {
        assert_eq!(eval_with("DEFINED MY_VAR", &[]), Some(false));
    }

    #[test]
    fn dynamic_var_ref_is_unknown() {
        assert_eq!(eval("${SOME_VAR}"), None);
    }

    #[test]
    fn platform_pred_is_unknown_to_eval() {
        // WIN32 is not a boolean constant — the evaluator correctly returns None.
        assert_eq!(eval("WIN32"), None);
    }

    #[test]
    fn platform_condition_win32() {
        let f = parse("if(WIN32)\nendif()").unwrap();
        let crate::Node::If(ib) = &f.nodes[0] else { panic!() };
        assert_eq!(platform_condition(&ib.condition), Some("windows"));
    }

    #[test]
    fn platform_condition_apple() {
        let f = parse("if(APPLE)\nendif()").unwrap();
        let crate::Node::If(ib) = &f.nodes[0] else { panic!() };
        assert_eq!(platform_condition(&ib.condition), Some("macos"));
    }

    #[test]
    fn platform_condition_unix() {
        let f = parse("if(UNIX)\nendif()").unwrap();
        let crate::Node::If(ib) = &f.nodes[0] else { panic!() };
        assert_eq!(platform_condition(&ib.condition), Some("unix"));
    }

    #[test]
    fn platform_condition_compound_is_none() {
        let f = parse("if(WIN32 AND NOT MSVC)\nendif()").unwrap();
        let crate::Node::If(ib) = &f.nodes[0] else { panic!() };
        assert_eq!(platform_condition(&ib.condition), None);
    }

    #[test]
    fn complex_and_or() {
        assert_eq!(eval("TRUE AND FALSE OR TRUE"), Some(true));
        assert_eq!(eval("NOT FALSE AND NOT FALSE"), Some(true));
    }
}
