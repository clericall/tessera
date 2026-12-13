use std::{
    env, fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tessera_check::Program;

pub fn build(program: &Program, tier: char, output: &Path) -> Result<(), String> {
    let mut cmd = Command::new(env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()));
    cmd.args([
        "--edition=2021",
        "--crate-name=tessera_program",
        "-O",
        "-C",
        "overflow-checks=off",
    ]);
    if tier != 'a' {
        if !cfg!(target_arch = "x86_64") {
            return Err("tiers b and c require x86-64".into());
        }
        cmd.args([
            "-C",
            if tier == 'b' {
                "target-feature=+popcnt"
            } else {
                "target-feature=+popcnt,+avx2,+bmi2"
            },
        ]);
    }
    // Feeding rustc on stdin avoids a source file beside the user's program.
    let source = tessera_backend_rust::emit_rust(program);
    let mut child = cmd
        .arg("-o")
        .arg(output)
        .arg("-")
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| {
            format!("cannot start rustc ({e}). Install Rust or use `build --emit bytecode`.")
        })?;
    let write = child.stdin.take().unwrap().write_all(source.as_bytes());
    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("rustc exited with {status}"));
    }
    write.map_err(|e| format!("cannot send native program to rustc: {e}"))
}

pub fn run(program: &Program, tier: char, args: &[String]) -> Result<i32, String> {
    let dir = env::temp_dir().join(format!(
        "tesserac-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    fs::create_dir(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let exe = dir.join(format!("run{}", env::consts::EXE_SUFFIX));
    let result = build(program, tier, &exe).and_then(|()| {
        Command::new(&exe)
            .args(args)
            .status()
            .map(|status| status.code().unwrap_or(1))
            .map_err(|e| format!("cannot run {}: {e}", exe.display()))
    });
    let _ = fs::remove_dir_all(dir);
    result
}
