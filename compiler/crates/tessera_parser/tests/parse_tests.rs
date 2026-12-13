use tessera_ast::{ExprKind, ItemKind, Lit, StmtKind};
use tessera_parser::{parse, parse_expr_str, AssignOp, BinOp, UnaryOp};

fn expr(src: &str) -> tessera_ast::Expr {
    let (e, errs) = parse_expr_str(src);
    assert!(errs.is_empty(), "unexpected errors for `{src}`: {errs:?}");
    e.expect("parsed an expression")
}

#[test]
fn int_plus_mul_precedence() {
    // 1 + 2 * 3  =>  Add(1, Mul(2, 3))
    let e = expr("1 + 2 * 3");
    match e.kind {
        ExprKind::Binary { op: BinOp::Add, lhs, rhs } => {
            assert!(matches!(lhs.kind, ExprKind::Lit(Lit::Int(_))));
            assert!(matches!(&rhs.kind, ExprKind::Binary { op: BinOp::Mul, .. }));
        }
        other => panic!("wrong shape: {other:?}"),
    }
}

#[test]
fn shifts_bind_tighter_than_comparison() {
    // a << 2 > b  =>  Gt( Shl(a, 2), b )
    let e = expr("a << 2 > b");
    match e.kind {
        ExprKind::Binary { op: BinOp::Gt, lhs, .. } => {
            assert!(matches!(&lhs.kind, ExprKind::Binary { op: BinOp::Shl, .. }));
        }
        other => panic!("wrong shape: {other:?}"),
    }
}

#[test]
fn assignment_is_right_assoc() {
    // a = b = c  =>  Assign(Set, a, Assign(Set, b, c))
    let e = expr("a = b = c");
    match e.kind {
        ExprKind::Assign { op: AssignOp::Set, rhs, .. } => {
            assert!(matches!(&rhs.kind, ExprKind::Assign { op: AssignOp::Set, .. }));
        }
        other => panic!("wrong shape: {other:?}"),
    }
}

#[test]
fn compound_assignment_ops() {
    assert!(matches!(expr("a += 1").kind, ExprKind::Assign { op: AssignOp::Add, .. }));
    assert!(matches!(expr("a <<= 1").kind, ExprKind::Assign { op: AssignOp::Shl, .. }));
}

#[test]
fn prefix_unary() {
    assert!(matches!(expr("-x").kind, ExprKind::Unary { op: UnaryOp::Neg, .. }));
    assert!(matches!(expr("&x").kind, ExprKind::Unary { op: UnaryOp::Ref, .. }));
    assert!(matches!(expr("*p").kind, ExprKind::Unary { op: UnaryOp::Deref, .. }));
    assert!(matches!(expr("!b").kind, ExprKind::Unary { op: UnaryOp::Not, .. }));
    assert!(matches!(expr("~m").kind, ExprKind::Unary { op: UnaryOp::BitNot, .. }));
}

#[test]
fn float_and_unary_operators_keep_their_spelling_and_precedence() {
    let src = "-1_2.3_4E-0_2";
    let e = expr(src);
    let ExprKind::Unary { op: UnaryOp::Neg, expr: value } = e.kind else { panic!("{e:?}") };
    assert_eq!(&src[value.span.lo..value.span.hi], &src[1..]);
    let ExprKind::Lit(Lit::Float(text)) = value.kind else { panic!("{value:?}") };
    assert_eq!(text, &src[1..]);
    assert!(matches!(expr("1- -2e+3").kind, ExprKind::Binary { op: BinOp::Sub, .. }));
    assert!(matches!(expr("-f()[0] as i64 * 2").kind, ExprKind::Binary { op: BinOp::Mul, lhs, .. }
        if matches!(&lhs.kind, ExprKind::Unary { op: UnaryOp::Neg, expr } if matches!(expr.kind, ExprKind::Cast { .. }))));
}

#[test]
fn malformed_literals_cannot_panic_or_hide_lexical_errors() {
    for src in ["'🌍", "'é", "'", "''", "'xy'", "'é'", "\"λ", "1 @", "1 /*", "0b2", "3e+"] {
        let (_, errors) = parse_expr_str(src);
        assert!(!errors.is_empty(), "{src:?}");
        for e in errors {
            assert!(src.get(e.span.lo..e.span.hi).is_some(), "{src:?}: {e:?}");
        }
    }
    for (src, byte) in [("'Z'", b'Z'), (r"'\n'", b'\n'), (r"'\0'", 0), (r"'\\'", b'\\'), (r"'\''", b'\'')] {
        assert!(matches!(expr(src).kind, ExprKind::Lit(Lit::Char(n)) if n == i64::from(byte)));
    }
    assert!(matches!(expr("\"hé🌍\"").kind, ExprKind::Lit(Lit::Str(text)) if text == "\"hé🌍\""));
}

#[test]
fn postfix_call_field_index() {
    // f(1).g[2] => Index( Field( Call(f,[1]), g ), 2 )
    let e = expr("f(1).g[2]");
    match e.kind {
        ExprKind::Index { base, index } => {
            assert!(matches!(&base.kind, ExprKind::Field { .. }));
            assert!(matches!(index.kind, ExprKind::Lit(Lit::Int(_))));
        }
        other => panic!("wrong shape: {other:?}"),
    }
}

