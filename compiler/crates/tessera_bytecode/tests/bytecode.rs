use tessera_bytecode::{compile, execute};
use tessera_vm::Vm;

fn checked(src: &str) -> tessera_check::Program {
    let (module, errors) = tessera_parser::parse(src);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let (program, errors) = tessera_check::check(&module);
    assert!(errors.is_empty(), "check errors: {errors:?}");
    program
}

fn build(src: &str) -> Vec<u8> {
    compile(&checked(src)).unwrap()
}

fn run(src: &str) -> i64 {
    execute(&build(src), &mut Vm::new()).unwrap()
}

#[test]
fn samples_run_from_bytes_with_fresh_globals() {
    for (src, expected) in [
        (include_str!("../../../samples/fib.ter"), "fib(10) =\n89\n"),
        (
            include_str!("../../../samples/statics.ter"),
            "7\n5\n8\n15\n8\n",
        ),
        (
            include_str!("../../../samples/structs.ter"),
            "19\n13\n2\n44\n",
        ),
        (
            include_str!("../../../samples/str.ter"),
            "5\n372\nfirst is H\nlast is O\n",
        ),
    ] {
        let bytes = build(src);
        for _ in 0..2 {
            let mut vm = Vm::new();
            assert_eq!(execute(&bytes, &mut vm), Ok(0));
            assert_eq!(vm.stdout(), expected);
        }
    }
}

#[test]
fn large_tables_stay_compact_and_mutate_in_place() {
    let bytes = build(
        r#"
        static T: [i64; 200000] = [3; 200000];
        fn main() -> i64 {
            for i in 0..2000 { T[i] += T[199999]; }
            return T[1999] + T[2000];
        }
    "#,
    );
    assert!(bytes.len() < 1024, "{} bytes", bytes.len());
    assert_eq!(execute(&bytes, &mut Vm::new()), Ok(9));
}

