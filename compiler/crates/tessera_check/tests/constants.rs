//! Exercise folding through the same parser and checker used by the backends.

use tessera_check::{check, CheckError, ConstValue as V, Program, Type};

fn checked(src: &str) -> (Program, Vec<CheckError>) {
    let (module, errors) = tessera_parser::parse(src);
    assert!(errors.is_empty(), "{src}\n{errors:?}");
    check(&module)
}

fn program(src: &str) -> Program {
    let (program, errors) = checked(src);
    assert!(errors.is_empty(), "{src}\n{errors:?}");
    program
}

fn global<'a>(p: &'a Program, name: &str) -> &'a V {
    &p.globals.iter().find(|g| g.0 == name).expect(name).2
}

fn reject(src: &str, reason: &str) {
    let (_, errors) = checked(src);
    assert!(
        errors.iter().any(|e| e.message.contains(reason)),
        "expected `{reason}` in diagnostics for {src}\n{errors:?}"
    );
}

#[test]
fn direct_const_calls_work_in_array_types_and_repeats() {
    let p = program(
        "type Size = i64;
         const fn size(x: Size) -> Size { x * 2 }
         type Row = [u8; size(2)];
         fn make() -> [u8; size(2)] {
             let result: Row = [3; size(2)];
             result
         }",
    );
    assert!(matches!(p.funcs[1].ret, Type::Array { len: 4, .. }));
    reject("fn f() { let a = [3; now_ms()]; }", "compile-time");
}

#[test]
fn forward_references_enums_and_computed_lengths() {
    let p = program(
        "static INDEX: Color = Color::Last;
         enum Color { Zero, First = OFFSET + 1, Last }
         const OFFSET = BASE << 1;
         const BASE = 2;
         struct Row { cells: [u8; OFFSET * 2 + 1] }
         static DATA: [i64; Color::Last - 3] = [Color::Zero, Color::First, Color::Last];",
    );
    assert_eq!(global(&p, "INDEX"), &V::Int(6));
    assert_eq!(
        global(&p, "DATA"),
        &V::Array(vec![V::Int(0), V::Int(5), V::Int(6)])
    );
    assert!(matches!(
        p.structs[0].fields[0].1,
        Type::Array { len: 9, .. }
    ));
}

#[test]
fn narrow_values_before_reuse_and_preserve_large_repeats() {
    let p = program(
        "type Byte = u8;
         const N = 300_000;
         const SMALL: [Byte; 3] = [0xff, -1, 258];
         static ONE: i64 = (SMALL[0] as i64) + SMALL[2];
         static T: [i8; N] = [SMALL[1]; N];
         static ZERO: [u64; N] = [0; N];
         static PAIRS: [[Byte; 2]; 2] = [[256, -2]; 2];",
    );
    assert_eq!(global(&p, "ONE"), &V::Int(257));
    assert_eq!(global(&p, "T"), &V::Repeat(Box::new(V::Int(-1)), 300_000));
    assert_eq!(global(&p, "ZERO"), &V::Repeat(Box::new(V::Int(0)), 300_000));
    assert_eq!(
        global(&p, "PAIRS"),
        &V::Repeat(Box::new(V::Array(vec![V::Int(0), V::Int(254)])), 2)
    );
}

#[test]
fn scalars_preserve_signedness_rounding_and_short_circuiting() {
    let p = program(
        r#"const MASK: u64 = 0xffff_ffff_ffff_ffff;
           const TINY: f32 = 0.1;
           const TEXT = "a\nβ";
           static HALF: u64 = MASK >> 1;
           static WRAP: u64 = MASK * MASK;
           static DIV: i64 = (-9223372036854775808) / -1;
           static COUNT: i64 = popcount(MASK) + ctz(8) + clz(0);
           static OK: bool = !(MASK == 0) && (true || 1 / 0 == 1);
           static ROUNDED: f64 = TINY as f64;
           static SCORE: i64 = (-1.25 * 4.0) as i64;
           static LABEL: str = TEXT;
           static BYTE: i64 = TEXT[1] + len(TEXT);"#,
    );
    assert_eq!(global(&p, "HALF"), &V::Int(i64::MAX as i128));
    assert_eq!(global(&p, "WRAP"), &V::Int(1));
    assert_eq!(global(&p, "DIV"), &V::Int(i64::MIN as i128));
    assert_eq!(global(&p, "COUNT"), &V::Int(131));
    assert_eq!(global(&p, "OK"), &V::Bool(true));
    assert_eq!(global(&p, "ROUNDED"), &V::Float(0.1f32 as f64));
    assert_eq!(global(&p, "SCORE"), &V::Int(-5));
    assert_eq!(global(&p, "LABEL"), &V::Str("a\nβ".into()));
    assert_eq!(global(&p, "BYTE"), &V::Int(14));
}

#[test]
fn const_fn_builds_a_table_and_propagates_early_returns() {
    let p = program(
        "const N = 6;
         const fn fact(n: i64) -> i64 {
             if n < 2 { return 1; }
             return n * fact(n - 1);
         }
         const fn build() -> [u8; N] {
             var table: [u8; N] = [0; N];
             for i in 0..N {
                 if i == 1 { continue; }
                 table[i] = fact(i) as u8;
                 table[i] += 1;
             }
             var j = 0;
             while j < N {
                 if table[j] == 0 { table[j] = 250; break; }
                 j += 1;
             }
             return table;
         }
         const TABLE = build();
         static OUT: [u8; N] = TABLE;",
    );
    assert_eq!(
        global(&p, "OUT"),
        &V::Array(
            vec![2, 250, 3, 7, 25, 121]
                .into_iter()
                .map(V::Int)
                .collect()
        )
    );
}