#[test]
fn range_expression() {
    assert!(matches!(expr("0..64").kind, ExprKind::Binary { op: BinOp::Range, .. }));
}

#[test]
fn path_segments() {
    assert!(matches!(expr("i32x8::splat").kind, ExprKind::Path(_)));
    assert!(matches!(expr("plain").kind, ExprKind::Ident(_)));
}

#[test]
fn parse_sample_file() {
    let src = include_str!("../../../samples/ok.ter");
    let (m, errs) = parse(src);
    assert!(errs.is_empty(), "errors: {errs:?}");
    assert_eq!(m.items.len(), 5);
    assert!(matches!(m.items[0].kind, ItemKind::TypeAlias { .. }));
    assert!(matches!(m.items[1].kind, ItemKind::Enum { .. }));
    assert!(matches!(m.items[2].kind, ItemKind::Struct { .. }));
    assert!(matches!(&m.items[3].kind, ItemKind::Fn(f) if f.is_const));
    assert!(matches!(&m.items[4].kind, ItemKind::Fn(f) if !f.is_const));
}

#[test]
fn blocklike_statement_needs_no_semicolon_midblock() {
    let src = "fn f() -> i32 { if depth == 0 { return 1; } var n: i32 = 0; return n; }";
    let (m, errs) = parse(src);
    assert!(errs.is_empty(), "errors: {errs:?}");
    assert_eq!(m.items.len(), 1);
}

#[test]
fn if_else_if_and_nested_block_values_are_tails_until_discarded() {
    let e = expr("{ if flag { 0 } else { 1 }; { let x = 2; if a { x } else if b { 3 } else { { 4 } } } }");
    let ExprKind::Block(outer) = e.kind else { panic!() };
    assert_eq!(outer.stmts.len(), 1);
    assert!(matches!(outer.stmts[0].kind, StmtKind::Expr(_)));
    let ExprKind::Block(inner) = outer.tail.unwrap().kind else { panic!() };
    assert_eq!(inner.stmts.len(), 1);
    let ExprKind::If { then, els: Some(other), .. } = inner.tail.unwrap().kind else { panic!() };
    assert!(matches!(then.tail.unwrap().kind, ExprKind::Ident(name) if name == "x"));
    let ExprKind::If { then, els: Some(other), .. } = other.kind else { panic!() };
    assert!(then.tail.is_some());
    let ExprKind::Block(last) = other.kind else { panic!() };
    assert!(matches!(last.tail.unwrap().kind, ExprKind::Block(b) if b.tail.is_some()));
    assert!(matches!(expr("{ { 1 }; }").kind, ExprKind::Block(b) if b.tail.is_none()));
}

#[test]
fn empty_control_bodies_do_not_turn_identifiers_into_struct_literals() {
    let e = expr("{ if a && !b {} else if c {} while i < n {} for i in 0..n {} Empty {} }");
    let ExprKind::Block(b) = e.kind else { panic!() };
    assert_eq!(b.stmts.len(), 3);
    assert!(matches!(b.tail.unwrap().kind, ExprKind::StructLit { fields, .. } if fields.is_empty()));
    assert!(matches!(expr("if test(Empty {}) { 1 } else { 2 }").kind, ExprKind::If { .. }));
}

#[test]
fn semicolon_free_control_statement_can_precede_a_unary_or_grouped_tail() {
    for (stmt, tail) in [
        ("if stop { return 0; }", "-1"), ("if stop { f(); } else { g(); }", "-1"),
        ("while x < n { x += 1; }", "(1 + 2)"), ("{ f(); }", "[1; 2]"),
    ] {
        let src = format!("{{ {stmt} {tail} }}");
        let ExprKind::Block(b) = expr(&src).kind else { panic!() };
        assert_eq!(b.stmts.len(), 1, "{src}");
        let span = b.tail.unwrap().span;
        assert_eq!(&src[span.lo..span.hi], tail);
    }
    assert!(matches!(expr("{ if a { 1 } else { 2 } - 3 }").kind, ExprKind::Block(b)
        if matches!(b.tail.as_deref().unwrap().kind, ExprKind::Binary { op: BinOp::Sub, .. })));
}

#[test]
fn only_a_complete_blocklike_statement_can_omit_its_semicolon_mid_block() {
    for src in ["{ {} + 1 2 }", "{ if a { 1 } else { 2 } as i64 x }", "{ return 1 2 }",
                "{ break x; }", "{ continue let x = 1; }"] {
        assert!(!parse_expr_str(src).1.is_empty(), "{src}");
    }
}

#[test]
fn struct_trailing_comma_and_empty() {
    let (_, e1) = parse("struct P { a: u64, b: u32, }");
    assert!(e1.is_empty());
    let (_, e2) = parse("struct E { }");
    assert!(e2.is_empty());
}

