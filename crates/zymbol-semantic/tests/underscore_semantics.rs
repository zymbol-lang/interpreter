//! Tests for underscore variable (_variable) semantics
//!
//! These tests verify that:
//! - _variables are strictly local to their declaration block
//! - Accessing _variables from outer scopes produces semantic errors
//! - Accessing _variables from inner scopes produces semantic errors
//! - Accessing _variables from sibling scopes produces semantic errors
//! - Multiple _variables with same name in different scopes don't interfere

use zymbol_semantic::{TypeChecker, VariableAnalyzer};
use zymbol_parser::Parser;
use zymbol_lexer::Lexer;
use zymbol_span::FileId;

/// Every error the full semantic check reports, not only the underscore
/// analyzer's.
///
/// Needed since GLB-039: reading a block's `_name` from outside is no longer
/// the underscore analyzer's business — the name does not exist out there, with
/// or without the `_` — so the error it deserves is `undefined variable`, which
/// comes from the type checker.
fn full_check_errors(source: &str) -> Vec<String> {
    let (tokens, _) = Lexer::new(source, FileId(0)).tokenize();
    let program = Parser::new(tokens).parse().expect("parse failed");
    let mut checker = TypeChecker::new();
    checker
        .check(&program)
        .into_iter()
        .filter(|d| matches!(d.severity, zymbol_error::Severity::Error))
        .map(|d| d.message)
        .collect()
}

fn parse_and_analyze(source: &str) -> (Vec<String>, Vec<String>) {
    let file_id = FileId(0);
    let lexer = Lexer::new(source, file_id);
    let (tokens, _lex_diagnostics) = lexer.tokenize();

    let parser = Parser::new(tokens);
    let program = parser.parse().expect("parse failed");

    let mut analyzer = VariableAnalyzer::new();
    let diagnostics = analyzer.analyze(&program);
    let semantic_errors = analyzer.semantic_errors();

    let warnings: Vec<String> = diagnostics.iter().map(|d| d.message.clone()).collect();
    let errors: Vec<String> = semantic_errors.iter().map(|e| e.message.clone()).collect();

    (warnings, errors)
}

// ============================================================================
// VALID CASES: _variables accessed only in their declaration scope
// ============================================================================

#[test]
fn test_underscore_var_valid_same_scope() {
    let source = r#"
_x = 10
>> _x ¶
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 0, "Expected no errors for same-scope access");
}

#[test]
fn test_underscore_var_valid_in_if_block() {
    let source = r#"
? #1 {
    _temp = 42
    >> _temp ¶
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 0, "Expected no errors for same-scope access in IF block");
}

#[test]
fn test_underscore_var_valid_in_loop() {
    let source = r#"
@ i:1..5 {
    _result = i * 2
    >> _result ¶
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 0, "Expected no errors for same-scope access in loop");
}

#[test]
fn test_underscore_var_valid_in_function() {
    let source = r#"
calculate(x) {
    _temp = x * 2
    <~ _temp
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 0, "Expected no errors for same-scope access in function");
}

#[test]
fn test_multiple_underscore_vars_same_scope() {
    let source = r#"
_a = 10
_b = 20
_c = _a + _b
>> _c ¶
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 0, "Expected no errors for multiple _vars in same scope");
}

// ============================================================================
// INVALID CASES: Accessing _variables from outer scopes
// ============================================================================

#[test]
fn test_underscore_var_read_from_outer_scope_is_undefined() {
    let source = r#"
? #1 {
    _inner = 42
}
>> _inner ¶
"#;
    // Not the underscore's doing: the block already hides the name, and the
    // same program without the `_` fails the same way (GLB-039).
    let (_warnings, errors) = parse_and_analyze(source);
    assert!(errors.is_empty(), "the underscore analyzer should say nothing here, got {errors:?}");
    let all = full_check_errors(source);
    assert_eq!(all, vec!["undefined variable '_inner'".to_string()]);
}

#[test]
fn test_underscore_var_invalid_in_nested_if() {
    let source = r#"
? #1 {
    _outer = 10
    ? #1 {
        >> _outer ¶
    }
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 1, "Expected error for accessing _outer from inner IF");
    assert!(errors[0].contains("cannot access underscore variable '_outer'"));
    assert!(errors[0].contains("inner scope"));
}

#[test]
fn test_underscore_var_invalid_in_loop_body() {
    let source = r#"
_counter = 0
@ i:1..5 {
    >> _counter ¶
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 1, "Expected error for accessing _counter from loop");
    assert!(errors[0].contains("cannot access underscore variable '_counter'"));
}

#[test]
fn test_underscore_var_invalid_after_if_block() {
    let source = r#"
? #1 {
    _data = [1, 2, 3]
}
_? #0 {
    >> _data ¶
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    // IF and ELSE-IF are sibling scopes - each can have independent _data
    assert_eq!(errors.len(), 0, "Expected no error - IF and ELSE-IF are sibling scopes");
}

