//! Compile the standalone source with rustc and check the program's observable behavior.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use tessera_backend_rust::emit_rust;
use tessera_check::{check, Program};

fn program(src: &str) -> Program {
    let (module, errors) = tessera_parser::parse(src);
    assert!(errors.is_empty(), "parse errors: {errors:?}");
    let (program, errors) = check(&module);
    assert!(errors.is_empty(), "check errors: {errors:?}");
    program
}

fn run(prog: Program, input: &str, args: &[&str], code: i32) -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "tessera native {}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).unwrap();
    let exe = dir.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    fs::write(dir.join("program.rs"), emit_rust(&prog)).unwrap();
    let compiled = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .current_dir(&dir)
        .args([
            "--edition=2021",
            "-O",
            "-C",
            "overflow-checks=off",
            "program.rs",
            "-o",
        ])
        .arg(&exe)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "rustc failed in {dir:?}: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let mut child = Command::new(exe)
        .current_dir(&dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        output.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn widths_wrapping_casts_and_bit_builtins() {
    let prog = program(
        r#"
        fn main() -> i64 {
            let max: u64 = 0xffffffffffffffff;
            print_uint(max / 3);
            print_uint(max % 7);
            print_uint(max >> 127);
            print_bool(max > 1 && (max as f64) > 0.0);
            let min: i64 = 0x8000000000000000 as i64;
            print_i64(min / -1);
            print_i64(min % -1);
            print_i64(-min);
            var b: u8 = 255;
            b += 2;
            b <<= 9;
            print_i64(b);
            let x: i8 = 127;
            print_i64(x + (1 as i8));
            let y: f32 = 16777216.0;
            print_i64(((y + (true as f32)) - y) as i64);
            print_bool((0.5 as bool) && !(0 as bool));
            print_uint(pext(pdep(11, 85), 85));
            print_uint(clmul(rotl(rotr(3, 7), 7), 3));
            print_i64(ctz(0) + clz(0) + popcount(max));
            17
        }
    "#,
    );
    assert_eq!(
        run(prog, "", &[], 17),
        concat!(
            "6148914691236517205\n1\n1\ntrue\n",
            "-9223372036854775808\n0\n-9223372036854775808\n",
            "2\n-128\n0\ntrue\n11\n5\n192\n"
        )
    );
}

#[test]
fn nested_places_value_parameters_array_returns_and_control_flow() {
    let prog = program(
        r#"
        static COUNT: i64 = 0;
        static TABLE: [[i16; 3]; 2] = [[1, 2, 3]; 2];
        struct match { ref: [i16; 64], self: [str; 2] }
        fn next() -> i64 { COUNT += 1; 1 }
        fn move(a: [i16; 3]) -> [i16; 3] {
            a[1] += 20;
            a
        }
        fn pick(x: i64) -> i64 {
            for i in 0..5 {
                if i == 0 { continue; }
                loop { if i == x { return i; } break; }
            }
            if x == 0 { 8 } else { let y = 9; y + 1 }
        }
        fn main() {
            var rows: [match; 2];
            rows[next()].ref[next()] += 4;
            let copy = rows;
            let suffix = ["z"; 2];
            rows[1].self[0] = concat("xy", suffix[1]);
            let label = rows[1].self[1] = rows[1].self[0];
            rows[1].self[0] = "other";
            print_str(concat(label, rows[1].self[1]));
            print_i64(len(copy[1].self[1]));
            print_i64(copy[1].ref[1]);
            print_i64(COUNT);
            TABLE[0] = move(TABLE[next()]);
            TABLE[next()][next()] = TABLE[0][1] + TABLE[1][1];
            print_i64(TABLE[0][1]);
            print_i64(TABLE[1][1]);
            let n = { let v = pick(3); v + pick(0) + pick(12) };
            print_i64(n);
            if false && next() == 0 { print_str("unreachable"); }
            let calls = [next(), next(), next()];
            print_i64(COUNT);
        }
    "#,
    );
    assert_eq!(run(prog, "", &[], 0), "xyzxyz\n0\n4\n2\n22\n24\n21\n8\n");
}

#[test]
fn byte_strings_arguments_files_and_service_calls() {
    let prog = program(
        r#"
        static TEXT: [str; 2] = ["é\0\"\\"; 2];
        fn serve(address: str) -> i64 {
            let listener = http_listen(address);
            print_str(http_addr(listener));
            let req = http_accept(listener);
            print_str(http_method(req));
            print_str(http_path(req));
            http_reply(req, 200, "text/plain", http_body(req));
            http_close(listener)
        }
        fn main() {
            let value = read_line();
            TEXT[0] = concat(value, int_str(argc()));
            print_str(json_quote(TEXT[1]));
            print_i64(TEXT[1][0]);
            print_str(substr(TEXT[0], 1, 5));
            let path = arg(0);
            print_i64(write_text(path, TEXT[0]));
            print_bool(str_eq(read_text(path), TEXT[0]));
            let h = fopen(path);
            print_i64(fsize(h));
            print_i64(fseek(h, 2));
            print_i64(fread_u8(h));
            fclose(h);
        }
    "#,
    );
    assert_eq!(
        run(prog, "abc\r\n", &["file with spaces.txt"], 0),
        "\"é\\u0000\\\"\\\\\"\n195\nbc1\n0\ntrue\n4\n0\n99\n"
    );
}

#[test]
fn bitboard_engine_perft() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../engine/bb.ter");
    let (module, errors, imported) = tessera_parser::parse_file(&path);
    assert!(
        errors.is_empty() && imported.is_empty(),
        "{errors:?} {imported:?}"
    );
    let (prog, errors) = check(&module);
    assert!(errors.is_empty(), "{errors:?}");
    let out = run(prog, "uci\nisready\nperft 3\nquit\n", &[], 0);
    assert!(out.contains("uciok\nreadyok\n"), "{out}");
    assert!(
        out.ends_with(concat!(
            "perft depth 3\nstart   8902\nkiwi    97862\npos3    2812\n",
            "pos4    9467\npos5    62379\npos6    89890\n"
        )),
        "{out}"
    );
}
