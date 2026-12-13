use tessera_check::Program;
use tessera_vm::{Vm, VmError};

fn program(src: &str) -> Program {
    let (module, errors) = tessera_parser::parse(src);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let (program, errors) = tessera_check::check(&module);
    assert!(errors.is_empty(), "check errors: {errors:?}");
    program
}

fn run(src: &str) -> Result<(i64, String), VmError> {
    let mut vm = Vm::new();
    vm.load_program(&program(src));
    Ok((vm.run_main()?, vm.stdout().to_owned()))
}

#[test]
fn samples() {
    for (source, output) in [
        (
            include_str!("../../../samples/statics.ter"),
            "7\n5\n8\n15\n8\n",
        ),
        (include_str!("../../../samples/zero.ter"), "42\n0\n7\n"),
        (
            include_str!("../../../samples/structs.ter"),
            "19\n13\n2\n44\n",
        ),
        (
            include_str!("../../../samples/str.ter"),
            "5\n372\nfirst is H\nlast is O\n",
        ),
        (include_str!("../../../samples/fib.ter"), "fib(10) =\n89\n"),
        (
            include_str!("../../../samples/pop.ter"),
            "popcount(0xF0F0) =\n8\n",
        ),
        (include_str!("../../../samples/probe_mailbox.ter"), "67\n"),
        (include_str!("../../../samples/probe_lang.ter"), "13\n"),
    ] {
        assert_eq!(run(source).unwrap(), (0, output.to_owned()), "{source}");
    }
}

#[test]
fn lazy_logic_skips_calls_and_errors() {
    let src = r#"
        static CALLS: i64 = 0;
        fn tick() -> bool { CALLS += 1; return true; }
        fn main() -> i64 {
            if false && tick() { return 10; }
            if true || tick() { CALLS += 2; }
            if true && tick() { CALLS += 4; }
            if false || tick() { CALLS += 8; }
            if false && 1 / 0 == 0 { return 20; }
            return CALLS;
        }
    "#;
    assert_eq!(run(src).unwrap().0, 16);
}

#[test]
fn unsigned_division_shifts_comparison_and_formatting() {
    let src = r#"
        fn main() -> i64 {
            let x: u64 = 0xffffffffffffffff;
            print_uint(x);
            print_uint(x / 3);
            print_uint(x % 7);
            print_uint(x >> 63);
            print_bool(x > 1);
            print_bool((x as f64) > 0.0);
            return 0;
        }
    "#;
    assert_eq!(
        run(src).unwrap().1,
        "18446744073709551615\n6148914691236517205\n1\n1\ntrue\ntrue\n"
    );
}

#[test]
fn signed_overflow_and_zero_divisors() {
    let src = r#"
        fn main() -> i64 {
            let min: i64 = 0x8000000000000000 as i64;
            print_i64(min / -1);
            print_i64(min % -1);
            print_i64(-min);
            print_i64(min - 1);
            return 0;
        }
    "#;
    assert_eq!(
        run(src).unwrap().1,
        "-9223372036854775808\n0\n-9223372036854775808\n9223372036854775807\n"
    );
    assert!(matches!(
        run("fn main() -> i64 { return 2 / 0; }"),
        Err(VmError::DivisionByZero)
    ));
    assert!(matches!(
        run("fn main() -> i64 { return 2 % 0; }"),
        Err(VmError::ModuloByZero)
    ));
}

#[test]
fn narrowing_and_f32_round_at_each_operation() {
    let src = r#"
        fn main() -> i64 {
            var a: u8 = 255;
            a += 2;
            var s: i8 = 127;
            s += 1;
            print_i64(a as i64);
            print_i64(s as i64);
            print_i64((~a) as i64);
            print_i64((-1) as u16 as i64);
            print_i64(0xffffffff as u32 as i64);
            let n: f32 = 16777216.0;
            let one: f32 = 1.0;
            return ((n + one) - n) as i64;
        }
    "#;
    assert_eq!(
        run(src).unwrap(),
        (0, "1\n-128\n254\n65535\n4294967295\n".into())
    );
}

#[test]
fn shifts_use_the_operand_width_and_float_casts_keep_unsigned_range() {
    let src = r#"
        fn main() -> i64 {
            let high: u8 = 128;
            let count: u8 = 9;
            print_i64(high >> count);
            print_i64((high as i8) >> (count as i8));
            print_uint(9223372036854775808.0 as u64);
            print_bool(0.25 as bool);
            print_i64((true as f32) as i64);
            return 0;
        }
    "#;
    assert_eq!(
        run(src).unwrap().1,
        "64\n-64\n9223372036854775808\ntrue\n1\n"
    );
}

#[test]
fn nested_places_evaluate_indices_once_and_copy_values() {
    let src = r#"
        struct Cell { n: i64 }
        struct Row { data: [Cell; 2] }
        static COUNT: i64 = 0;
        fn which() -> i64 { COUNT += 1; return 1; }
        fn main() -> i64 {
            var rows: [Row; 2];
            rows[which()].data[0].n = 20;
            let copy = rows;
            rows[1].data[which()].n += 7;
            print_i64(COUNT);
            return rows[1].data[0].n + rows[1].data[1].n + copy[1].data[1].n;
        }
    "#;
    assert_eq!(run(src).unwrap(), (27, "2\n".into()));
}

