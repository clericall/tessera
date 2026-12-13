use tessera_check::{check, CheckError, Expr, ExprKind, HUn, Program, StmtKind, Type};

fn checked(src: &str) -> (Program, Vec<CheckError>) {
    let (module, errors) = tessera_parser::parse(src);
    assert!(errors.is_empty(), "{src}\n{errors:?}");
    check(&module)
}

fn ok(src: &str) -> Program {
    let (program, errors) = checked(src);
    assert!(errors.is_empty(), "{src}\n{errors:?}");
    program
}

fn invalid(src: &str) {
    let (_, errors) = checked(src);
    assert!(!errors.is_empty(), "unexpectedly accepted {src}");
}

#[test]
fn string_operators_lower_to_builtin_calls() {
    let program = ok(r#"
        fn join(a: str, b: str) -> str { a + b }
        fn equal(a: str) -> bool { a == "GET" }
        fn different(a: str) -> bool { a != "/health" }
        fn show() { print_str("path " + arg(0)); }
    "#);
    let tail = |i: usize| program.funcs[i].body.tail.as_deref().unwrap();
    let check_call = |expr: &Expr, name: &str, ty: Type| {
        let ExprKind::Call { func, args } = &expr.kind else {
            panic!("{expr:?}")
        };
        assert_eq!(func, name);
        assert_eq!(expr.ty, ty);
        assert_eq!(args.len(), 2);
        assert!(args.iter().all(|arg| arg.ty == Type::Str));
    };
    check_call(tail(0), "concat", Type::Str);
    check_call(tail(1), "str_eq", Type::Bool);
    let ExprKind::Unary { op: HUn::Not, expr } = &tail(2).kind else {
        panic!("{:?}", tail(2))
    };
    check_call(expr, "str_eq", Type::Bool);
    invalid(r#"fn f() { "a" + 3; }"#);
    invalid(r#"fn f() { "a" != true; }"#);
    invalid(r#"fn f() { "a" < "b"; }"#);
}

#[test]
fn calls_assignments_and_returns_require_compatible_types() {
    for src in [
        "fn id(x: i64) -> i64 { x } fn f() { id(false); }",
        "fn id(x: i64) -> i64 { x } fn f() { id(); }",
        "fn f() { var x: i64 = false; }",
        "fn f() { var x = false; x = 0; }",
        "fn f() { var x: f32 = 1.0; x += 1; }",
        "fn f() { return 2; }",
        "fn f() { true }",
        "fn f() -> i64 { return; }",
        "fn f() -> i64 { return false; }",
        "fn f() -> i64 { true }",
        "fn f() -> i64 { let n = 2; }",
        "fn f(x: bool) -> i64 { if x { return 1; } }",
        "fn f(x: bool) -> i64 { if x { 1 } else { false } }",
        "fn f(x: bool) { let a = if x { 1 } else { true }; }",
        "fn f(x: bool) { let a = if x { 1 }; }",
        "fn f() -> i64 { loop { break; } }",
        "const fn f() -> i64 { return true; }",
    ] {
        invalid(src);
    }
}

#[test]
fn conversions_preserve_operand_types() {
    let p = ok(r#"
        fn id(x: i32) -> i32 { x }
        fn f(a: u64) -> i64 { var b: i32 = a; b = a; return id(a); }
        fn g(a: f64) -> f32 { -a }
    "#);
    let cast = |e: &Expr, source: Type, target: Type| {
        let ExprKind::Cast { expr, ty } = &e.kind else {
            panic!("expected cast, found {e:?}")
        };
        assert_eq!(expr.ty, source);
        assert_eq!(*ty, target);
        assert_eq!(e.ty, target);
    };
    let stmts = &p.funcs[1].body.stmts;
    let StmtKind::Let {
        init: Some(init), ..
    } = &stmts[0].kind
    else {
        panic!()
    };
    cast(init, Type::u64(), Type::i32());
    let StmtKind::Expr(Expr {
        kind: ExprKind::Assign { value, .. },
        ..
    }) = &stmts[1].kind
    else {
        panic!()
    };
    cast(value, Type::u64(), Type::i32());
    let StmtKind::Return(Some(ret)) = &stmts[2].kind else {
        panic!()
    };
    cast(ret, Type::i32(), Type::i64());
    let ExprKind::Cast { expr, .. } = &ret.kind else {
        panic!()
    };
    let ExprKind::Call { args, .. } = &expr.kind else {
        panic!()
    };
    cast(&args[0], Type::u64(), Type::i32());
    cast(p.funcs[2].body.tail.as_ref().unwrap(), Type::F64, Type::F32);
}

#[test]
fn blocks_and_if_branches_keep_their_tail_values() {
    let p = ok(r#"
        fn choose(a: bool, b: bool, x: i32) -> i64 {
            let n = { let t = 1; t + 1 };
            if a { x } else if b { n } else { 0 }
        }
        fn explicit(a: bool) -> i64 { if a { return 1; } else { return 2; } }
        fn mixed(a: bool) -> i64 { if a { return 1; } else { 2 } }
        fn float(a: bool) -> f32 { { if a { -0.5 } else { -1.0 } } }
    "#);
    let body = &p.funcs[0].body;
    let tail = body.tail.as_ref().unwrap();
    assert_eq!(tail.ty, Type::i64());
    let ExprKind::If {
        then,
        els: Some(els),
        ..
    } = &tail.kind
    else {
        panic!()
    };
    assert!(matches!(
        then.tail.as_ref().unwrap().kind,
        ExprKind::Cast { .. }
    ));
    assert!(matches!(
        els.tail.as_ref().unwrap().kind,
        ExprKind::If { .. }
    ));
}

#[test]
fn aggregate_shapes_elements_fields_and_indices_are_checked() {
    for src in [
        "fn f() { let a: [i64; 2] = [0; 3]; }",
        "fn f() { let a: [i64; 2] = [true; 2]; }",
        "fn f() { let a = [1, false]; }",
        "fn f() { let a = [1, 2]; a[false]; }",
        "fn f() { var a = [1, 2]; a[1.5] = 2; }",
        "fn f(a: [i64; 1]) { a[0] = false; }",
        "fn f(a: [i64; 2]) {} fn g() { f([1]); }",
        "fn f(a: [i64; 2]) {} fn g(b: [i32; 2]) { f(b); }",
        "struct S { x: bool } fn f() { S { x: 1 }; }",
        "struct S { x: bool } fn f() { S { x: true, x: false }; }",
        "struct S { x: bool } fn f() { S {}; }",
        "struct S { x: bool } fn f() { S { y: true }; }",
        "struct S { x: bool } fn f(s: S) { s.x = 1; }",
        "struct S { x: bool } struct R { x: bool } fn f(s: S) -> R { s }",
        "fn f(a: [i64; false]) {}",
        "fn f() { let a = [1; -1]; }",
    ] {
        invalid(src);
    }
    ok("fn f(a: [[u64; 3]; 2]) -> i64 { len(a) + len(a[1]) }");
}

#[test]
fn numeric_and_boolean_operators_are_distinct() {
    ok("fn f(a: bool, b: bool) -> bool { a == b || (!a && a != b) }");
    ok("fn f(x: f32) -> f64 { -x + -2.5 }");
    for body in [
        "1 && true;",
        "false || 0;",
        "!2;",
        "true < false;",
        "true == 0;",
        "-true;",
        "~1.0;",
        "2.0 << 1.0;",
        "2.0 & 1.0;",
        "1 + 1.0;",
        "1.0 % 2.0;",
        "true + false;",
        "var x = 1.0; x |= 2.0;",
        "var b = true; b += true;",
        "if 2 { return; }",
        "while 1 { break; }",
        "for x in 0..false { break; }",
        "for x in 1 { break; }",
    ] {
        invalid(&format!("fn f() {{ {body} }}"));
    }
}

#[test]
fn mutation_respects_scopes_and_loop_control() {
    ok("fn f(a: [i64; 2]) { a[0] += 1; let x = 1; { var x = 2; x += 1; } }");
    ok("fn f() { loop { break; } while false { continue; } for i in 0..2 { if i == 1 { break; } } }");
    for src in [
        "fn f() { let x = 1; x += 1; }",
        "struct S { a: [i64; 1] } fn f() { let s = S { a: [1] }; s.a[0] = 2; }",
        "fn f() { break; }",
        "fn f() { loop { break; } continue; }",
        "const X: i64 = 7; fn f() { X = 4; }",
        "const X: [i64; 1] = [1]; fn f() { X[0] = 4; }",
        "enum E { A } fn f() { E::A = 3; }",
    ] {
        invalid(src);
    }
}

#[test]
fn aliases_resolve_forward_and_cycles_are_rejected() {
    ok(r#"
        type Board = [Square; N]; type Square = Cell; type Piece = Kind;
        const N = 2; enum Kind { Empty, King } struct Cell { piece: Piece }
        fn board() -> Board { [Square { piece: Kind::King }; N] }
    "#);
    for src in [
        "type A = [B; 3]; type B = A;",
        "struct Bad { x: Bad }",
        "type Cells = [Cell; 2]; struct Cell { inner: Cells }",
        "struct A { b: B } struct B { a: A }",
        "fn f(a: Missing) {}",
        "fn f() -> Missing { 0 }",
        "struct S { x: [Missing; 2] }",
        "type T = [Missing; 1];",
        "enum E { A } fn f() -> E { E::B }",
    ] {
        invalid(src);
    }
    let (_, errors) = checked("type A = B; type B = Missing;");
    assert!(errors.iter().any(|e| e.message.contains("Missing")));
    assert!(!errors.iter().any(|e| e.message.contains("cyclic")));
}

#[test]
fn duplicate_names_are_diagnostics_even_for_different_arities() {
    for src in [
        "fn f() {} fn f(a: bool) {}",
        "fn f(a: i64, a: bool) {}",
        "fn f() { let x = 1; var x = true; }",
        "fn now_ms() {}",
        "struct A { x: bool, x: i64 }",
        "struct A {} type A = i64;",
        "enum Color { Red, Red }",
        "type A = u64; type A = i64;",
        "const A = 1; static A: i64 = 2;",
        "static f: i64 = 0; fn f() {}",
    ] {
        invalid(src);
    }
}

#[test]
fn diagnostics_keep_merged_module_item_indices() {
    let (_, errors) = checked(
        "fn ok() {} type X = Bad; struct S { x: Nope } fn g(a: Wrong) {} fn h() { break; }",
    );
    for index in 1..=4 {
        assert!(
            errors.iter().any(|e| e.item_index == Some(index)),
            "{errors:?}"
        );
    }
    assert!(errors.iter().all(|e| e.item_index.is_some()), "{errors:?}");
}

#[test]
fn constant_initializers_check_every_branch() {
    for src in [
        "const X = true || 7;",
        "const X: i64 = if true { 1 } else { false };",
        "static X: i64 = if false { popcount(true) } else { 1 };",
        "enum Color { A = if true { 1 } else { false } }",
        "static N: i64 = 2; fn f() { let a = [0; N]; }",
    ] {
        invalid(src);
    }
    ok("const fn width() -> i64 { 2 } const A: [i64; width()] = [1; width()];");
}

#[test]
fn scalar_constants_are_inline_and_only_array_constants_use_global_storage() {
    let p = ok(r#"
        type Row = [u8; N];
        const N = 3;
        const CELLS: Row = [1, 2, 3];
        const NAME = "hello";
        enum E { A = 3, B }
        static CHANGING: i64 = 42;
        fn name() -> str { NAME }
        fn ordinal() -> E { E::B }
        fn cells() -> Row { CELLS }
        fn state() -> i64 { CHANGING += 1; CHANGING }
        fn size() -> i64 { len(CELLS) }
    "#);
    assert_eq!(p.globals.len(), 2);
    let tail = |i: usize| &p.funcs[i].body.tail.as_ref().unwrap().kind;
    assert!(matches!(tail(0), ExprKind::Str(s) if s == "hello"));
    assert!(matches!(tail(1), ExprKind::IntLit(4)));
    assert!(matches!(tail(2), ExprKind::Global(s) if s == "CELLS"));
    assert!(matches!(tail(3), ExprKind::Global(s) if s == "CHANGING"));
    assert!(matches!(tail(4), ExprKind::IntLit(3)));
}

#[test]
fn array_lowering_keeps_side_effects_once() {
    let p = ok(r#"
        fn fill() -> [str; 2] { [read_line(); 2] }
        fn count() -> i64 { len(fill()) }
    "#);
    let ExprKind::Block(fill) = &p.funcs[0].body.tail.as_ref().unwrap().kind else {
        panic!()
    };
    let StmtKind::Let {
        id,
        init: Some(value),
    } = &fill.stmts[0].kind
    else {
        panic!()
    };
    assert!(matches!(&value.kind, ExprKind::Call { func, .. } if func == "read_line"));
    let ExprKind::ArrayInit(values) = &fill.tail.as_ref().unwrap().kind else {
        panic!()
    };
    assert_eq!(values.len(), 2);
    assert!(values
        .iter()
        .all(|e| matches!(e.kind, ExprKind::Var(i) if i == *id)));
    let ExprKind::Block(count) = &p.funcs[1].body.tail.as_ref().unwrap().kind else {
        panic!()
    };
    assert!(matches!(&count.stmts[0].kind,
        StmtKind::Expr(Expr { kind: ExprKind::Call { func, .. }, .. }) if func == "fill"));
    assert!(matches!(
        count.tail.as_ref().unwrap().kind,
        ExprKind::IntLit(2)
    ));
}
