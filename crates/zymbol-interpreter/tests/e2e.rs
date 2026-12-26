//! End-to-end tests for Zymbol-Lang
//!
//! These tests run full Zymbol programs through the complete pipeline:
//! source code -> lexer -> parser -> interpreter -> output
//! And also through the Register VM pipeline (Sprint 4C).

use zymbol_compiler::Compiler;
use zymbol_interpreter::Interpreter;
use zymbol_lexer::Lexer;
use zymbol_parser::Parser;
use zymbol_span::FileId;
use zymbol_vm::VM;

/// Run a Zymbol program and return its output as a string
fn run(source: &str) -> String {
    let mut output = Vec::new();
    let lexer = Lexer::new(source, FileId(0));
    let (tokens, lex_diagnostics) = lexer.tokenize();
    assert!(
        lex_diagnostics.is_empty(),
        "Lexer errors: {:?}",
        lex_diagnostics
    );
    let parser = Parser::new(tokens);
    let program = parser.parse().expect("Parse error");
    let mut interpreter = Interpreter::with_output(&mut output);
    interpreter.execute(&program).expect("Runtime error");
    String::from_utf8(output).expect("Invalid UTF-8")
}

/// Run a Zymbol program through the Register VM and return output.
/// Returns Err(msg) if compilation or runtime fails.
fn run_vm(source: &str) -> Result<String, String> {
    let lexer = Lexer::new(source, FileId(0));
    let (tokens, lex_diagnostics) = lexer.tokenize();
    if !lex_diagnostics.is_empty() {
        return Err(format!("Lex errors: {:?}", lex_diagnostics));
    }
    let parser = Parser::new(tokens);
    let program = parser.parse().map_err(|e| format!("Parse error: {:?}", e))?;
    let compiled = Compiler::compile(&program).map_err(|e| format!("Compile error: {}", e))?;
    let mut output = Vec::new();
    let mut vm = VM::new(&mut output);
    // The terminal the CLI gives it: without one it answers 24 × 80 whatever the
    // console is, and the tree-walker asks the console.
    vm.set_terminal(Box::new(zymbol_host::NativeTerminal::new()));
    vm.run(&compiled).map_err(|e| format!("VM error: {}", e))?;
    String::from_utf8(output).map_err(|e| e.to_string())
}

/// Run a program and return the first lexer diagnostic message (expects at least one).
fn run_lex_err(source: &str) -> String {
    let lexer = Lexer::new(source, FileId(0));
    let (_tokens, lex_diagnostics) = lexer.tokenize();
    assert!(
        !lex_diagnostics.is_empty(),
        "Expected lexer error but got none"
    );
    lex_diagnostics[0].message.clone()
}

/// Run a program and expect a runtime error
#[allow(dead_code)]
fn run_err(source: &str) -> String {
    let mut output = Vec::new();
    let lexer = Lexer::new(source, FileId(0));
    let (tokens, lex_diagnostics) = lexer.tokenize();
    assert!(
        lex_diagnostics.is_empty(),
        "Lexer errors: {:?}",
        lex_diagnostics
    );
    let parser = Parser::new(tokens);
    let program = parser.parse().expect("Parse error");
    let mut interpreter = Interpreter::with_output(&mut output);
    let err = interpreter
        .execute(&program)
        .expect_err("Expected runtime error");
    err.to_string()
}

// ─── Variables & Constants ───────────────────────────────────────────