#[test]
fn error_on_missing_rvalue() {
    let (_m, errs) = parse("fn f() { let x = ; }");
    assert!(!errs.is_empty());
}

#[test]
fn error_recovers_and_continues() {
    // A broken item should not stop parsing subsequent items.
    let (m, errs) = parse("struct { broken\nfn ok() {}");
    assert!(!errs.is_empty());
    assert!(m.items.iter().any(|it| matches!(&it.kind, ItemKind::Fn(_))));
}

#[test]
fn binary_ops_are_left_associative() {
    // 10 - 3 - 2  =>  Sub( Sub(10, 3), 2)   (NOT 10 - (3 - 2))
    let e = expr("10 - 3 - 2");
    match e.kind {
        ExprKind::Binary { op: BinOp::Sub, lhs, rhs } => {
            assert!(matches!(lhs.kind, ExprKind::Binary { op: BinOp::Sub, .. }));
            assert!(matches!(rhs.kind, ExprKind::Lit(Lit::Int(_))));
        }
        other => panic!("wrong shape: {other:?}"),
    }
}

#[test]
fn recover_at_next_item_after_a_missing_delimiter_or_stray_braces() {
    let src = "} } const X = 1 fn ok() {} fn broken() { let x = ; } } fn next() {}";
    let (m, errors) = parse(src);
    assert_eq!(errors.len(), 3, "{errors:?}");
    assert_eq!(m.items.len(), 2);
    assert!(matches!(&m.items[0].kind, ItemKind::Fn(f) if f.name == "ok"));
    assert!(matches!(&m.items[1].kind, ItemKind::Fn(f) if f.name == "next"));
}

#[test]
fn an_error_limit_does_not_end_item_recovery() {
    let src = format!("{}fn good() {{}}", "const X = ; @ ".repeat(1_000));
    let (m, errors) = parse(&src);
    assert!(errors.len() < 1_000);
    assert!(errors.last().unwrap().message.contains("omitted"));
    assert_eq!(m.items.len(), 1);
    assert!(matches!(&m.items[0].kind, ItemKind::Fn(f) if f.name == "good"));
}

#[test]
fn excessive_nesting_and_operator_chains_report_an_error_and_recover() {
    for (start, repeated, end) in [
        ("fn f() { ", "if true { ", ""),
        ("fn f() { ", "if true {} else ", "{} }"),
        ("fn f() { ", "(", ""),
        ("const N = ", "-", "1;"),
        ("const N = ", "a = ", "0;"),
        ("const N = ", "1 + ", "0;"),
        ("const N = a", ".f", ";"),
        ("type T = ", "*", "i64;"),
    ] {
        let src = format!("{start}{}{end} fn good() {{}}", repeated.repeat(10_000));
        let (module, errors) = parse(&src);
        assert_eq!(errors.len(), 1, "{repeated}: {errors:?}");
        let error = &errors[0];
        assert!(error.message.contains("limit") || error.message.contains("too long"), "{error:?}");
        assert_eq!(module.items.len(), 1);
        assert!(matches!(&module.items[0].kind, ItemKind::Fn(f) if f.name == "good"));
    }
}

#[test]
fn parentheses_cannot_bypass_the_limit_on_left_deep_trees() {
    let chain = format!("{}x{}", "(".repeat(10), format!("){}", ".x".repeat(100)).repeat(10));
    let (_, errors) = parse_expr_str(&chain);
    assert_eq!(errors.len(), 1);
    assert!(errors[0].message.contains("limit"));
}

#[test]
fn truncating_a_valid_program_preserves_utf8_span_boundaries() {
    let src = r#"fn f(b: bool) -> str { if b { "é🍀" } else { let c = '\n'; "ok" } }"#;
    for (end, _) in src.char_indices().skip(1) {
        let prefix = &src[..end];
        let (_, errors) = parse(prefix);
        assert!(!errors.is_empty(), "{prefix}");
        for error in errors {
            assert!(prefix.get(error.span.lo..error.span.hi).is_some(), "{prefix}: {error:?}");
        }
    }
    assert!(parse(src).1.is_empty());
}

#[test]
fn subtraction_does_not_swallow_trailing_add() {
    // 0 - b + 1  =>  Add( Sub(0, b), 1)   (NOT Sub(0, Add(b, 1)))
    let e = expr("0 - b + 1");
    match e.kind {
        ExprKind::Binary { op: BinOp::Add, lhs, rhs } => {
            assert!(matches!(lhs.kind, ExprKind::Binary { op: BinOp::Sub, .. }));
            assert!(matches!(rhs.kind, ExprKind::Lit(Lit::Int(_))));
        }
        other => panic!("wrong shape: {other:?}"),
    }
}

#[test]
fn division_and_modulo_are_left_associative() {
    // 8 / 2 * 4  =>  Mul( Div(8, 2), 4)
    let e = expr("8 / 2 * 4");
    match e.kind {
        ExprKind::Binary { op: BinOp::Mul, lhs, .. } => {
            assert!(matches!(lhs.kind, ExprKind::Binary { op: BinOp::Div, .. }));
        }
        other => panic!("wrong shape: {other:?}"),
    }
}