#[test]
fn test_underscore_var_read_after_loop_is_undefined() {
    let source = r#"
@ i:1..3 {
    _sum = i * 2
}
>> _sum ¶
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert!(errors.is_empty(), "the underscore analyzer should say nothing here, got {errors:?}");
    assert_eq!(full_check_errors(source), vec!["undefined variable '_sum'".to_string()]);
}

// ============================================================================
// INVALID CASES: Assignment from wrong scope
// ============================================================================

#[test]
fn test_underscore_var_assignment_from_outer_declares_a_new_one() {
    let source = r#"
? #1 {
    _value = 10
}
_value = 20
"#;
    // `_` means PRIVATE: the variable does not escape its block, so once the
    // block closes the name is free again — exactly as it is without the `_`.
    // This assignment declares a new, different `_value` (decided 2026-09-24).
    let (_warnings, errors) = parse_and_analyze(source);
    assert!(errors.is_empty(), "a new variable outside is valid, got {errors:?}");
    assert!(full_check_errors(source).is_empty());
}

#[test]
fn test_underscore_var_invalid_assignment_from_inner() {
    let source = r#"
_config = "initial"
? #1 {
    _config = "modified"
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 1, "Expected error for assigning to _config from inner scope");
    assert!(errors[0].contains("cannot access underscore variable '_config'"));
}

// ============================================================================
// VALID CASES: Re-instantiation in different scopes
// ============================================================================

#[test]
fn test_underscore_var_reinstantiation_sibling_scopes() {
    let source = r#"
? #1 {
    _temp = 10
    >> _temp ¶
}
? #1 {
    _temp = 20
    >> _temp ¶
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 0, "Expected no errors for re-declaring _temp in sibling IF blocks");
}

#[test]
fn test_underscore_var_reinstantiation_sequential_loops() {
    let source = r#"
@ i:1..3 {
    _item = i
    >> _item ¶
}
@ j:1..3 {
    _item = j * 2
    >> _item ¶
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 0, "Expected no errors for re-declaring _item in different loops");
}

#[test]
fn test_underscore_var_shadowing_in_nested_scope() {
    let source = r#"
? #1 {
    _x = "outer"
    >> _x ¶
}
? #0 {
    _x = "inner"
    >> _x ¶
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 0, "Expected no errors for independent _x in different scopes");
}

// ============================================================================
// COMPLEX CASES: Nested scopes
// ============================================================================

#[test]
fn test_deeply_nested_underscore_vars() {
    let source = r#"
? #1 {
    _level1 = 1
    ? #1 {
        _level2 = 2
        ? #1 {
            _level3 = 3
            >> _level3 ¶
        }
    }
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 0, "Expected no errors for nested _vars accessed in their own scopes");
}

#[test]
fn test_deeply_nested_invalid_access() {
    let source = r#"
? #1 {
    _level1 = 1
    ? #1 {
        _level2 = 2
        ? #1 {
            >> _level1 ¶
        }
    }
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 1, "Expected error for accessing _level1 from nested scope");
    assert!(errors[0].contains("cannot access underscore variable '_level1'"));
}

#[test]
fn test_match_statement_underscore_vars() {
    let source = r#"
x = 5
result = ?? x {
    1..3 => "low" { _temp = "L"; >> _temp ¶ }
    4..6 => "mid" { _temp = "M"; >> _temp ¶ }
    _ => "high" { _temp = "H"; >> _temp ¶ }
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 0, "Expected no errors for _temp in different match arms");
}

#[test]
fn test_function_with_nested_blocks() {
    let source = r#"
process(x) {
    _result = x * 2
    ? x > 10 {
        _factor = 3
        _result = _result * _factor
    }
    <~ _result
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    // Two errors expected: assignment to _result and read of _result (both invalid from nested IF)
    assert_eq!(errors.len(), 2, "Expected 2 errors for accessing _result from nested IF (assign + read)");
    assert!(errors.iter().all(|e| e.contains("cannot access underscore variable '_result'")));
}

// ============================================================================
// EDGE CASES
// ============================================================================

#[test]
fn test_underscore_var_in_expression() {
    let source = r#"
? #1 {
    _a = 5
    _b = 10
    _sum = _a + _b
    >> _sum ¶
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 0, "Expected no errors for _vars used in expressions");
}

#[test]
fn test_underscore_var_in_collection() {
    let source = r#"
? #1 {
    _data = [1, 2, 3]
    _first = _data[0]
    >> _first ¶
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 0, "Expected no errors for _vars with collections");
}

#[test]
fn test_underscore_var_with_lifetime_end() {
    let source = r#"
? #1 {
    _resource = "data"
    >> _resource ¶
    \_resource
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 0, "Expected no errors for explicit lifetime end of _var");
}

#[test]
fn test_mixed_normal_and_underscore_vars() {
    let source = r#"
x = 10
? #1 {
    _temp = x * 2
    y = _temp + 5
    >> y ¶
}
>> x ¶
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    // y is used in nested scope but declared there, so it's not accessible outside
    // x is normal variable and accessible anywhere
    assert_eq!(errors.len(), 0, "Expected no errors for mixing normal and _vars");
}

#[test]
fn test_underscore_const_declaration() {
    let source = r#"
? #1 {
    _PI := 3.14159
    area = _PI * 10
    >> area ¶
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 0, "Expected no errors for _const in same scope");
}