#[test]
fn test_variable_assignment_and_output() {
    let out = run(r#"
x = 42
>> x ¶
"#);
    assert_eq!(out, "42\n");
}

#[test]
fn test_constant_declaration() {
    let out = run(r#"
PI := 3.14
>> PI ¶
"#);
    assert_eq!(out, "3.14\n");
}

#[test]
fn test_variable_reassignment() {
    let out = run(r#"
x = 1
x = 2
>> x ¶
"#);
    assert_eq!(out, "2\n");
}

#[test]
fn test_string_interpolation() {
    let out = run(r#"
name = "World"
>> "Hello, {name}!" ¶
"#);
    assert_eq!(out, "Hello, World!\n");
}

// ─── Arithmetic ──────────────────────────────────────────────────────

#[test]
fn test_arithmetic_operations() {
    let out = run(r#"
a = 2 + 3
b = 10 - 4
c = 3 * 7
d = 15 /! 4
e = 17 % 5
>> a ¶
>> b ¶
>> c ¶
>> d ¶
>> e ¶
"#);
    assert_eq!(out, "5\n6\n21\n3\n2\n");
}

#[test]
fn test_float_arithmetic() {
    let out = run(r#"
a = 1.5 + 2.5
b = 10.0 / 3.0
>> a ¶
>> b ¶
"#);
    let lines: Vec<&str> = out.trim().split('\n').collect();
    assert_eq!(lines[0], "4");
    assert!(lines[1].starts_with("3.333"));
}

#[test]
fn test_operator_precedence() {
    let out = run(r#"
a = 2 + 3 * 4
b = (2 + 3) * 4
>> a ¶
>> b ¶
"#);
    assert_eq!(out, "14\n20\n");
}

// ─── Booleans & Comparison ───────────────────────────────────────────

#[test]
fn test_boolean_literals() {
    let out = run(r#"
>> #1 ¶
>> #0 ¶
"#);
    // >> outputs booleans with # prefix so they are distinct from integers
    assert_eq!(out, "#1\n#0\n");
}

#[test]
fn test_comparison_operators() {
    let out = run(r#"
a = 5 > 3
b = 5 < 3
c = 5 == 5
d = 5 <> 3
>> a ¶
>> b ¶
>> c ¶
>> d ¶
"#);
    assert_eq!(out, "#1\n#0\n#1\n#1\n");
}

// ─── Control Flow ────────────────────────────────────────────────────

#[test]
fn test_if_else() {
    let out = run(r#"
x = 10
? x > 5 {
    >> "big" ¶
} _ {
    >> "small" ¶
}
"#);
    assert_eq!(out, "big\n");
}

#[test]
fn test_if_else_if_else() {
    let out = run(r#"
x = 0
? x > 0 {
    >> "positive" ¶
} _? x < 0 {
    >> "negative" ¶
} _ {
    >> "zero" ¶
}
"#);
    assert_eq!(out, "zero\n");
}

#[test]
fn test_match_expression() {
    let out = run(r#"
score = 85
grade = ?? score {
    90..100 => "A"
    80..89  => "B"
    70..79  => "C"
    _       => "F"
}
>> grade ¶
"#);
    assert_eq!(out, "B\n");
}

// ─── Loops ───────────────────────────────────────────────────────────

#[test]
fn test_while_loop() {
    let out = run(r#"
i = 0
@ i < 5 {
    >> i
    i = i + 1
}
>> ¶
"#);
    assert_eq!(out, "01234\n");
}

#[test]
fn test_foreach_loop() {
    let out = run(r#"
@ item:[10, 20, 30] {
    >> item
    >> " "
}
>> ¶
"#);
    assert_eq!(out, "10 20 30 \n");
}

#[test]
fn test_range_loop() {
    let out = run(r#"
@ i:1..3 {
    >> i " "
}
>> ¶
"#);
    assert_eq!(out, "1 2 3 \n");
}

#[test]
fn test_loop_break() {
    let out = run(r#"
i = 0
@ {
    ? i == 3 { @! }
    >> i
    i = i + 1
}
>> ¶
"#);
    assert_eq!(out, "012\n");
}

#[test]
fn test_loop_continue() {
    let out = run(r#"
@ i:0..4 {
    ? i == 2 { @> }
    >> i
}
>> ¶
"#);
    assert_eq!(out, "0134\n");
}

// ─── Functions ───────────────────────────────────────────────────────

#[test]
fn test_function_declaration_and_call() {
    let out = run(r#"
add(a, b) {
    <~ a + b
}
result = add(3, 4)
>> result ¶
"#);
    assert_eq!(out, "7\n");
}

#[test]
fn test_recursive_function() {
    let out = run(r#"
factorial(n) {
    ? n <= 1 { <~ 1 }
    <~ n * factorial(n - 1)
}
>> factorial(5) ¶
"#);
    assert_eq!(out, "120\n");
}

#[test]
fn test_lambda_expression() {
    let out = run(r#"
double = x -> x * 2
>> double(5) ¶
"#);
    assert_eq!(out, "10\n");
}

#[test]
fn test_lambda_block() {
    let out = run(r#"
clamp = (x, lo, hi) -> {
    ? x < lo { <~ lo }
    ? x > hi { <~ hi }
    <~ x
}
>> clamp(15, 0, 10) ¶
"#);
    assert_eq!(out, "10\n");
}

// ─── Collections ─────────────────────────────────────────────────────

#[test]
fn test_array_operations() {
    let out = run(r#"
arr = [1, 2, 3]
len1 = arr$#
arr = arr$+ 4
len2 = arr$#
has2 = arr$? 2
has99 = arr$? 99
>> len1 ¶
>> len2 ¶
>> has2 ¶
>> has99 ¶
"#);
    assert_eq!(out, "3\n4\n#1\n#0\n");
}

#[test]
fn test_array_indexing() {
    let out = run(r#"
arr = [10, 20, 30]
>> arr[1] ¶
>> arr[3] ¶
"#);
    assert_eq!(out, "10\n30\n");
}

#[test]
fn test_array_slice() {
    let out = run(r#"
arr = [1, 2, 3, 4, 5]
slice = arr$[2..4]
>> slice ¶
"#);
    assert_eq!(out, "[2, 3, 4]\n");
}

#[test]
fn test_named_tuple() {
    let out = run(r#"
person = #(name: "Alice", age: 25)
>> person.name ¶
>> person.age ¶
"#);
    assert_eq!(out, "Alice\n25\n");
}

#[test]
fn test_tuple_basic() {
    let out = run(r#"
pair = (1, "hello")
>> pair[1] ¶
>> pair[2] ¶
"#);
    assert_eq!(out, "1\nhello\n");
}

// ─── Strings ─────────────────────────────────────────────────────────

#[test]
fn test_string_concatenation() {
    let out = run(r#"
>> "Hello" " " "World" ¶
"#);
    assert_eq!(out, "Hello World\n");
}

#[test]
fn test_string_auto_convert_concat() {
    let out = run(r#"
>> "Score: " 95 ¶
"#);
    assert_eq!(out, "Score: 95\n");
}

#[test]
fn test_string_split() {
    let out = run(r#"
parts = "a,b,c" $/ ','
len = parts$#
>> parts ¶
>> len ¶
"#);
    assert_eq!(out, "[a, b, c]\n3\n");
}

#[test]
fn test_haskell_style_output() {
    let out = run(r#"
>> "a" "b" "c" ¶
"#);
    assert_eq!(out, "abc\n");
}

// ─── Error Handling ──────────────────────────────────────────────────

#[test]
fn test_try_catch_basic() {
    let out = run(r#"
!? {
    arr = [1, 2, 3]
    x = arr[99]
} :! {
    >> "caught error" ¶
}
"#);
    assert_eq!(out, "caught error\n");
}

#[test]
fn test_try_finally() {
    let out = run(r#"
!? {
    >> "try" ¶
} :> {
    >> "finally" ¶
}
"#);
    assert_eq!(out, "try\nfinally\n");
}

#[test]
fn test_error_check() {
    let out = run(r#"
!? {
    arr = [1]
    val = arr[99]
} :! {
    >> "error caught" ¶
}
"#);
    assert_eq!(out, "error caught\n");
}

// ─── Data Operations ─────────────────────────────────────────────────

#[test]
fn test_type_metadata() {
    // Type metadata returns tuples: (type_symbol, size, value)
    let out = run("x = 42\nt = x#?\n>> t ¶\n");
    assert!(out.starts_with("(###,"), "Int type metadata: {}", out);

    let out = run("x = \"hello\"\nt = x#?\n>> t ¶\n");
    assert!(out.contains("##\""), "String type metadata: {}", out);

    let out = run("x = #1\nt = x#?\n>> t ¶\n");
    assert!(out.contains("##?"), "Bool type metadata: {}", out);

    let out = run("x = [1,2]\nt = x#?\n>> t ¶\n");
    assert!(out.contains("##]"), "Array type metadata: {}", out);
}

#[test]
fn test_numeric_eval() {
    let out = run(r#"
x = "42"
>> #|x| ¶
"#);
    assert_eq!(out, "42\n");
}

// ─── Char Literals ───────────────────────────────────────────────────

#[test]
fn test_char_literal() {
    let out = run("c = 'A'\n>> c ¶\n");
    assert_eq!(out, "A\n");

    let out = run("c = 'A'\nt = c#?\n>> t ¶\n");
    assert!(out.contains("##'"), "Char type metadata: {}", out);
}

// ─── Complex Programs ────────────────────────────────────────────────

#[test]
fn test_fizzbuzz() {
    let out = run(r#"
@ i:1..15 {
    r15 = i % 15
    r3 = i % 3
    r5 = i % 5
    ? r15 == 0 {
        >> "FizzBuzz"
    } _? r3 == 0 {
        >> "Fizz"
    } _? r5 == 0 {
        >> "Buzz"
    } _ {
        >> i
    }
    >> " "
}
>> ¶
"#);
    assert_eq!(
        out,
        "1 2 Fizz 4 Buzz Fizz 7 8 Fizz Buzz 11 Fizz 13 14 FizzBuzz \n"
    );
}

#[test]
fn test_fibonacci() {
    let out = run(r#"
fib(n) {
    ? n <= 0 { <~ 0 }
    ? n == 1 { <~ 1 }
    <~ fib(n - 1) + fib(n - 2)
}
@ i:0..7 {
    >> fib(i) " "
}
>> ¶
"#);
    assert_eq!(out, "0 1 1 2 3 5 8 13 \n");
}

#[test]
fn test_higher_order_function_map() {
    let out = run(r#"
nums = [1, 2, 3, 4, 5]
doubled = nums$> (x -> x * 2)
>> doubled ¶
"#);
    assert_eq!(out, "[2, 4, 6, 8, 10]\n");
}

#[test]
fn test_higher_order_function_filter() {
    let out = run(r#"
nums = [1, 2, 3, 4, 5, 6]
evens = nums$| (x -> x % 2 == 0)
>> evens ¶
"#);
    assert_eq!(out, "[2, 4, 6]\n");
}

#[test]
fn test_higher_order_function_reduce() {
    let out = run(r#"
nums = [1, 2, 3, 4, 5]
sum = nums$< (0, (acc, x) -> acc + x)
>> sum ¶
"#);
    assert_eq!(out, "15\n");
}

#[test]
fn test_scope_isolation() {
    let out = run(r#"
x = "outer"
? #1 {
    x = "inner"
    >> x ¶
}
>> x ¶
"#);
    assert_eq!(out, "inner\ninner\n");
}

#[test]
fn test_nested_functions() {
    let out = run(r#"
apply(f, x) {
    <~ f(x)
}
inc = x -> x + 1
>> apply(inc, 41) ¶
"#);
    assert_eq!(out, "42\n");
}

#[test]
fn test_complex_match_with_execution() {
    let out = run(r#"
action = "greet"
?? action {
    "greet" => {
        >> "Hello!" ¶
    }
    "bye" => {
        >> "Goodbye!" ¶
    }
    _ => {
        >> "Unknown" ¶
    }
}
"#);
    assert_eq!(out, "Hello!\n");
}

// ─── Register VM Tests (Sprint 4C) ───────────────────────────────────
// Each test mirrors the tree-walker test above but runs through the VM pipeline.

#[test]
fn test_variable_assignment_and_output_vm() {
    let src = r#"
x = 42
>> x ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_constant_declaration_vm() {
    let src = r#"
PI := 3.14
>> PI ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_variable_reassignment_vm() {
    let src = r#"
x = 1
x = 2
>> x ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_string_interpolation_vm() {
    let src = r#"
name = "World"
>> "Hello, {name}!" ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_arithmetic_operations_vm() {
    let src = r#"
a = 2 + 3
b = 10 - 4
c = 3 * 7
d = 15 /! 4
e = 17 % 5
>> a ¶
>> b ¶
>> c ¶
>> d ¶
>> e ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_float_arithmetic_vm() {
    let src = r#"
a = 1.5 + 2.5
b = 10.0 / 3.0
>> a ¶
>> b ¶
"#;
    let out = run_vm(src).expect("VM");
    let lines: Vec<&str> = out.trim().split('\n').collect();
    assert_eq!(lines[0], "4");
    assert!(lines[1].starts_with("3.333"));
}

#[test]
fn test_operator_precedence_vm() {
    let src = r#"
a = 2 + 3 * 4
b = (2 + 3) * 4
>> a ¶
>> b ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_boolean_literals_vm() {
    let src = r#"
>> #1 ¶
>> #0 ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_comparison_operators_vm() {
    let src = r#"
a = 5 > 3
b = 5 < 3
c = 5 == 5
d = 5 <> 3
>> a ¶
>> b ¶
>> c ¶
>> d ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_if_else_vm() {
    let src = r#"
x = 10
? x > 5 {
    >> "big" ¶
} _ {
    >> "small" ¶
}
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_if_else_if_else_vm() {
    let src = r#"
x = 0
? x > 0 {
    >> "positive" ¶
} _? x < 0 {
    >> "negative" ¶
} _ {
    >> "zero" ¶
}
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_match_expression_vm() {
    let src = r#"
score = 85
grade = ?? score {
    90..100 => "A"
    80..89  => "B"
    70..79  => "C"
    _       => "F"
}
>> grade ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_while_loop_vm() {
    let src = r#"
i = 0
@ i < 5 {
    >> i
    i = i + 1
}
>> ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_foreach_loop_vm() {
    let src = r#"
@ item:[10, 20, 30] {
    >> item
    >> " "
}
>> ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_range_loop_vm() {
    let src = r#"
@ i:1..3 {
    >> i " "
}
>> ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_loop_break_vm() {
    let src = r#"
i = 0
@ {
    ? i == 3 { @! }
    >> i
    i = i + 1
}
>> ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_loop_continue_vm() {
    let src = r#"
@ i:0..4 {
    ? i == 2 { @> }
    >> i
}
>> ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_function_declaration_and_call_vm() {
    let src = r#"
add(a, b) {
    <~ a + b
}
result = add(3, 4)
>> result ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_recursive_function_vm() {
    let src = r#"
factorial(n) {
    ? n <= 1 { <~ 1 }
    <~ n * factorial(n - 1)
}
>> factorial(5) ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_lambda_expression_vm() {
    let src = r#"
double = x -> x * 2
>> double(5) ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_lambda_block_vm() {
    let src = r#"
clamp = (x, lo, hi) -> {
    ? x < lo { <~ lo }
    ? x > hi { <~ hi }
    <~ x
}
>> clamp(15, 0, 10) ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_array_operations_vm() {
    let src = r#"
arr = [1, 2, 3]
len1 = arr$#
arr = arr$+ 4
len2 = arr$#
has2 = arr$? 2
has99 = arr$? 99
>> len1 ¶
>> len2 ¶
>> has2 ¶
>> has99 ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_array_indexing_vm() {
    let src = r#"
arr = [10, 20, 30]
>> arr[1] ¶
>> arr[3] ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_array_slice_vm() {
    let src = r#"
arr = [1, 2, 3, 4, 5]
slice = arr$[2..4]
>> slice ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_named_tuple_vm() {
    let src = r#"
person = #(name: "Alice", age: 25)
>> person.name ¶
>> person.age ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_tuple_basic_vm() {
    let src = r#"
pair = (1, "hello")
>> pair[1] ¶
>> pair[2] ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_string_concatenation_vm() {
    let src = r#"
>> "Hello" " " "World" ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_string_auto_convert_concat_vm() {
    let src = r#"
>> "Score: " 95 ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_string_split_vm() {
    let src = r#"
parts = "a,b,c" $/ ','
len = parts$#
>> parts ¶
>> len ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_haskell_style_output_vm() {
    let src = r#"
>> "a" "b" "c" ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_try_catch_basic_vm() {
    let src = r#"
!? {
    arr = [1, 2, 3]
    x = arr[99]
} :! {
    >> "caught error" ¶
}
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_try_finally_vm() {
    let src = r#"
!? {
    >> "try" ¶
} :> {
    >> "finally" ¶
}
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_error_check_vm() {
    let src = r#"
!? {
    arr = [1]
    val = arr[99]
} :! {
    >> "error caught" ¶
}
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_type_metadata_vm() {
    let out = run_vm("x = 42\nt = x#?\n>> t ¶\n").expect("VM");
    assert!(out.starts_with("(###,"), "Int type metadata: {}", out);

    let out = run_vm("x = \"hello\"\nt = x#?\n>> t ¶\n").expect("VM");
    assert!(out.contains("##\""), "String type metadata: {}", out);

    let out = run_vm("x = #1\nt = x#?\n>> t ¶\n").expect("VM");
    assert!(out.contains("##?"), "Bool type metadata: {}", out);

    let out = run_vm("x = [1,2]\nt = x#?\n>> t ¶\n").expect("VM");
    assert!(out.contains("##]"), "Array type metadata: {}", out);
}

#[test]
fn test_numeric_eval_vm() {
    let src = r#"
x = "42"
>> #|x| ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_char_literal_vm() {
    assert_eq!(run_vm("c = 'A'\n>> c ¶\n").expect("VM"), "A\n");
    let out = run_vm("c = 'A'\nt = c#?\n>> t ¶\n").expect("VM");
    assert!(out.contains("##'"), "Char type metadata: {}", out);
}

#[test]
fn test_fizzbuzz_vm() {
    let src = r#"
@ i:1..15 {
    r15 = i % 15
    r3 = i % 3
    r5 = i % 5
    ? r15 == 0 {
        >> "FizzBuzz"
    } _? r3 == 0 {
        >> "Fizz"
    } _? r5 == 0 {
        >> "Buzz"
    } _ {
        >> i
    }
    >> " "
}
>> ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_fibonacci_vm() {
    let src = r#"
fib(n) {
    ? n <= 0 { <~ 0 }
    ? n == 1 { <~ 1 }
    <~ fib(n - 1) + fib(n - 2)
}
@ i:0..7 {
    >> fib(i) " "
}
>> ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_higher_order_function_map_vm() {
    let src = r#"
nums = [1, 2, 3, 4, 5]
doubled = nums$> (x -> x * 2)
>> doubled ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_higher_order_function_filter_vm() {
    let src = r#"
nums = [1, 2, 3, 4, 5, 6]
evens = nums$| (x -> x % 2 == 0)
>> evens ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_higher_order_function_reduce_vm() {
    let src = r#"
nums = [1, 2, 3, 4, 5]
sum = nums$< (0, (acc, x) -> acc + x)
>> sum ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_scope_isolation_vm() {
    let src = r#"
x = "outer"
? #1 {
    x = "inner"
    >> x ¶
}
>> x ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_nested_functions_vm() {
    let src = r#"
apply(f, x) {
    <~ f(x)
}
inc = x -> x + 1
>> apply(inc, 41) ¶
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_complex_match_with_execution_vm() {
    let src = r#"
action = "greet"
?? action {
    "greet" => {
        >> "Hello!" ¶
    }
    "bye" => {
        >> "Goodbye!" ¶
    }
    _ => {
        >> "Unknown" ¶
    }
}
"#;
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

// ══════════════════════════════════════════════════════════════════════════════
// i18n — Multi-numeral system support (Phase 8)
// ══════════════════════════════════════════════════════════════════════════════

// ── Lexer input: Unicode digit literals ──────────────────────────────────────

#[test]
fn test_i18n_devanagari_integer_input() {
    // ४२ (Devanagari) should be identical to 42 after normalization
    let src = "x = ४२\n>> x ¶\n";
    assert_eq!(run(src), "42\n");
}

#[test]
fn test_i18n_arabic_indic_integer_input() {
    // ٤٢ (Arabic-Indic) should normalize to 42
    let src = "x = ٤٢\n>> x ¶\n";
    assert_eq!(run(src), "42\n");
}

#[test]
fn test_i18n_thai_integer_input() {
    // ๑๒๓ (Thai) should normalize to 123
    let src = "x = ๑๒๓\n>> x ¶\n";
    assert_eq!(run(src), "123\n");
}

#[test]
fn test_i18n_devanagari_float_input() {
    // ३.१४ (Devanagari) should normalize to 3.14
    let src = "x = ३.१४\n>> x ¶\n";
    assert_eq!(run(src), "3.14\n");
}

#[test]
fn test_i18n_unicode_arithmetic() {
    // Arithmetic with Unicode digit literals
    let src = "a = ४२\nb = ८\n>> a + b ¶\n>> a - b ¶\n";
    assert_eq!(run(src), "50\n34\n");
}

#[test]
fn test_i18n_mixed_script_lexer_error() {
    // Mixing Devanagari and ASCII digits in one literal must be a lexer error
    let msg = run_lex_err("x = ४2");
    assert!(
        msg.contains("mixed") || msg.contains("script") || msg.contains("block"),
        "unexpected error message: {msg}"
    );
}

// ── Mode-switch token ─────────────────────────────────────────────────────────

#[test]
fn test_i18n_mode_switch_ascii_default() {
    // #09# is a no-op (already ASCII default); output must be ASCII
    let src = "#09#\n>> 42 ¶\n";
    assert_eq!(run(src), "42\n");
}

#[test]
fn test_i18n_mode_switch_devanagari_output_int() {
    // After #०९#, integer output uses Devanagari digits
    let src = "#०९#\n>> 42 ¶\n";
    assert_eq!(run(src), "४२\n");
}

#[test]
fn test_i18n_mode_switch_devanagari_output_zero() {
    let src = "#०९#\n>> 0 ¶\n";
    assert_eq!(run(src), "०\n");
}

#[test]
fn test_i18n_mode_switch_devanagari_output_negative() {
    // Negative sign stays ASCII, digits change
    let src = "#०९#\n>> -7 ¶\n";
    assert_eq!(run(src), "-७\n");
}

#[test]
fn test_i18n_mode_switch_devanagari_output_float() {
    // Float separator stays ASCII, digits change
    let src = "#०९#\n>> 3.14 ¶\n";
    assert_eq!(run(src), "३.१४\n");
}

#[test]
fn test_i18n_mode_switch_devanagari_output_bool() {
    // Booleans output with # prefix in active numeral mode
    let src = "#०९#\n>> #1 ¶\n>> #0 ¶\n";
    assert_eq!(run(src), "#१\n#०\n");
}

#[test]
fn test_i18n_mode_switch_thai_output_int() {
    // After #๐๙#, output uses Thai digits
    let src = "#๐๙#\n>> 123 ¶\n";
    assert_eq!(run(src), "๑๒๓\n");
}

#[test]
fn test_i18n_mode_switch_arabic_indic_output_int() {
    // After #٠٩#, output uses Arabic-Indic digits
    let src = "#٠٩#\n>> 42 ¶\n";
    assert_eq!(run(src), "٤٢\n");
}

// ── Mid-program mode change ───────────────────────────────────────────────────

#[test]
fn test_i18n_mode_change_mid_program() {
    // Switch to Devanagari, then back to ASCII
    let src = "#०९#\n>> 1 ¶\n#09#\n>> 2 ¶\n";
    assert_eq!(run(src), "१\n2\n");
}

#[test]
fn test_i18n_mode_does_not_affect_string_output() {
    // Strings pass through unchanged regardless of numeral mode
    let src = "#०९#\n>> \"hello\" ¶\n";
    assert_eq!(run(src), "hello\n");
}

#[test]
fn test_i18n_unicode_input_devanagari_mode_output() {
    // Input Devanagari digit, activate Devanagari output mode: round-trip
    let src = "#०९#\nx = ४२\n>> x ¶\n";
    assert_eq!(run(src), "४२\n");
}

// ── VM parity ─────────────────────────────────────────────────────────────────

#[test]
fn test_i18n_devanagari_integer_input_vm() {
    let src = "x = ४२\n>> x ¶\n";
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_i18n_mode_switch_devanagari_vm() {
    let src = "#०९#\n>> 42 ¶\n";
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_i18n_mode_change_mid_program_vm() {
    let src = "#०९#\n>> 1 ¶\n#09#\n>> 2 ¶\n";
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_i18n_devanagari_bool_output_vm() {
    let src = "#०९#\n>> #1 ¶\n>> #0 ¶\n";
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

// ── Numeral mode also reaches string-building paths, not just bare >> ────────
//
// #d0d9# used to affect only `>>`'s own per-item formatting. Interpolation,
// juxtaposition (BinaryOp::Concat) and $++ all stringified Int/Float/Bool via
// Value::to_display_string()/to_string_repr(), which has no numeral_mode field
// to read — so a number baked into a composed string (a HUD label, a chat
// message) stayed ASCII even under an active non-ASCII mode. Fixed by routing
// value_to_concat_str, interpolate_string and execute_output_pos through the
// same numeral-aware conversion >> already used.

#[test]
fn test_i18n_mode_affects_interpolation() {
    let src = "#०९#\nx = 42\ny = \"{x}\"\n>> y ¶\n";
    assert_eq!(run(src), "४२\n");
}

#[test]
fn test_i18n_mode_affects_juxtaposition() {
    // "n=" x is BinaryOp::Concat (juxtaposition used as a value), not >>'s own
    // per-item loop — isolates the string-building path from >>'s formatting.
    let src = "#०९#\nx = 42\ny = \"n=\" x\n>> y ¶\n";
    assert_eq!(run(src), "n=४२\n");
}

#[test]
fn test_i18n_mode_affects_concat_build() {
    let src = "#०९#\nx = 42\ny = \"n=\" $++ x\n>> y ¶\n";
    assert_eq!(run(src), "n=४२\n");
}

// >>~ writes straight to the real process stdout (print!/crossterm::execute!),
// bypassing the Interpreter's `self.output` writer that `run()` captures — so
// its content can't be asserted through this in-process harness (pre-existing
// limitation, same as test_output_pos_vm above). Verified manually instead:
// `#⟨0⟩⟨9⟩#\n>>~ (1, 1) > 42\n` under `zymbol run` prints the Devanagari/pIqaD
// digits at the moved cursor position, not "42". The VM-parity test below still
// guards against the two engines diverging.

#[test]
fn test_i18n_mode_interpolation_vm() {
    let src = "#०९#\nx = 42\ny = \"{x}\"\n>> y ¶\n";
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_i18n_mode_juxtaposition_vm() {
    let src = "#०९#\nx = 42\ny = \"n=\" x\n>> y ¶\n";
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_i18n_mode_concat_build_vm() {
    let src = "#०९#\nx = 42\ny = \"n=\" $++ x\n>> y ¶\n";
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_i18n_mode_output_pos_vm() {
    let src = "#०९#\n>>~ (1, 1) > 42\n";
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

// ── The mode reaches inside collections ──────────────────────────────────────
//
// An array of Ints used to print `[1, 2, 3]` under an active mode while the same
// Ints printed on their own came out in the active script: the mode was applied
// at the top level only, so a number reverted to ASCII by the mere fact of
// sitting in a list. Brackets, commas and separators stay ASCII — only digits
// change.

#[test]
fn test_i18n_mode_reaches_array_elements() {
    let src = "#०९#\na = [1, 2, 3]\n>> a ¶\n";
    assert_eq!(run(src), "[१, २, ३]\n");
}

#[test]
fn test_i18n_mode_reaches_tuple_elements() {
    let src = "#०९#\nt = (7, 8)\n>> t ¶\n";
    assert_eq!(run(src), "(७, ८)\n");
}

#[test]
fn test_i18n_mode_reaches_interpolated_array() {
    let src = "#०९#\na = [1, 2]\n>> \"{a}\" ¶\n";
    assert_eq!(run(src), "[१, २]\n");
}

#[test]
fn test_i18n_mode_reaches_array_elements_vm() {
    let src = "#०९#\na = [1, 2, 3]\n>> a ¶\n>> \"{a}\" ¶\nt = (7, 8)\n>> t ¶\n";
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

// ── Numeric casts accept every digit script ──────────────────────────────────
//
// The counterpart of rendering: a program that prints ४२ must also read ४२ back,
// or its own output cannot round-trip through `#.N|`, `#!N|` or `<<###`. `#|…|`
// always normalized; the precision casts did not — and where the tree-walker
// raised an error the VM quietly produced 0.

#[test]
fn test_round_accepts_unicode_digits() {
    assert_eq!(run("x = #.1|\"४२\"|\n>> x ¶\n"), "42\n");
}

#[test]
fn test_trunc_accepts_unicode_digits() {
    assert_eq!(run("x = #!1|\"४२.७८\"|\n>> x ¶\n"), "42.7\n");
}

#[test]
fn test_round_accepts_unicode_digits_vm() {
    let src = "x = #.1|\"४२\"|\n>> x ¶\ny = #!1|\"४२.७८\"|\n>> y ¶\n";
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

#[test]
fn test_round_rejects_non_numeric_string_in_both_engines() {
    let src = "x = #.1|\"abc\"|\n>> x ¶\n";
    assert!(run_err(src).contains("cannot convert string"));
    // The VM used to answer 0 here instead of failing like the tree-walker.
    assert!(run_vm(src).is_err(), "VM accepted a non-numeric string");
}

// ── Ordering comparisons: one rule, every digit script ───────────────────────
//
// `"5" > 5` coerced the ASCII string to a number, but `"४२" > 5` raised
// "cannot compare string with integer" and `"४२" > "९"` fell back to codepoint
// order (#0) where `"10" > "9"` compared numerically (#1). Same operator, same
// shape of operands — a different answer depending on which script wrote the
// digits, which made every script but ASCII second-class. The rule is now one:
// numeric when both sides are numbers (in any script), lexicographic when both
// are text, an error when they mix. The two engines used three different
// implementations of it (`compare_values`, `cmp_direct`, and a per-instruction
// match in the VM's call loop) and disagreed even in ASCII: `"5" > 5` was #1 in
// the VM, `"10" > "9"` was #0.

#[test]
fn test_order_numeric_string_any_script() {
    // 42 > 9 in both scripts, and "10" > "9" is not codepoint order
    assert_eq!(run("? \"१०\" > \"९\" { >> \"#1\" } _ { >> \"#0\" }\n"), "#1");
    assert_eq!(run("? \"10\" > \"9\" { >> \"#1\" } _ { >> \"#0\" }\n"), "#1");
    assert_eq!(run("? \"४२\" > 5 { >> \"#1\" } _ { >> \"#0\" }\n"), "#1");
    assert_eq!(run("? \"5\" > 5 { >> \"#1\" } _ { >> \"#0\" }\n"), "#0");
}

#[test]
fn test_order_non_numeric_strings_stay_lexicographic() {
    assert_eq!(run("? \"abc\" > \"abd\" { >> \"#1\" } _ { >> \"#0\" }\n"), "#0");
}

#[test]
fn test_order_number_against_text_is_an_error() {
    assert!(run_err("? \"abc\" > 5 { >> \"x\" }\n").contains("cannot compare"));
}

#[test]
fn test_order_rule_is_identical_in_both_engines() {
    let src = "\
? \"5\" > 5 { >> \"a1\" } _ { >> \"a0\" } ¶
? \"10\" > \"9\" { >> \"b1\" } _ { >> \"b0\" } ¶
? \"१०\" > \"९\" { >> \"c1\" } _ { >> \"c0\" } ¶
? \"४२\" > 5 { >> \"d1\" } _ { >> \"d0\" } ¶
? \"१.५\" > \"१.४\" { >> \"e1\" } _ { >> \"e0\" } ¶
? \"abc\" > \"abd\" { >> \"f1\" } _ { >> \"f0\" } ¶
? 'a' > 'b' { >> \"g1\" } _ { >> \"g0\" } ¶
";
    assert_eq!(run_vm(src).expect("VM"), run(src));
}

// ── Multi-dimensional indexing (index_nav) ────────────────────────────────

#[test]
fn test_deep_index_2d() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\n>> matriz[2>3] ¶\n";
    assert_eq!(run(src), "6\n");
}

#[test]
fn test_deep_index_3d() {
    let src = "cubo = [[[1,2],[3,4]], [[5,6],[7,8]]]\n>> cubo[1>2>1] ¶\n";
    assert_eq!(run(src), "3\n");
}

#[test]
fn test_deep_index_computed() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\na = 2\nb = 3\n>> matriz[(a)>(b)] ¶\n";
    assert_eq!(run(src), "6\n");
}

#[test]
fn test_flat_extract_single_wrapped() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\n>> matriz[[2>3]] ¶\n";
    assert_eq!(run(src), "[6]\n");
}

#[test]
fn test_flat_extract_multiple_paths() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\n>> matriz[1>1 ; 2>3 ; 3>2] ¶\n";
    assert_eq!(run(src), "[1, 6, 8]\n");
}

#[test]
fn test_structured_extract_single_paths() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\n>> matriz[[1>1] ; [2>3] ; [3>2]] ¶\n";
    assert_eq!(run(src), "[[1], [6], [8]]\n");
}

#[test]
fn test_structured_extract_multi_per_group() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\n>> matriz[[1>1, 1>3] ; [3>1, 3>3]] ¶\n";
    assert_eq!(run(src), "[[1, 3], [7, 9]]\n");
}

#[test]
fn test_range_col_last_step() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\n>> matriz[[1>2..3] ; [2>2..3]] ¶\n";
    assert_eq!(run(src), "[[2, 3], [5, 6]]\n");
}

#[test]
fn test_range_row_intermediate_step() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\n>> matriz[[1..2>2] ; [2..3>3]] ¶\n";
    assert_eq!(run(src), "[[2, 5], [6, 9]]\n");
}

#[test]
fn test_matrix_reconstruct() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\n>> matriz[[1>1..3] ; [2>1..3] ; [3>1..3]] ¶\n";
    assert_eq!(run(src), "[[1, 2, 3], [4, 5, 6], [7, 8, 9]]\n");
}

#[test]
fn test_deep_index_negative() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\n>> matriz[-1>-1] ¶\n";
    assert_eq!(run(src), "9\n");
}

#[test]
fn test_backward_compat_1d_unchanged() {
    // Single-index form must still work as before
    let src = "arr = [10, 20, 30]\n>> arr[2] ¶\n";
    assert_eq!(run(src), "20\n");
}

// ── VM variants for scalar nav-index ─────────────────────────────────────────

#[test]
fn test_deep_index_2d_vm() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\n>> matriz[2>3] ¶\n";
    assert_eq!(run_vm(src).unwrap(), "6\n");
}

#[test]
fn test_deep_index_3d_vm() {
    let src = "cubo = [[[1,2],[3,4]], [[5,6],[7,8]]]\n>> cubo[1>2>1] ¶\n";
    assert_eq!(run_vm(src).unwrap(), "3\n");
}

#[test]
fn test_deep_index_computed_vm() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\na = 2\nb = 3\n>> matriz[(a)>(b)] ¶\n";
    assert_eq!(run_vm(src).unwrap(), "6\n");
}

#[test]
fn test_flat_extract_multiple_paths_vm() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\n>> matriz[1>1 ; 2>3 ; 3>2] ¶\n";
    assert_eq!(run_vm(src).unwrap(), "[1, 6, 8]\n");
}

#[test]
fn test_structured_extract_multi_per_group_vm() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\n>> matriz[[1>1, 1>3] ; [3>1, 3>3]] ¶\n";
    assert_eq!(run_vm(src).unwrap(), "[[1, 3], [7, 9]]\n");
}

#[test]
fn test_deep_index_negative_vm() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\n>> matriz[-1>-1] ¶\n";
    assert_eq!(run_vm(src).unwrap(), "9\n");
}

#[test]
fn test_range_col_vm() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\n>> matriz[[1>2..3] ; [2>2..3]] ¶\n";
    assert_eq!(run_vm(src).unwrap(), "[[2, 3], [5, 6]]\n");
}

#[test]
fn test_range_row_vm() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\n>> matriz[[1..2>2] ; [2..3>3]] ¶\n";
    assert_eq!(run_vm(src).unwrap(), "[[2, 5], [6, 9]]\n");
}

#[test]
fn test_matrix_reconstruct_vm() {
    let src = "matriz = [[1,2,3], [4,5,6], [7,8,9]]\n>> matriz[[1>1..3] ; [2>1..3] ; [3>1..3]] ¶\n";
    assert_eq!(run_vm(src).unwrap(), "[[1, 2, 3], [4, 5, 6], [7, 8, 9]]\n");
}

// ── Complex data tests ────────────────────────────────────────────────────────

const CUBO3: &str = "cubo = [[[1,2,3],[4,5,6],[7,8,9]],[[10,11,12],[13,14,15],[16,17,18]],[[19,20,21],[22,23,24],[25,26,27]]]\n";
const CUBO2: &str = "cubo = [[[1,2,3],[4,5,6],[7,8,9]],[[10,11,12],[13,14,15],[16,17,18]]]\n";

#[test]
fn test_3d_scalar() {
    assert_eq!(run(&format!("{CUBO3}>> cubo[2>3>1] ¶\n")), "16\n");
}
#[test]
fn test_3d_flat_diagonal() {
    assert_eq!(run(&format!("{CUBO3}>> cubo[1>1>1 ; 2>2>2 ; 3>3>3] ¶\n")), "[1, 14, 27]\n");
}
#[test]
fn test_3d_range_last_step() {
    assert_eq!(run(&format!("{CUBO3}>> cubo[[1>2>1..3]] ¶\n")), "[4, 5, 6]\n");
}
#[test]
fn test_3d_range_middle_step() {
    assert_eq!(run(&format!("{CUBO3}>> cubo[1>1..3>2] ¶\n")), "[2, 5, 8]\n");
}
#[test]
fn test_3d_structured_groups() {
    assert_eq!(run(&format!("{CUBO3}>> cubo[[1>1>1..3] ; [3>3>1..3]] ¶\n")), "[[1, 2, 3], [25, 26, 27]]\n");
}
#[test]
fn test_3d_column_across_rows() {
    assert_eq!(run(&format!("{CUBO3}>> cubo[2>1..3>1] ¶\n")), "[10, 13, 16]\n");
}
#[test]
fn test_nested_double_range() {
    assert_eq!(run(&format!("{CUBO2}>> cubo[1..2>1..2] ¶\n")), "[[1, 2, 3], [4, 5, 6], [10, 11, 12], [13, 14, 15]]\n");
}
#[test]
fn test_nested_range_rows_as_values() {
    assert_eq!(run(&format!("{CUBO2}>> cubo[[1>2..3] ; [2>2..3]] ¶\n")), "[[[4, 5, 6], [7, 8, 9]], [[13, 14, 15], [16, 17, 18]]]\n");
}
#[test]
fn test_depth4_scalar() {
    let src = "tensor=[[ [[1,2],[3,4]],[[5,6],[7,8]] ],[[ [9,10],[11,12]],[[13,14],[15,16]]]]\n>> tensor[2>1>2>1] ¶\n";
    assert_eq!(run(src), "11\n");
}
#[test]
fn test_depth4_range_last() {
    let src = "tensor=[[ [[1,2],[3,4]],[[5,6],[7,8]] ],[[ [9,10],[11,12]],[[13,14],[15,16]]]]\n>> tensor[1>2>1>1..2] ¶\n";
    assert_eq!(run(src), "[5, 6]\n");
}
#[test]
fn test_jagged_scalar() {
    let src = "datos = [[10], [20, 21], [30, 31, 32]]\n>> datos[2>2] ¶\n";
    assert_eq!(run(src), "21\n");
}
#[test]
fn test_jagged_flat_first_of_each_row() {
    let src = "datos = [[10], [20, 21], [30, 31, 32]]\n>> datos[1>1 ; 2>1 ; 3>1] ¶\n";
    assert_eq!(run(src), "[10, 20, 30]\n");
}
#[test]
fn test_computed_range_var_bounds() {
    let src = "m = [[1,2,3,4],[5,6,7,8],[9,10,11,12],[13,14,15,16]]\ninicio=2\nfin=4\n>> m[1>inicio..fin] ¶\n";
    assert_eq!(run(src), "[2, 3, 4]\n");
}
#[test]
fn test_computed_structured_expr() {
    let src = "m = [[1,2,3,4],[5,6,7,8],[9,10,11,12],[13,14,15,16]]\nmitad=2\n>> m[[1>1..(mitad)] ; [(mitad+1)>1..(mitad)]] ¶\n";
    assert_eq!(run(src), "[[1, 2], [9, 10]]\n");
}

// ── VM variants of complex tests ──────────────────────────────────────────────

#[test]
fn test_3d_scalar_vm() {
    assert_eq!(run_vm(&format!("{CUBO3}>> cubo[2>3>1] ¶\n")).unwrap(), "16\n");
}
#[test]
fn test_3d_range_middle_step_vm() {
    assert_eq!(run_vm(&format!("{CUBO3}>> cubo[1>1..3>2] ¶\n")).unwrap(), "[2, 5, 8]\n");
}
#[test]
fn test_3d_structured_groups_vm() {
    assert_eq!(run_vm(&format!("{CUBO3}>> cubo[[1>1>1..3] ; [3>3>1..3]] ¶\n")).unwrap(), "[[1, 2, 3], [25, 26, 27]]\n");
}
#[test]
fn test_nested_double_range_vm() {
    assert_eq!(run_vm(&format!("{CUBO2}>> cubo[1..2>1..2] ¶\n")).unwrap(), "[[1, 2, 3], [4, 5, 6], [10, 11, 12], [13, 14, 15]]\n");
}
#[test]
fn test_depth4_range_last_vm() {
    let src = "tensor=[[ [[1,2],[3,4]],[[5,6],[7,8]] ],[[ [9,10],[11,12]],[[13,14],[15,16]]]]\n>> tensor[1>2>1>1..2] ¶\n";
    assert_eq!(run_vm(src).unwrap(), "[5, 6]\n");
}
#[test]
fn test_computed_range_var_bounds_vm() {
    let src = "m = [[1,2,3,4],[5,6,7,8],[9,10,11,12],[13,14,15,16]]\ninicio=2\nfin=4\n>> m[1>inicio..fin] ¶\n";
    assert_eq!(run_vm(src).unwrap(), "[2, 3, 4]\n");
}

// ── TUI primitives: TW tests ──────────────────────────────────────────────────

#[test]
fn test_sleep_zero() {
    let src = "@~ 0\n>> \"ok\" ¶\n";
    assert_eq!(run(src), "ok\n");
}

#[test]
fn test_terminal_size_type() {
    // >>? returns a (rows, cols) tuple; both must be positive integers
    let src = "(H, W) = >>?\n>> (H > 0) ¶\n>> (W > 0) ¶\n";
    assert_eq!(run(src), "#1\n#1\n");
}

// ── TUI primitives: VM parity tests ──────────────────────────────────────────

#[test]
fn test_sleep_zero_vm() {
    let src = "@~ 0\n>> \"ok\" ¶\n";
    assert_eq!(run_vm(src).expect("VM sleep"), run(src));
}

#[test]
fn test_clear_screen_vm() {
    // >>! produces ANSI escape sequences; TW == VM output must match
    let src = ">>!\n>> \"after\" ¶\n";
    assert_eq!(run_vm(src).expect("VM clear"), run(src));
}

#[test]
fn test_terminal_size_vm() {
    // Both pipelines should return the same (rows, cols) tuple
    let src = "(H, W) = >>?\n>> H ¶\n>> W ¶\n";
    assert_eq!(run_vm(src).expect("VM terminal size"), run(src));
}

#[test]
fn test_output_pos_vm() {
    // >>~ produces ANSI cursor-move escape; TW == VM output must match
    let src = ">>~ (1, 1) > \"x\"\n";
    assert_eq!(run_vm(src).expect("VM outputpos"), run(src));
}

// ── v0.0.5: Feature 9 — String repeat ($*) ───────────────────────────────────

#[test]
fn test_string_repeat_basic() {
    assert_eq!(run(">> \"ab\" $* 3 ¶\n"), "ababab\n");
}

#[test]
fn test_string_repeat_one() {
    assert_eq!(run(">> \"xy\" $* 1 ¶\n"), "xy\n");
}

#[test]
fn test_string_repeat_zero() {
    assert_eq!(run(">> \"|\" (\"x\" $* 0) \"|\" ¶\n"), "||\n");
}

#[test]
fn test_string_repeat_with_variable() {
    assert_eq!(run("n = 3\n>> \"-\" $* n ¶\n"), "---\n");
}

#[test]
fn test_string_repeat_multichar() {
    assert_eq!(run(">> \"ab\" $* 3 ¶\n"), "ababab\n");
}

// ── v0.0.5: Feature 8 — Hot definition (°) ───────────────────────────────────

#[test]
fn test_hot_def_postfix_accumulates() {
    // total° += i — postfix anchors to nearest @ scope; completes cleanly inside loop
    let src = "@ i:[1, 2, 3, 4] { total° += i }\n>> \"ok\" ¶\n";
    assert_eq!(run(src), "ok\n");
}

#[test]
fn test_hot_def_prefix_survives_loop() {
    // °total — anchors ABOVE the loop; survives and is visible after loop ends
    let src = "@ i:[10, 20, 30] { °total += i }\n>> total ¶\n";
    assert_eq!(run(src), "60\n");
}

#[test]
fn test_hot_def_array_append() {
    // °nums = °nums$+ i — collects into list; anchors above loop; survives loop end
    let src = "@ i:[1, 2, 3] { °nums = °nums$+ i }\n>> nums ¶\n";
    assert_eq!(run(src), "[1, 2, 3]\n");
}

#[test]
fn test_hot_def_mul_div_neutral() {
    // °prod *= i — prefix anchors above loop; neutral for *= is 1; 1..4 = [1,2,3,4]
    let src = "@ i:1..4 { °prod *= i }\n>> prod ¶\n";
    assert_eq!(run(src), "24\n");
}

// ── v0.0.5: Feature 1 — Sleep (@~) ───────────────────────────────────────────

#[test]
fn test_sleep_negative_error() {
    let err = run_err("@~ -1\n");
    assert!(err.contains("non-negative") || err.contains("negative"),
        "expected 'non-negative' in error, got: {err}");
}
