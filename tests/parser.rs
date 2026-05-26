use cmake_lossless::{parse, ArgKind, Branch, Node, ParseError, AllCommands};

// ── Helpers ───────────────────────────────────────────────────────────────────

fn ok(src: &str) -> cmake_lossless::CMakeFile {
    parse(src).unwrap_or_else(|e| panic!("unexpected parse error: {e}"))
}

fn err(src: &str) -> ParseError {
    parse(src).expect_err("expected parse error but parse succeeded")
}

fn cmd_args<'a>(file: &'a cmake_lossless::CMakeFile, idx: usize) -> Vec<&'a str> {
    match &file.nodes[idx] {
        Node::Command(c) => c.arg_values(),
        other => panic!("node {idx} is not a Command: {other:?}"),
    }
}

// ── Error cases ───────────────────────────────────────────────────────────────

#[test]
fn err_unterminated_quoted_arg() {
    let e = err(r#"set(X "unclosed)"#);
    assert!(!e.message.is_empty(), "expected non-empty error message");
}

#[test]
fn err_unterminated_bracket_arg() {
    let e = err("set(X [[not closed)");
    assert!(!e.message.is_empty(), "expected non-empty error message");
}

#[test]
fn err_missing_open_paren() {
    let e = err("set X Y Z)");
    assert!(!e.message.is_empty());
}

#[test]
fn err_unexpected_eof_in_escape() {
    let e = err("set(X \\");
    assert!(!e.message.is_empty(), "expected non-empty error message");
}

// ── Line endings ──────────────────────────────────────────────────────────────

#[test]
fn crlf_line_endings() {
    let src = "project(foo)\r\nadd_executable(bar baz.c)\r\n";
    let f = ok(src);
    assert_eq!(f.nodes.len(), 2);
}

#[test]
fn mixed_line_endings() {
    let src = "project(foo)\nadd_executable(bar\r\n    baz.c\n)\n";
    let f = ok(src);
    let Node::Command(c) = &f.nodes[1] else { panic!() };
    assert_eq!(c.arg_values(), vec!["bar", "baz.c"]);
}

// ── Case insensitivity ────────────────────────────────────────────────────────

#[test]
fn uppercase_block_keywords() {
    let src = "IF(WIN32)\n  set(X 1)\nENDIF()";
    let f = ok(src);
    assert_eq!(f.nodes.len(), 1);
    assert!(matches!(f.nodes[0], Node::If(_)));
}

#[test]
fn mixed_case_block_keywords() {
    let src = "ForEach(X a b c)\n  message(${X})\nEndForeach()";
    let f = ok(src);
    assert!(matches!(f.nodes[0], Node::Foreach(_)));
}

#[test]
fn mixed_case_function() {
    let src = "FUNCTION(my_fn)\n  set(X 1)\nENDFUNCTION()";
    let f = ok(src);
    assert!(matches!(f.nodes[0], Node::Function(_)));
}

// ── Elseif chains ─────────────────────────────────────────────────────────────

#[test]
fn multiple_elseif_branches() {
    let src = "\
        if(A)\n  set(X 1)\n\
        elseif(B)\n  set(X 2)\n\
        elseif(C)\n  set(X 3)\n\
        elseif(D)\n  set(X 4)\n\
        else()\n  set(X 5)\n\
        endif()";
    let f = ok(src);
    let Node::If(b) = &f.nodes[0] else { panic!() };
    assert_eq!(b.elseif_branches.len(), 3);
    assert_eq!(b.elseif_branches[0].0[0].value, "B");
    assert_eq!(b.elseif_branches[1].0[0].value, "C");
    assert_eq!(b.elseif_branches[2].0[0].value, "D");
    assert!(b.else_nodes.is_some());
}

#[test]
fn elseif_without_else() {
    let src = "if(A)\n  set(X 1)\nelseif(B)\n  set(X 2)\nendif()";
    let f = ok(src);
    let Node::If(b) = &f.nodes[0] else { panic!() };
    assert_eq!(b.elseif_branches.len(), 1);
    assert!(b.else_nodes.is_none());
}

// ── Deep nesting ──────────────────────────────────────────────────────────────

#[test]
fn if_inside_if() {
    let src = "\
        if(A)\n\
          if(B)\n\
            set(X 1)\n\
          endif()\n\
        endif()";
    let f = ok(src);
    let Node::If(outer) = &f.nodes[0] else { panic!() };
    assert_eq!(outer.then_nodes.len(), 1);
    assert!(matches!(outer.then_nodes[0], Node::If(_)));
}

#[test]
fn foreach_containing_if_and_commands() {
    let src = "\
        foreach(VAR a b c)\n\
          if(UNIX)\n\
            message(unix: ${VAR})\n\
          else()\n\
            message(other: ${VAR})\n\
          endif()\n\
          set(PROCESSED_${VAR} 1)\n\
        endforeach()";
    let f = ok(src);
    let Node::Foreach(fe) = &f.nodes[0] else { panic!() };
    assert_eq!(fe.body.len(), 2); // if-block + set
    assert!(matches!(fe.body[0], Node::If(_)));
    assert!(matches!(fe.body[1], Node::Command(_)));
}

#[test]
fn all_commands_deep_nesting() {
    let src = "\
        if(A)\n\
          foreach(X a)\n\
            if(B)\n\
              set(Y 1)\n\
            endif()\n\
          endforeach()\n\
        endif()\n\
        set(Z 2)";
    let f = ok(src);
    let names: Vec<&str> = f.all_commands().map(|c| c.name.as_str()).collect();
    // set(Y) inside nested blocks + set(Z) at top level
    assert_eq!(names, vec!["set", "set"]);
}

// ── Block (CMake 3.25+) ───────────────────────────────────────────────────────

#[test]
fn block_def() {
    let src = "block(SCOPE_FOR VARIABLES)\n  set(X 1 PARENT_SCOPE)\nendblock()";
    let f = ok(src);
    assert_eq!(f.nodes.len(), 1);
    let Node::Block(b) = &f.nodes[0] else { panic!() };
    assert_eq!(b.args[0].value, "SCOPE_FOR");
    assert_eq!(b.body.len(), 1);
}

// ── Argument edge cases ───────────────────────────────────────────────────────

#[test]
fn bracket_arg_level2() {
    let f = ok("set(X [==[contains ]=] brackets]==])");
    let Node::Command(c) = &f.nodes[0] else { panic!() };
    assert_eq!(c.args[1].value, "contains ]=] brackets");
    assert_eq!(c.args[1].kind, ArgKind::Bracket);
}

#[test]
fn semicolon_in_unquoted_is_preserved() {
    // In CMake, ';' in unquoted args is a list separator at runtime.
    // Our parser preserves it as a literal character (static-only).
    let f = ok("set(X a;b;c)");
    let Node::Command(c) = &f.nodes[0] else { panic!() };
    assert_eq!(c.args[1].value, "a;b;c");
}

#[test]
fn empty_quoted_string() {
    let f = ok(r#"set(X "")"#);
    let Node::Command(c) = &f.nodes[0] else { panic!() };
    assert_eq!(c.args[1].value, "");
    assert_eq!(c.args[1].kind, ArgKind::Quoted);
}

#[test]
fn multiple_args_same_line() {
    // CMake allows multiple commands on the same conceptual line (separated by newlines,
    // but within-command whitespace can include tabs).
    let f = ok("set(A 1)\tset(B 2)");
    assert_eq!(f.nodes.len(), 2);
}

#[test]
fn unquoted_arg_with_at_sign() {
    // @VAR@ autotools-style tokens are valid unquoted args in CMake
    let f = ok("configure_file(@PACKAGE_VERSION@)");
    let Node::Command(c) = &f.nodes[0] else { panic!() };
    assert_eq!(c.args[0].value, "@PACKAGE_VERSION@");
}

#[test]
fn quoted_arg_with_newline_escape() {
    let f = ok("set(X \"line1\\nline2\")");
    let Node::Command(c) = &f.nodes[0] else { panic!() };
    assert_eq!(c.args[1].value, "line1\nline2");
}

#[test]
fn quoted_arg_with_tab_escape() {
    let f = ok("set(X \"col1\\tcol2\")");
    let Node::Command(c) = &f.nodes[0] else { panic!() };
    assert_eq!(c.args[1].value, "col1\tcol2");
}

#[test]
fn nested_variable_ref_in_unquoted() {
    // ${${OUTER}} — nested variable ref preserved verbatim
    let f = ok("set(X ${${OUTER}})");
    let Node::Command(c) = &f.nodes[0] else { panic!() };
    assert_eq!(c.args[1].value, "${${OUTER}}");
}

// ── Realistic full CMakeLists.txt patterns ────────────────────────────────────

#[test]
fn simple_c_project() {
    let src = r#"
cmake_minimum_required(VERSION 3.10)
project(myapp VERSION 1.0.0 LANGUAGES C)

set(CMAKE_C_STANDARD 11)
set(CMAKE_C_STANDARD_REQUIRED ON)

add_executable(myapp
    src/main.c
    src/util.c
    src/io.c)

target_include_directories(myapp PRIVATE include/)
"#;
    let f = ok(src);
    let cmds: Vec<&str> = f.all_commands().map(|c| c.name.as_str()).collect();
    assert!(cmds.contains(&"cmake_minimum_required"));
    assert!(cmds.contains(&"project"));
    assert!(cmds.contains(&"add_executable"));

    let exe = f.all_commands().find(|c| c.name == "add_executable").unwrap();
    assert_eq!(exe.arg_values()[0], "myapp");
    assert_eq!(exe.arg_values()[1], "src/main.c");
    assert_eq!(exe.arg_values()[3], "src/io.c");
}

#[test]
fn zlib_like_with_variable_sources() {
    let src = r#"
cmake_minimum_required(VERSION 2.4.4)
project(zlib C)

set(ZLIB_PUBLIC_HDRS
    zconf.h
    zlib.h)
set(ZLIB_PRIVATE_HDRS
    crc32.h
    deflate.h
    gzguts.h)
set(ZLIB_SRCS
    adler32.c
    compress.c
    crc32.c
    deflate.c
    infback.c
    inffast.c)

add_library(zlib SHARED ${ZLIB_SRCS} ${ZLIB_PUBLIC_HDRS} ${ZLIB_PRIVATE_HDRS})
add_library(zlibstatic STATIC ${ZLIB_SRCS} ${ZLIB_PUBLIC_HDRS} ${ZLIB_PRIVATE_HDRS})
"#;
    let f = ok(src);
    // Both add_library calls exist
    let libs: Vec<_> = f.all_commands()
        .filter(|c| c.name == "add_library")
        .collect();
    assert_eq!(libs.len(), 2);
    assert_eq!(libs[0].arg_values()[0], "zlib");
    assert_eq!(libs[0].arg_values()[1], "SHARED");
    // Variable references preserved verbatim
    assert_eq!(libs[0].arg_values()[2], "${ZLIB_SRCS}");
}

#[test]
fn conditional_platform_deps() {
    let src = r#"
project(mylib)
add_library(mylib STATIC src/lib.c)

if(WIN32)
    target_link_libraries(mylib ws2_32 crypt32)
elseif(APPLE)
    target_link_libraries(mylib "-framework Security")
else()
    find_package(Threads REQUIRED)
    target_link_libraries(mylib Threads::Threads)
endif()
"#;
    let f = ok(src);
    // 3 top-level nodes: project, add_library, if-block
    assert_eq!(f.nodes.len(), 3);
    let Node::If(b) = &f.nodes[2] else { panic!() };
    assert_eq!(b.condition[0].value, "WIN32");
    assert_eq!(b.elseif_branches.len(), 1);
    assert_eq!(b.elseif_branches[0].0[0].value, "APPLE");
    // else branch has find_package + target_link_libraries
    let else_cmds: Vec<&str> = b.else_nodes.as_ref().unwrap().iter()
        .filter_map(|n| if let Node::Command(c) = n { Some(c.name.as_str()) } else { None })
        .collect();
    assert_eq!(else_cmds, vec!["find_package", "target_link_libraries"]);
}

#[test]
fn function_and_macro_definitions_are_block_nodes() {
    let src = r#"
macro(add_test_executable NAME)
    add_executable(${NAME} tests/${NAME}.cpp)
    target_link_libraries(${NAME} gtest_main)
    add_test(NAME ${NAME} COMMAND ${NAME})
endmacro()

function(setup_target TARGET)
    target_compile_options(${TARGET} PRIVATE -Wall -Wextra)
    target_include_directories(${TARGET} PRIVATE include/)
endfunction()

add_executable(myapp src/main.cpp)
"#;
    let f = ok(src);
    // macro + function + add_executable = 3 top-level nodes
    assert_eq!(f.nodes.len(), 3);
    assert!(matches!(f.nodes[0], Node::Macro(_)));
    assert!(matches!(f.nodes[1], Node::Function(_)));
    assert!(matches!(f.nodes[2], Node::Command(_)));

    // all_commands() skips macro/function bodies
    let top_cmds: Vec<&str> = f.all_commands().map(|c| c.name.as_str()).collect();
    assert_eq!(top_cmds, vec!["add_executable"]);
}

#[test]
fn foreach_with_range_syntax() {
    let src = r#"
foreach(i RANGE 1 10)
    math(EXPR j "${i} * 2")
endforeach()
set(DONE TRUE)
"#;
    let f = ok(src);
    assert_eq!(f.nodes.len(), 2); // foreach-block + set
    let Node::Foreach(fe) = &f.nodes[0] else { panic!() };
    assert_eq!(fe.args[0].value, "i");
    assert_eq!(fe.args[1].value, "RANGE");
}

#[test]
fn while_loop_as_block_node() {
    let src = r#"
set(COUNTER 0)
while(COUNTER LESS 5)
    math(EXPR COUNTER "${COUNTER} + 1")
endwhile()
"#;
    let f = ok(src);
    // set + while = 2 nodes
    assert_eq!(f.nodes.len(), 2);
    let Node::While(w) = &f.nodes[1] else { panic!() };
    assert_eq!(w.condition[0].value, "COUNTER");
    assert_eq!(w.condition[1].value, "LESS");
}

#[test]
fn cmake_minimum_required_and_project() {
    let src = "cmake_minimum_required(VERSION 3.15)\nproject(mylib VERSION 2.3.1 LANGUAGES CXX)\n";
    let f = ok(src);
    let proj = f.all_commands().find(|c| c.name == "project").unwrap();
    assert_eq!(proj.arg_values()[0], "mylib");
    let ver_idx = proj.arg_values().iter().position(|&v| v == "VERSION").unwrap();
    assert_eq!(proj.arg_values()[ver_idx + 1], "2.3.1");
}

#[test]
fn target_link_libraries_with_visibility() {
    let src = r#"
add_executable(myexe src/main.cpp)
target_link_libraries(myexe
    PUBLIC  fmt::fmt
    PRIVATE z
    INTERFACE Threads::Threads)
"#;
    let f = ok(src);
    let tll = f.all_commands().find(|c| c.name == "target_link_libraries").unwrap();
    let vals = tll.arg_values();
    assert_eq!(vals[0], "myexe");
    assert_eq!(vals[1], "PUBLIC");
    assert_eq!(vals[2], "fmt::fmt");
    assert_eq!(vals[3], "PRIVATE");
    assert_eq!(vals[4], "z");
}

#[test]
fn find_package_with_components() {
    let src = r#"
find_package(Boost 1.70 REQUIRED COMPONENTS filesystem system)
find_package(OpenSSL REQUIRED)
"#;
    let f = ok(src);
    let fps: Vec<_> = f.all_commands()
        .filter(|c| c.name == "find_package")
        .collect();
    assert_eq!(fps.len(), 2);
    assert_eq!(fps[0].arg_values()[0], "Boost");
    assert_eq!(fps[0].arg_values()[1], "1.70");
    assert_eq!(fps[1].arg_values()[0], "OpenSSL");
}

#[test]
fn pkg_check_modules() {
    let src = r#"
find_package(PkgConfig REQUIRED)
pkg_check_modules(LIBFOO REQUIRED libfoo >= 1.5)
pkg_check_modules(SSL REQUIRED IMPORTED_TARGET openssl >= 1.1)
"#;
    let f = ok(src);
    let pcms: Vec<_> = f.all_commands()
        .filter(|c| c.name == "pkg_check_modules")
        .collect();
    assert_eq!(pcms.len(), 2);
    let vals0 = pcms[0].arg_values();
    assert_eq!(vals0[0], "LIBFOO");
    assert_eq!(vals0[1], "REQUIRED");
    assert_eq!(vals0[2], "libfoo");
}

#[test]
fn option_command() {
    let src = r#"
option(BUILD_TESTS "Build the test suite" ON)
option(BUILD_SHARED_LIBS "Build shared libraries" OFF)
"#;
    let f = ok(src);
    let opts: Vec<_> = f.all_commands()
        .filter(|c| c.name == "option")
        .collect();
    assert_eq!(opts.len(), 2);
    assert_eq!(opts[0].arg_values()[0], "BUILD_TESTS");
    assert_eq!(opts[0].arg_values()[1], "Build the test suite");
    assert_eq!(opts[0].arg_values()[2], "ON");
}

#[test]
fn add_subdirectory_workspace() {
    let src = r#"
cmake_minimum_required(VERSION 3.15)
project(myworkspace)
add_subdirectory(lib)
add_subdirectory(app)
add_subdirectory(tests)
"#;
    let f = ok(src);
    let subdirs: Vec<&str> = f.all_commands()
        .filter(|c| c.name == "add_subdirectory")
        .map(|c| c.arg_values()[0])
        .collect();
    assert_eq!(subdirs, vec!["lib", "app", "tests"]);
}

#[test]
fn bracket_comment_between_args() {
    // Bracket comments are allowed between arguments (grammar: _untrimmed_argument)
    let src = "project(foo #[[ version follows ]] VERSION 1.0)";
    let f = ok(src);
    let Node::Command(c) = &f.nodes[0] else { panic!() };
    assert_eq!(c.arg_values(), vec!["foo", "VERSION", "1.0"]);
}

#[test]
fn commands_on_same_line_after_comment() {
    // Top-level line comment becomes a Node::Comment, so 3 nodes total.
    let src = "set(A 1) # comment\nset(B 2)";
    let f = ok(src);
    assert_eq!(f.nodes.len(), 3); // set + comment + set
    assert!(matches!(f.nodes[1], Node::Comment(_)));
}

#[test]
fn raw_string_bracket_multiline() {
    let src = "set(SCRIPT [[\n#!/bin/sh\necho hello\n]])";
    let f = ok(src);
    let Node::Command(c) = &f.nodes[0] else { panic!() };
    assert_eq!(c.args[1].value, "#!/bin/sh\necho hello\n");
    assert_eq!(c.args[1].kind, ArgKind::Bracket);
}

#[test]
fn cmake_policy_and_include_guard() {
    let src = r#"
cmake_policy(SET CMP0048 NEW)
if(DEFINED mylib_INCLUDED)
    return()
endif()
set(mylib_INCLUDED TRUE)
"#;
    let f = ok(src);
    // cmake_policy + if-block + set = 3 nodes
    assert_eq!(f.nodes.len(), 3);
}

#[test]
fn install_command_ignored() {
    // install() is a normal command — parsed but not special-cased
    let src = r#"
add_library(mylib STATIC src/lib.c)
install(TARGETS mylib DESTINATION lib)
install(FILES include/mylib.h DESTINATION include)
"#;
    let f = ok(src);
    assert_eq!(f.nodes.len(), 3);
    let cmds: Vec<&str> = f.all_commands().map(|c| c.name.as_str()).collect();
    assert_eq!(cmds, vec!["add_library", "install", "install"]);
}

// ── New API: AllCommands public constructor ───────────────────────────────────

#[test]
fn all_commands_new_on_slice() {
    let src = "if(WIN32)\n  set(X 1)\n  set(Y 2)\nendif()";
    let f = ok(src);
    let Node::If(ib) = &f.nodes[0] else { panic!() };
    // AllCommands::new lets callers iterate an arbitrary &[Node]
    let cmds: Vec<&str> = AllCommands::new(&ib.then_nodes).map(|c| c.name.as_str()).collect();
    assert_eq!(cmds, vec!["set", "set"]);
}

// ── New API: deep_commands_named ──────────────────────────────────────────────

#[test]
fn deep_commands_named_finds_nested() {
    let src = r#"
set(A 1)
if(TRUE)
    set(B 2)
    foreach(X IN LISTS ITEMS)
        set(C 3)
    endforeach()
endif()
set(D 4)
"#;
    let f = ok(src);
    let names: Vec<&str> = f.all_commands_named("set")
        .flat_map(|c| c.arg_values().into_iter().next())
        .collect();
    assert_eq!(names, vec!["A", "B", "C", "D"]);
}

#[test]
fn deep_commands_named_case_insensitive() {
    let src = "SET(X 1)\nset(Y 2)\nSet(Z 3)";
    let f = ok(src);
    assert_eq!(f.all_commands_named("set").count(), 3);
}

// ── New API: IfBlock::branches ────────────────────────────────────────────────

#[test]
fn if_branches_then_only() {
    let src = "if(TRUE)\n  set(X 1)\nendif()";
    let f = ok(src);
    let Node::If(ib) = &f.nodes[0] else { panic!() };
    let branches: Vec<_> = ib.branches().collect();
    assert_eq!(branches.len(), 1);
    assert!(matches!(branches[0], Branch::Then { .. }));
}

#[test]
fn if_branches_elseif_else() {
    let src = "if(A)\n  set(X 1)\nelseif(B)\n  set(X 2)\nelse()\n  set(X 3)\nendif()";
    let f = ok(src);
    let Node::If(ib) = &f.nodes[0] else { panic!() };
    let branches: Vec<_> = ib.branches().collect();
    assert_eq!(branches.len(), 3);
    assert!(matches!(branches[0], Branch::Then { .. }));
    assert!(matches!(branches[1], Branch::ElseIf { .. }));
    assert!(matches!(branches[2], Branch::Else { .. }));
}

#[test]
fn branch_bodies_accessible() {
    let src = "if(WIN32)\n  message(windows)\nelse()\n  message(unix)\nendif()";
    let f = ok(src);
    let Node::If(ib) = &f.nodes[0] else { panic!() };
    for branch in ib.branches() {
        let body = match &branch {
            Branch::Then    { body, .. } => *body,
            Branch::ElseIf  { body, .. } => *body,
            Branch::Else    { body }     => *body,
        };
        assert_eq!(body.len(), 1);
    }
}

// ── New API: Arg::as_list ─────────────────────────────────────────────────────

#[test]
fn arg_as_list_single() {
    let f = ok("set(X foo)");
    let Node::Command(c) = &f.nodes[0] else { panic!() };
    assert_eq!(c.args[1].as_list(), vec!["foo"]);
}

#[test]
fn arg_as_list_semicolon_separated() {
    let f = ok("set(SRCS a.cpp;b.cpp;c.cpp)");
    let Node::Command(c) = &f.nodes[0] else { panic!() };
    assert_eq!(c.args[1].as_list(), vec!["a.cpp", "b.cpp", "c.cpp"]);
}

#[test]
fn arg_as_list_filters_empty() {
    let f = ok("set(X ;a;;b;)");
    let Node::Command(c) = &f.nodes[0] else { panic!() };
    assert_eq!(c.args[1].as_list(), vec!["a", "b"]);
}

// ── Missing tests from TODO ───────────────────────────────────────────────────

#[test]
fn generator_expression_in_arg() {
    // Generator expressions are preserved verbatim as unquoted args
    let src = r#"target_link_libraries(myapp "$<TARGET_FILE:foo>")"#;
    let f = ok(src);
    let Node::Command(c) = &f.nodes[0] else { panic!() };
    assert_eq!(c.arg_values()[0], "myapp");
    assert!(c.arg_values()[1].contains("TARGET_FILE"));
}

#[test]
fn semicolon_list_in_executable_sources() {
    let src = "add_executable(myapp a.cpp;b.cpp;c.cpp)";
    let f = ok(src);
    let Node::Command(c) = &f.nodes[0] else { panic!() };
    // The semicolons arrive as part of the unquoted token value
    assert!(c.args[1].value.contains(';'));
    assert_eq!(c.args[1].as_list(), vec!["a.cpp", "b.cpp", "c.cpp"]);
}

#[test]
fn cmake_parse_arguments_call_flattens() {
    // cmake_parse_arguments uses nested paren groups — all args should be flat
    let src = r#"cmake_parse_arguments(MY "OPT" "ONE_VAL" "MULTI_VAL" ${ARGN})"#;
    let f = ok(src);
    let Node::Command(c) = &f.nodes[0] else { panic!() };
    assert_eq!(c.name, "cmake_parse_arguments");
    // All args reachable in the flat list
    assert!(c.arg_values().contains(&"OPT"));
    assert!(c.arg_values().contains(&"ONE_VAL"));
}