#[test]
fn checked_indices_and_byte_strings() {
    let src = r#"
        fn main() -> i64 {
            let s = concat("é", "xyz");
            print_str(substr(s, 2, 99));
            putc(s[0]); putc(s[1]);
            return s[0] + s[1] + len(s);
        }
    "#;
    assert_eq!(run(src).unwrap(), (369, "xyz\né".into()));
    for (src, expected) in [
        ("fn main() -> i64 { return \"a\"[-1]; }", -1),
        ("fn main() -> i64 { return [0][1]; }", 1),
        (
            "fn main() -> i64 { var a = [[0]]; a[0][2] = 3; return 0; }",
            2,
        ),
    ] {
        assert!(
            matches!(run(src), Err(VmError::IndexOutOfBounds { index, len: 1 }) if index == expected)
        );
    }
}

#[test]
fn only_tails_supply_block_values_and_returns_escape_nested_loops() {
    assert_eq!(run("fn main() { var x = 2; x += 8; }").unwrap().0, 0);
    let src = r#"
        fn choose(n: i64) -> i64 {
            for i in 0..5 {
                if i == 0 { continue; }
                loop { if i == n { return i * 7; } break; }
            }
            10
        }
        fn main() -> i64 { let a = { let b = choose(4); b + 1 }; a + choose(10) }
    "#;
    assert_eq!(run(src).unwrap().0, 39);
}

#[test]
fn index_control_flow_reaches_the_enclosing_loop_or_function() {
    let src = r#"
        fn main() -> i64 {
            var a = [1];
            for i in 0..4 {
                a[{ if i == 0 { continue; } if i == 2 { break; } 0 }] = a[0] + 1;
                a[0] += 1;
            }
            a[{ if a[0] == 3 { return 42; } 0 }] = 1;
            return a[0];
        }
    "#;
    assert_eq!(run(src).unwrap().0, 42);
}

#[test]
fn bit_operations_preserve_high_bits_and_compress_table_indices() {
    let src = r#"
        fn main() -> i64 {
            let mask: u64 = 0x8000000000000012;
            let sparse: u64 = 0x8000000000000002;
            print_uint(pext(sparse, mask));
            print_uint(pdep(5, mask));
            print_i64(btable_index(sparse, mask, 61));
            print_i64(btable_index(16, mask, 61));
            print_uint(rotl(sparse, 65));
            print_uint(rotr(1, 1));
            print_uint(clmul(3, 3));
            print_i64(ctz(0) + clz(0));
            return 0;
        }
    "#;
    assert_eq!(
        run(src).unwrap().1,
        "5\n9223372036854775810\n5\n2\n5\n9223372036854775808\n5\n128\n"
    );
}

#[test]
fn typed_static_initializers_are_fresh_and_repeated_rows_are_independent() {
    let src = r#"
        static A: [[u8; 2]; 2] = [[254; 2]; 2];
        static UP: bool = true;
        static TITLE: str = "row";
        static N: f32 = 16777217.0;
        fn main() -> i64 {
            if UP { A[0][1] += 2; }
            print_str(TITLE);
            print_i64(N as i64);
            return (A[0][1] as i64) + (A[1][1] as i64);
        }
    "#;
    let program = program(src);
    let mut vm = Vm::new();
    vm.load_program(&program);
    assert_eq!(vm.run_main().unwrap(), 254);
    assert_eq!(vm.stdout(), "row\n16777216\n");
    assert_eq!(vm.run_main().unwrap(), 256);
    vm.load_program(&program);
    assert_eq!(vm.run_main().unwrap(), 254);
}

#[test]
fn sample_binary_reads_and_file_operations() {
    let mut bytes = Vec::new();
    for i in [300i16, -300, 0, 32767, -32768, 1234, -1234, 7] {
        bytes.extend(i.to_le_bytes());
    }
    for i in [123456i32, -123456, 0, 65535] {
        bytes.extend(i.to_le_bytes());
    }
    let path = std::env::temp_dir().join(format!("tessera vm {}.bin", std::process::id()));
    std::fs::write(&path, &bytes).unwrap();
    let mut vm = Vm::new();
    vm.set_args(vec![
        path.to_str().unwrap().to_owned(),
        "with spaces".into(),
    ]);
    let sample = include_str!("../../../samples/binio.ter").replace("read_line()", "arg(0)");
    vm.load_program(&program(&sample));
    assert_eq!(vm.run_main().unwrap(), 0);
    assert_eq!(
        vm.stdout(),
        concat!(
            "loaded=8\n",
            "300 -300 0 32767 -32768 1234 -1234 7 sum=6\n",
            "123456 -123456 0 65535 bsum=65535\n",
            "eof=no\n"
        )
    );
    let src = r#"
        fn main() -> i64 {
            if argc() != 2 || arg(1) != "with spaces" { return 1; }
            if len(arg(-1)) != 0 || len(arg(argc())) != 0 { return 2; }
            let h = fopen(arg(0));
            if h < 0 || feof(h) || fread_u8(h) != 44 { return 3; }
            if fsize(h) != 32 || fread_u8(h) != 1 { return 4; }
            if fseek(h, 28) != 0 || fread_i16(h) != -1 || feof(h) { return 5; }
            if fread_i16(h) != 0 || feof(h) { return 6; }
            if fread_u8(h) != -1 || !feof(h) { return 7; }
            if fseek(h, -1) != -1 || !feof(h) { return 8; }
            if fseek(h, 31) != 0 || feof(h) || fread_i32(h) != -1 || !feof(h) { return 9; }
            if fseek(h, 2) != 0 || feof(h) || fread_i16(h) != -300 { return 10; }
            if fclose(h) != 0 || !feof(h) || !feof(-1) { return 11; }
            if fsize(h) != -1 || fseek(h, 0) != -1 || fread_u8(h) != -1 || fclose(h) != -1 { return 12; }
            return 0;
        }
    "#;
    vm.load_program(&program(src));
    let result = vm.run_main();
    drop(vm);
    std::fs::remove_file(path).unwrap();
    assert_eq!(result.unwrap(), 0);
}