#[test]
fn test_underscore_const_invalid_access() {
    let source = r#"
? #1 {
    _MAX := 100
}
? #1 {
    >> _MAX ¶
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    // Two separate IF blocks are sibling scopes - each can have independent _MAX
    assert_eq!(errors.len(), 0, "Expected no error - sibling IF blocks can have independent _MAX");
}

// ============================================================================
// LOOP-SPECIFIC CASES
// ============================================================================

#[test]
fn test_underscore_var_in_while_loop() {
    let source = r#"
counter = 0
@ counter < 5 {
    _double = counter * 2
    >> _double ¶
    counter = counter + 1
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 0, "Expected no errors for _var in while loop body");
}

#[test]
fn test_underscore_var_invalid_in_nested_loops() {
    let source = r#"
@ i:1..3 {
    _outer = i
    @ j:1..2 {
        >> _outer ¶
    }
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 1, "Expected error for accessing _outer from nested loop");
    assert!(errors[0].contains("cannot access underscore variable '_outer'"));
}

#[test]
fn test_underscore_iterator_var() {
    let source = r#"
data = [1, 2, 3]
@ _item:data {
    >> _item ¶
}
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert_eq!(errors.len(), 0, "Expected no errors for _iterator variable in loop");
}

#[test]
fn test_underscore_iterator_read_after_loop_is_undefined() {
    let source = r#"
data = [1, 2, 3]
@ _item:data {
    >> _item ¶
}
>> _item ¶
"#;
    let (_warnings, errors) = parse_and_analyze(source);
    assert!(errors.is_empty(), "the underscore analyzer should say nothing here, got {errors:?}");
    assert_eq!(full_check_errors(source), vec!["undefined variable '_item'".to_string()]);
}

// ============================================================================
// REGRESSION: a variable used only as a range bound counts as used
// ============================================================================

#[test]
fn test_variable_used_only_as_range_bound() {
    // `total` is read only in the `1..total` header of the loop. The range
    // bounds are full expressions, so this must not warn "unused variable".
    let source = r#"
lista = [10, 20, 30]
total = lista$#
@ i:1..total {
    x = i
    >> lista[i] ¶
}
"#;
    let (warnings, _errors) = parse_and_analyze(source);
    assert!(
        !warnings.iter().any(|w| w.contains("unused variable 'total'")),
        "range bound `1..total` must count as a use of `total`, got: {warnings:?}"
    );
}

#[test]
fn test_variable_used_as_range_start_and_step() {
    // Bounds and step are all expressions and all count as uses.
    let source = r#"
lo = 2
hi = 9
paso = 2
@ i:lo..hi:paso {
    >> i ¶
}
"#;
    let (warnings, _errors) = parse_and_analyze(source);
    for name in ["lo", "hi", "paso"] {
        assert!(
            !warnings.iter().any(|w| w.contains(&format!("unused variable '{name}'"))),
            "range component `{name}` must count as a use, got: {warnings:?}"
        );
    }
}

#[test]
fn test_genuinely_unused_still_warns() {
    // The fix must not suppress a real unused-variable warning.
    let source = r#"
otra = 5
lista = [1, 2, 3]
@ i:1..(lista$#) {
    >> lista[i] ¶
}
"#;
    let (warnings, _errors) = parse_and_analyze(source);
    assert!(
        warnings.iter().any(|w| w.contains("unused variable 'otra'")),
        "genuinely unused `otra` must still warn, got: {warnings:?}"
    );
}

// ============================================================================
// A function's names are not the file's (GLB-168)
// ============================================================================

#[test]
fn function_names_do_not_displace_the_files() {
    let (warnings, _) = parse_and_analyze("url = 1\nf(url) { <~ url }\n>> f(url) ¶\n");
    assert!(warnings.is_empty(), "the file's `url` is read, got: {warnings:?}");
}

#[test]
fn function_names_unread_are_reported_beside_the_files() {
    let (warnings, _) = parse_and_analyze("x = 5\nf(a) {\n    x = a\n    <~ 1\n}\n>> f(2) x ¶\n");
    assert_eq!(warnings, ["unused variable 'x'"]);
}

#[test]
fn function_names_in_a_module_leave_its_state_and_exports_alone() {
    // `n` is written by one function and read by another (MEM-4), `k` and the
    // exported `C` are also parameters: every one of them is read.
    let source = "# m {\n    #> { bump, get, look, id, C }\n    C := 3\n    n = 0\n    k = 1\n    \
                  bump(a) { n = n + a }\n    get(k) { <~ n + k }\n    look() { <~ k }\n    id(C) { <~ C }\n}\n";
    let (warnings, _) = parse_and_analyze(source);
    assert!(warnings.is_empty(), "everything is read, got: {warnings:?}");
}

#[test]
fn function_names_in_a_module_write_its_state() {
    let source = "# m {\n    #> { set }\n    n = 0\n    set(a) { n = a }\n}\n";
    let (warnings, _) = parse_and_analyze(source);
    assert_eq!(warnings, ["variable 'n' is assigned but never read"]);
}