#[test]
fn nested_places_zero_initialization_and_by_value_calls() {
    let result = run(r#"
        struct Cell { x: i64, y: [i64; 2] }
        struct Board { rows: [Cell; 2] }
        fn edit(b: Board) -> Board {
            var copy = b;
            copy.rows[1].y[0] += 8;
            return copy;
        }
        fn main() -> i64 {
            var b: Board;
            b.rows[1] = Cell { y: [7, 8], x: 2 };
            var saved = b.rows[1].y;
            saved[0] = 100;
            return edit(b).rows[1].y[0] * 100 + b.rows[1].y[0] * 10
                 + b.rows[1].x + b.rows[0].y[1];
        }
    "#);
    assert_eq!(result, 1572);
}

#[test]
fn index_is_captured_before_rhs_changes_it_in_both_vms() {
    let program = checked(
        r#"
        static NEXT: i64 = 0;
        fn i() -> i64 { let n = NEXT; NEXT += 1; return n; }
        fn f() -> i64 { NEXT += 1; return NEXT + 5; }
        fn main() -> i64 {
            var a = [0, 0];
            a[i()] = f();
            return a[0] * 10 + a[1];
        }
    "#,
    );
    let mut tree = Vm::new();
    tree.load_program(&program);
    let expected = tree.run_main().unwrap();
    assert_eq!(expected, 70);
    assert_eq!(
        execute(&compile(&program).unwrap(), &mut Vm::new()),
        Ok(expected)
    );
}

#[test]
fn assignment_evaluates_indices_once_in_source_order_before_rhs() {
    let result = run(r#"
        static TRACE: i64 = 0;
        static GRID: [[i64; 2]; 2] = [[0; 2]; 2];
        fn mark(n: i64) -> i64 { TRACE = TRACE * 10 + n; return n & 1; }
        fn main() -> i64 {
            let v = (GRID[mark(1)][mark(2)] = mark(3));
            GRID[mark(1)][mark(2)] += mark(3);
            return TRACE * 100 + v * 10 + GRID[1][0];
        }
    "#);
    assert_eq!(result, 12_312_312);
}

#[test]
fn transfers_from_block_expressions_unwind_partial_operands() {
    let result = run(r#"
        fn add(a: i64, b: i64) -> i64 { a + b }
        fn main() -> i64 {
            var total = 0;
            for i in 0..8 {
                let k = add(100, {
                    if i == 1 { continue; }
                    if i == 4 { break; }
                    if i < 2 { 5 } else { i }
                });
                total += k;
            }
            total
        }
    "#);
    assert_eq!(result, 310);
}

#[test]
fn nested_loops_preserve_range_bounds_and_short_circuit() {
    let result = run(r#"
        static CALLS: i64 = 0;
        fn limit() -> i64 { CALLS += 1; return 6; }
        fn main() -> i64 {
            var total = 0;
            for i in 0..limit() {
                if i == 1 { continue; }
                if i == 5 { break; }
                var k = 0;
                loop {
                    k += 1;
                    if k == 1 { continue; }
                    if k == 3 { break; }
                    total += i;
                }
            }
            if false && limit() == 6 { return 999; }
            if true || 1 / 0 == 0 { return CALLS * 100 + total; }
            return 0;
        }
    "#);
    assert_eq!(result, 109);
}

#[test]
fn recursive_calls_keep_caller_operands_and_use_vm_frames() {
    let result = run(r#"
        fn main() -> i64 { return 5 + sum(10000); }
        fn sum(n: i64) -> i64 {
            if n == 0 { return 0; }
            return n + sum(n - 1);
        }
    "#);
    assert_eq!(result, 50_005_005);
}

#[test]
fn array_returns_and_indexing_a_temporary_preserve_value_semantics() {
    let result = run(r#"
        fn change(a: [i64; 2]) -> [i64; 2] {
            a[1] = 9;
            a
        }
        fn main() -> i64 {
            let original = [3, 7];
            var copy = [0; 2];
            copy = change(original);
            copy[1] = 1;
            change(original)[1] * 100 + original[1] * 10 + copy[1]
        }
    "#);
    assert_eq!(result, 971);
}

#[test]
fn numeric_modes_and_byte_strings_survive_round_trip() {
    let result = run(r#"
        static BONUS: f64 = 1.5;
        static FLAG: bool = true;
        static TEXT: str = "hello";
        fn main() -> i64 {
            let mask: u64 = 0x8000000000000001;
            let x: f32 = 2.5;
            if !FLAG || mask < 7 || (mask >> 63) != 1 { return 0; }
            let s = concat(substr(TEXT, 1, 2), "!");
            return ((x * BONUS) as i64) + popcount(mask) + ctz(mask) + clz(mask)
                 + s[2] + ((-1 as i64) as u8);
        }
    "#);
    assert_eq!(result, 293);
}

#[test]
fn runtime_errors_reach_the_caller() {
    for (src, expected) in [
        ("fn main() -> i64 { return 1 / 0; }", "division by zero"),
        (
            "fn main() -> i64 { let a = [1, 2]; return a[-1]; }",
            "out of bounds",
        ),
        ("fn main() { var a = [1, 2]; a[2] = 3; }", "out of bounds"),
    ] {
        let error = execute(&build(src), &mut Vm::new()).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
}

#[test]
fn malformed_modules_fail_before_any_output() {
    let src = r#"fn main() { putstr("hello"); }"#;
    let bytes = build(src);
    assert_eq!(bytes, build(src));
    let mut vm = Vm::new();
    for end in 0..bytes.len() {
        assert!(execute(&bytes[..end], &mut vm).is_err(), "prefix {end}");
    }
    for i in [0, 4, bytes.len() - 1] {
        let mut invalid = bytes.clone();
        invalid[i] ^= 0xff;
        assert!(execute(&invalid, &mut vm).is_err());
    }
    let mut trailing = bytes;
    trailing.push(0);
    assert!(execute(&trailing, &mut vm).is_err());
    assert!(vm.stdout().is_empty());
}

#[test]
fn version_one_file_is_readable_without_the_compiler() {
    // One zero-argument function named main, containing a 64-bit push and return.
    let file = [
        84, 83, 66, 67, 1, 0, 13, 149, 151, 106, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 4, 0, 0, 0,
        109, 97, 105, 110, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 8, 7, 6, 5, 4, 3, 2, 1, 18,
    ];
    assert_eq!(execute(&file, &mut Vm::new()), Ok(0x0102_0304_0506_0708));
}
