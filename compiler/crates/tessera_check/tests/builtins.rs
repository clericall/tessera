//! Type-checker tests for the file-I/O builtins added in the NNUE prerequisite
//! pass (`fopen` / `fread_u8` / `fread_i16` / `fread_i32` / `feof` / `fclose`).

use tessera_ast::Module;
use tessera_check::check;

fn check_src(src: &str) -> usize {
    let module: Module = tessera_parser_parse(src);
    let (_program, errors) = check(&module);
    errors.len()
}

fn tessera_parser_parse(src: &str) -> Module {
    let (m, errs) = tessera_parser::parse(src);
    assert!(errs.is_empty(), "parse errors: {errs:?}");
    m
}

#[test]
fn file_builtins_accept_correct_arguments() {
    let src = r#"
        fn main() -> i64 {
            let p: str = "net.nnue";
            let h: i64 = fopen(p);
            if h < 0 { return 0 - 1; }
            let a: i64 = fread_i16(h);
            let b: i64 = fread_i32(h);
            let c: i64 = fread_u8(h);
            let e: bool = feof(h);
            let r: i64 = fclose(h);
            if e { return a + b + c + r; }
            return 0;
        }
    "#;
    assert_eq!(check_src(src), 0);
}

#[test]
fn fopen_requires_a_string_path() {
    let src = r#"
        fn main() -> i64 {
            let h: i64 = fopen(7);
            return h;
        }
    "#;
    assert!(check_src(src) > 0, "expected a type error for fopen(7)");
}

#[test]
fn fread_builtins_take_exactly_one_handle() {
    let src = r#"
        fn main() -> i64 {
            return fread_i16(1, 2);
        }
    "#;
    assert!(
        check_src(src) > 0,
        "expected an arity error for fread_i16(1, 2)"
    );
}

#[test]
fn feof_is_usable_as_a_condition() {
    let src = r#"
        fn main() -> i64 {
            let h: i64 = fopen("x");
            var n: i64 = 0;
            if feof(h) { n = 1; } else { n = 2; }
            fclose(h);
            return n;
        }
    "#;
    assert_eq!(check_src(src), 0);
}

#[test]
fn feof_takes_one_argument() {
    let src = r#"
        fn main() -> i64 {
            if feof() { return 1; }
            return 0;
        }
    "#;
    assert!(check_src(src) > 0, "expected an arity error for feof()");
}

#[test]
fn io_and_server_signatures_compose() {
    let src = r#"
        fn serve() -> i64 {
            let path = arg(argc() - 1);
            let file = fopen(path);
            let seek: i64 = fseek(file, fsize(file));
            fclose(file);
            let server = http_listen(read_text(path));
            print_str(http_addr(server));
            let req = http_accept(server);
            if str_eq(http_method(req), "POST") {
                let written = write_text(http_path(req), http_body(req));
                let status = http_reply(req, 200, "application/json", json_quote(int_str(written)));
                print_i64(status);
            }
            http_close(server)
        }
    "#;
    let (_, errors) = check(&tessera_parser_parse(src));
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn bit_operations_convert_both_inputs_to_u64_and_return_u64() {
    use tessera_check::{ExprKind, Type};
    for op in ["pext", "pdep", "rotl", "rotr", "clmul"] {
        let src = format!("fn bits(x: i32) -> u64 {{ {op}(x, 7) }}");
        let (program, errors) = check(&tessera_parser_parse(&src));
        assert!(errors.is_empty(), "{errors:?}");
        let tail = program.funcs[0].body.tail.as_ref().unwrap();
        assert_eq!(tail.ty, Type::u64());
        let ExprKind::Call { args, .. } = &tail.kind else {
            panic!("{tail:?}")
        };
        assert!(args.iter().all(|arg| arg.ty == Type::u64()));
        assert!(matches!(args[0].kind, ExprKind::Cast { .. }));
        assert!(check_src(&format!("fn f() {{ {op}(1); }}")) > 0);
        assert!(check_src(&format!("fn f() {{ {op}(1, true); }}")) > 0);
    }
}

#[test]
fn builtin_argument_types_and_arities_are_checked() {
    for call in [
        "print_i64(true)",
        "print_uint(false)",
        "print_bool(1)",
        "print_str(7)",
        "popcount(1.0)",
        "ctz()",
        "clz(true)",
        "putint(false)",
        "putc(1.0)",
        "putstr(true)",
        "now_ms(1)",
        "read_line(1)",
        "flush(true)",
        "substr(\"s\", false, 0)",
        "fread_u8(false)",
        "fread_i16(\"h\")",
        "fread_i32(1.0)",
        "feof(true)",
        "fclose(true)",
        "btable_index(1, 2, false)",
        "len()",
        "argc(0)",
        "arg(false)",
        "fseek(1, true)",
        "fsize(\"h\")",
        "http_listen(8080)",
        "http_addr(true)",
        "http_accept()",
        "http_method(\"req\")",
        "http_path(1.0)",
        "http_body(true)",
        "http_close(1, 2)",
        "http_reply(0, 200, 1, \"ok\")",
        "http_reply(0, 200, \"text/plain\")",
        "str_eq(\"a\", 2)",
        "json_quote(1)",
        "int_str(false)",
        "read_text(true)",
        "write_text(\"p\", 1)",
    ] {
        assert!(
            check_src(&format!("fn f() {{ {call}; }}")) > 0,
            "accepted {call}"
        );
    }
}