#[test]
fn declared_return_type_guides_arrays_even_in_nested_returns() {
    let p = program(
        "const fn empty() -> [bool; 0] { return []; }
         const fn pair(wide: bool) -> [i64; 2] {
             if wide { return [1 as u8, 257]; }
             [0; 2]
         }
         static EMPTY: [bool; 0] = empty();
         static PAIR: [i64; 2] = pair(true);",
    );
    assert_eq!(global(&p, "EMPTY"), &V::Array(Vec::new()));
    assert_eq!(global(&p, "PAIR"), &V::Array(vec![V::Int(1), V::Int(257)]));
}

#[test]
fn blocks_and_calls_have_lexical_scope() {
    let p = program(
        "const OUTER = 10;
         const fn read() -> i64 { OUTER }
         const fn make(n: i64) -> i64 {
             var x = n;
             { let n = 1; x += n; }
             let OUTER = 100;
             loop { if x > 3 { return x + read(); } x += 1; }
         }
         static RESULT: i64 = make(2);",
    );
    assert_eq!(global(&p, "RESULT"), &V::Int(14));
}

#[test]
fn nested_writes_only_change_the_local_copy() {
    let p = program(
        "const BASE: [[u8; 2]; 2] = [[7; 2]; 2];
         const fn update(a: [[u8; 2]; 2]) -> [[u8; 2]; 2] {
             a[1][0] += 250;
             a
         }
         static RESULT: [[u8; 2]; 2] = update(BASE);
         static ORIGINAL: u8 = BASE[1][0];
         static WIDTH: i64 = len(BASE[1]);",
    );
    assert_eq!(global(&p, "ORIGINAL"), &V::Int(7));
    assert_eq!(global(&p, "WIDTH"), &V::Int(2));
    assert_eq!(
        global(&p, "RESULT"),
        &V::Array(vec![
            V::Repeat(Box::new(V::Int(7)), 2),
            V::Array(vec![V::Int(1), V::Int(7)]),
        ])
    );
}

#[test]
fn pure_bit_and_string_operations_fold_in_initializers() {
    let p = program(
        r#"
        const BITS = pext(pdep(11, 85), 85);
        static PRODUCT: u64 = clmul(rotl(rotr(3, 7), 7), 3);
        static LABEL: str = substr("AX", 0, 1) + int_str(BITS);
        static SAME: bool = concat("A", "11") == "A11";
    "#,
    );
    assert_eq!(global(&p, "PRODUCT"), &V::Int(5));
    assert_eq!(global(&p, "LABEL"), &V::Str("A11".into()));
    assert_eq!(global(&p, "SAME"), &V::Bool(true));
}

#[test]
fn rejects_invalid_dependencies_and_impure_calls() {
    reject("const X = Y; const Y = X;", "cyclic");
    reject("enum Cycle { X = Cycle::Y, Y }", "cyclic");
    reject("const X = MISSING;", "MISSING");
    reject("const X = now_ms();", "now_ms");
    reject(
        "fn read() -> i64 { return 7; } const X = read();",
        "const fn",
    );
    reject("static G: i64 = 42; const X = G;", "static");
    reject(
        "static G: i64 = 42; const fn f() -> i64 { G += 1; return 0; } const X = f();",
        "G",
    );
    reject(
        "const fn f(x: i64) -> i64 { return x; } const X = f();",
        "argument",
    );
    reject("const X = popcount();", "argument");
    reject(
        "const fn unused() -> i64 { if false { putc(65); } 1 }",
        "putc",
    );
    reject("const X = true || now_ms() > 0;", "now_ms");
    reject(
        "static G: i64 = 0; const fn f() -> i64 { if false { G = 1; } 2 }",
        "G",
    );
}

#[test]
fn rejects_malformed_values_without_panicking() {
    for (src, reason) in [
        ("const X = 5 / 0;", "zero"),
        ("const X = 5 % 0;", "zero"),
        ("const X = 1.0 / 0.0;", "zero"),
        ("const X: Missing = 1;", "Missing"),
        ("const X: bool = 1;", "bool"),
        ("const X = 2 + false;", "bool"),
        ("const X: [bool; 2] = [1; 2];", "bool"),
        ("static X: [u8; 3] = [1, 2];", "length"),
        ("const X = [0; -1];", "length"),
        ("const X = [7; 0][0];", "bounds"),
        ("const X = { var t = [0; 1]; t[-1] = 1; t };", "bounds"),
        ("const X = { let n = 2; n += 1; n };", "immutable"),
        (
            "const X = { var a = [0; 1000000000]; a[1] = 1; a };",
            "limit",
        ),
        ("const X = [];", "empty array"),
        ("const X = if true { 3 };", "value"),
        (
            "const X = 9999999999999999999999999999999999999999;",
            "range",
        ),
    ] {
        reject(src, reason);
    }
}

#[test]
fn errors_point_to_the_item_that_failed() {
    let src = "const X = fail(0); const fn fail(x: i64) -> i64 { return 1 / x; }";
    let (_, errors) = checked(src);
    let error = errors
        .iter()
        .find(|e| e.message.contains("zero"))
        .expect("division by zero");
    assert_eq!(error.item_index, Some(1));
    assert_eq!(&src[error.span.lo..error.span.hi], "1 / x");
}

#[test]
fn runaway_calls_and_empty_loops_have_limits() {
    reject(
        "const fn f() -> i64 { return f(); } const X = f();",
        "limit",
    );
    reject("const fn f() -> i64 { loop {} } const X = f();", "limit");
}
