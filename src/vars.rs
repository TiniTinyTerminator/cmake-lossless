//! Best-effort CMake variable tracker.
//!
//! Walks `set()` and `unset()` calls in document order and builds a
//! last-write-wins variable table. Variable references (`${X}`) in values are
//! **not** expanded — the stored value is the literal text from the source.
//!
//! This is intentionally simple. CMake is Turing-complete; a full evaluator
//! would need to handle `if`/`foreach` scoping, `PARENT_SCOPE`, `CACHE`
//! semantics, and generator expressions. This module handles the common case of
//! top-level `set(VAR literal_value)` which covers most version and path variables.

use std::collections::HashMap;

use crate::CMakeFile;

/// Build a variable table from `set()` and `unset()` calls in `file`.
///
/// Rules:
/// - `set(VAR val)` — records `VAR = "val"`
/// - `set(VAR v1 v2 v3)` — records `VAR = "v1;v2;v3"` (CMake list joining)
/// - `set(VAR)` — unsets `VAR`
/// - `unset(VAR)` — unsets `VAR` (CACHE variant is also handled)
/// - `set(VAR val CACHE ...)` — the type/docstring/FORCE keywords are stripped;
///   the value is recorded as if plain `set(VAR val)`
/// - `set(VAR val PARENT_SCOPE)` — `PARENT_SCOPE` is stripped; value is recorded
///
/// Only commands reachable by [`CMakeFile::all_commands`] are visited
/// (`Function`/`Macro` bodies are skipped).
pub fn collect(file: &CMakeFile) -> HashMap<String, String> {
    let mut vars: HashMap<String, String> = HashMap::new();
    for cmd in file.all_commands() {
        match cmd.name.as_str() {
            "set" => {
                let args = cmd.arg_values();
                let Some(&name) = args.first() else { continue };
                // set(VAR) with no value → unset
                if args.len() < 2 {
                    vars.remove(name);
                    continue;
                }
                let value = extract_set_value(&args[1..]);
                vars.insert(name.to_string(), value);
            }
            "unset" => {
                let args = cmd.arg_values();
                if let Some(&name) = args.first() {
                    vars.remove(name);
                }
            }
            "option" => {
                // option(VAR_NAME "description" [default_value])
                // args[0] = var name, args[1] = description, args[2] (optional) = default
                let args = cmd.arg_values();
                let Some(&name) = args.first() else { continue };
                // Only insert if not already defined (option() respects existing cache values).
                if !vars.contains_key(name) {
                    let default = args.get(2).copied().unwrap_or("");
                    vars.insert(name.to_string(), default.to_string());
                }
            }
            _ => {}
        }
    }
    vars
}

/// Strip trailing CMake `set()` keywords and return the joined value.
fn extract_set_value(args: &[&str]) -> String {
    // Keywords that can trail the value list in set(); strip them right-to-left.
    const KEYWORDS: &[&str] = &[
        "CACHE", "FORCE", "PARENT_SCOPE",
        "BOOL", "STRING", "FILEPATH", "PATH", "INTERNAL",
    ];

    let mut end = args.len();

    // Strip trailing FORCE
    if args.last() == Some(&"FORCE") { end -= 1; }
    // Strip PARENT_SCOPE
    if end > 0 && args[end - 1] == "PARENT_SCOPE" { end -= 1; }
    // Strip CACHE <type> <docstring> pattern: last three args are <docstring> <type> CACHE
    if end >= 3 && args[end - 3] == "CACHE" {
        let _type = args[end - 2];
        if KEYWORDS.contains(&_type) || !_type.starts_with("${") {
            end -= 3; // drop CACHE <type> <docstring>
        }
    }

    args[..end].join(";")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    #[test]
    fn plain_set() {
        let f = parse("set(MY_VAR hello)").unwrap();
        let vars = collect(&f);
        assert_eq!(vars.get("MY_VAR").map(String::as_str), Some("hello"));
    }

    #[test]
    fn set_list_joins_with_semicolon() {
        let f = parse("set(SRCS a.cpp b.cpp c.cpp)").unwrap();
        let vars = collect(&f);
        assert_eq!(vars["SRCS"], "a.cpp;b.cpp;c.cpp");
    }

    #[test]
    fn set_no_value_unsets() {
        let f = parse("set(X 1)\nset(X)").unwrap();
        let vars = collect(&f);
        assert!(!vars.contains_key("X"));
    }

    #[test]
    fn unset_removes() {
        let f = parse("set(X 42)\nunset(X)").unwrap();
        let vars = collect(&f);
        assert!(!vars.contains_key("X"));
    }

    #[test]
    fn set_cache_strips_keywords() {
        let f = parse(r#"set(VERSION "1.2.3" CACHE STRING "Project version")"#).unwrap();
        let vars = collect(&f);
        assert_eq!(vars.get("VERSION").map(String::as_str), Some("1.2.3"));
    }

    #[test]
    fn set_parent_scope_strips_keyword() {
        let f = parse("set(X foo PARENT_SCOPE)").unwrap();
        let vars = collect(&f);
        assert_eq!(vars["X"], "foo");
    }

    #[test]
    fn last_write_wins() {
        let f = parse("set(X 1)\nset(X 2)\nset(X 3)").unwrap();
        let vars = collect(&f);
        assert_eq!(vars["X"], "3");
    }

    #[test]
    fn variable_ref_preserved_verbatim() {
        let f = parse("set(OUT ${CMAKE_BINARY_DIR}/foo)").unwrap();
        let vars = collect(&f);
        assert_eq!(vars["OUT"], "${CMAKE_BINARY_DIR}/foo");
    }

    #[test]
    fn option_with_default_records_value() {
        let f = parse(r#"option(ENABLE_TESTS "Build tests" ON)"#).unwrap();
        let vars = collect(&f);
        assert_eq!(vars.get("ENABLE_TESTS").map(String::as_str), Some("ON"));
    }

    #[test]
    fn option_without_default_records_empty_string() {
        let f = parse(r#"option(MY_FLAG "A flag")"#).unwrap();
        let vars = collect(&f);
        assert_eq!(vars.get("MY_FLAG").map(String::as_str), Some(""));
    }

    #[test]
    fn option_does_not_override_existing_set() {
        let f = parse("set(ENABLE_TESTS OFF)\noption(ENABLE_TESTS \"doc\" ON)").unwrap();
        let vars = collect(&f);
        // set() ran first, option() must not overwrite it
        assert_eq!(vars.get("ENABLE_TESTS").map(String::as_str), Some("OFF"));
    }
}
