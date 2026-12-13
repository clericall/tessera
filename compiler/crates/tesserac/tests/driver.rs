mod support;
use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};
use support::*;

#[test]
fn standalone_bytecode_needs_no_source_or_host_toolchain() {
    let temp = Scratch::new("standalone");
    let input = temp.0.join("args.ter");
    let output = temp.0.join("my app.tbc");
    fs::write(
        &input,
        r#"fn main() -> i64 { print_str(arg(0)); return 6 + argc(); }"#,
    )
    .unwrap();
    success(
        compiler()
            .arg("build")
            .arg(&input)
            .args(["--emit", "bytecode", "-o"])
            .arg(&output)
            .env("PATH", "")
            .env("RUSTC", "unavailable"),
    );
    fs::remove_file(input).unwrap();
    let result = compiler()
        .arg("run")
        .arg(&output)
        .args(["--", "--tier c"])
        .env("PATH", "")
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(7), "{result:?}");
    assert_eq!(result.stdout, b"--tier c\n");
    let mut bytes = fs::read(&output).unwrap();
    bytes.truncate(bytes.len() / 2);
    fs::write(&output, bytes).unwrap();
    let rejected = compiler().arg("run").arg(&output).output().unwrap();
    assert_eq!(rejected.status.code(), Some(1));
    assert!(!String::from_utf8_lossy(&rejected.stderr).contains("panicked"));
}

#[test]
fn usage_errors_and_invalid_entry_points_are_diagnostics() {
    let sample = "compiler/samples/fib.ter";
    for args in [
        vec!["build", sample, "-o"],
        vec!["run", sample, "--typo"],
        vec!["build", sample, "--tier", "q"],
        vec!["run", sample, "--interpret", "--native"],
    ] {
        let out = compiler().args(&args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?} {out:?}");
    }
    let dir = Scratch::new("entry");
    let src = dir.0.join("entry.ter");
    for program in [
        "fn f() {}",
        "fn main(n: i64) -> i64 { n }",
        "fn main() -> str { \"oops\" }",
    ] {
        fs::write(&src, program).unwrap();
        let out = compiler().arg("run").arg(&src).output().unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&out.stderr).contains("main"));
    }
}

#[test]
fn errors_point_into_the_correct_module_even_for_overlapping_spans() {
    let dir = Scratch::new("spans");
    let root = dir.0.join("root.ter");
    let lib = dir.0.join("nested.ter");
    fs::write(
        &root,
        "fn main() -> i64 { return child(); }\nimport \"nested.ter\";",
    )
    .unwrap();
    for (command, bad) in [
        ("parse", "fn child( {}"),
        ("check", "fn child() -> i64 { return nope; }"),
    ] {
        fs::write(&lib, bad).unwrap();
        let out = compiler().arg(command).arg(&root).output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && stderr.contains("nested.ter:1:") && stderr.contains(bad),
            "{stderr}"
        );
    }
    let valid = "fn child() -> i64 { return 8; }";
    fs::write(&lib, valid).unwrap();
    let out = compiler()
        .arg("build")
        .arg(&root)
        .args(["--emit", "rust", "-o"])
        .arg(&lib)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert_eq!(fs::read_to_string(lib).unwrap(), valid);
}

#[test]
fn published_examples_typecheck() {
    let dir = Scratch::new("guides");
    let src = dir.0.join("snippet.ter");
    fs::copy(root().join("std/http.ter"), dir.0.join("http.ter")).unwrap();
    for guide in [
        "README.md",
        "docs/language.md",
        "docs/wiki/Backend-Development.md",
        "docs/wiki/Getting-Started.md",
        "docs/wiki/Language-Guide.md",
    ] {
        let doc = fs::read_to_string(root().join(guide)).unwrap();
        for block in doc.split("```tessera").skip(1) {
            let code = block.split_once("```").unwrap().0;
            let import = if code.contains("req: Request") {
                "import \"http.ter\";\n"
            } else {
                ""
            };
            fs::write(&src, format!("{import}{code}")).unwrap();
            let out = compiler().arg("check").arg(&src).output().unwrap();
            assert!(
                out.status.success(),
                "{guide} {code}\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }
}

#[test]
fn samples_agree_with_reference_output() {
    for (file, expected) in [
        ("fib", "fib(10) =\n89\n"),
        ("hello", "Hello, Tessera!\n"),
        ("tables", "1\n3\n5\n"),
        ("statics", "7\n5\n8\n15\n8\n"),
        ("structs", "19\n13\n2\n44\n"),
        ("str", "5\n372\nfirst is H\nlast is O\n"),
        ("probe_mailbox", "67\n"),
        ("probe_lang", "13\n"),
        ("pop", "popcount(0xF0F0) =\n8\n"),
        ("zero", "42\n0\n7\n"),
        ("ok", "8\n"),
    ] {
        for interpret in [false, true] {
            let mut cmd = compiler();
            cmd.args(["run", &format!("compiler/samples/{file}.ter")]);
            if interpret {
                cmd.arg("--interpret");
            }
            assert_eq!(success(&mut cmd).stdout, expected.as_bytes(), "{cmd:?}");
        }
    }
}

#[test]
fn arithmetic_control_flow_globals_and_files_agree_across_backends() {
    let dir = Scratch::new("parity");
    let src = dir.0.join("program.ter");
    let data = dir.0.join("test data");
    fs::write(&data, [0xff, 0xff, 0xfe, 0x44, 0x33, 0x22, 0x11]).unwrap();
    fs::write(
        &src,
        r#"
        const fn square(i: i64) -> i64 { return i * i; }
        const SIZE: i64 = square(2);
        static nums: [i16; SIZE] = [1, -2, 3, 4];
        fn rotate(a: [i16; 4]) -> [i16; 4] { [a[1], a[2], a[3], a[0]] }
        fn main() -> i64 {
            let x: u64 = 0x8000000000000000;
            print_uint(x >> 63);
            print_uint(pext(pdep(5, 42), 42));
            print_i64(ctz(0));
            let a: f32 = -1.5;
            print_i64((a * 4.0) as i64);
            print_i64(rotate(nums)[0]);
            var n: u8 = 255;
            n += 2;
            print_i64(n);
            let h = fopen(arg(0));
            print_i64(fsize(h));
            print_i64(fread_i16(h));
            print_bool(feof(h));
            print_i64(fread_u8(h));
            print_i64(fread_i32(h));
            print_i64(fread_i16(h));
            print_bool(feof(h));
            print_i64(fseek(h, 2));
            print_bool(feof(h));
            print_i64(fread_u8(h));
            print_i64(fclose(h));
            return 0;
        }
    "#,
    )
    .unwrap();
    for mode in [None, Some("--interpret"), Some("--native")] {
        let out = success(
            compiler()
                .arg("run")
                .arg(&src)
                .args(mode)
                .arg("--")
                .arg(&data),
        );
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            "1\n5\n64\n-6\n-2\n1\n7\n-1\nfalse\n254\n287454020\n-1\ntrue\n0\nfalse\n254\n0\n"
        );
    }
}

#[test]
fn native_engine_perft_and_uci() {
    let dir = Scratch::new("engine");
    let exe = dir
        .0
        .join(format!("engine{}", std::env::consts::EXE_SUFFIX));
    let mut build = compiler();
    build.args(["build", "engine/bb.ter", "-o"]).arg(&exe);
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("avx2")
        && is_x86_feature_detected!("bmi2")
        && is_x86_feature_detected!("popcnt")
    {
        build.args(["--tier", "c"]);
    }
    success(&mut build);
    let mut child = Command::new(&exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"uci\nisready\nperft 3\nposition startpos moves e2e4 e7e5\ngo depth 2\nquit\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success(), "{stdout}");
    for line in [
        "uciok",
        "readyok",
        "start   8902",
        "kiwi    97862",
        "pos3    2812",
        "pos4    9467",
        "pos5    62379",
        "pos6    89890",
    ] {
        assert!(
            stdout.lines().any(|s| s == line),
            "expected {line} in {stdout}"
        );
    }
    assert!(stdout
        .lines()
        .any(|s| s.starts_with("bestmove ") && s != "bestmove 0000"));
}
