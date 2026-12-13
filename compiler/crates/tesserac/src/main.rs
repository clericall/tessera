//! Tessera command-line driver. All execution modes consume the same typed IR.
mod native;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use tessera_check::{check, Program, Type};
use tessera_diag::SourceFile;
use tessera_lexer::{tokenize, Tok};
use tessera_parser::parse_file_mapped;
use tessera_vm::Vm;

const HELP: &str = "Tessera compiler

  tesserac new <directory> [--server]         Create a greeting or HTTP service
  tesserac check <file.ter> [--dump]          Check types, optionally print typed IR
  tesserac lex <file.ter>                     List tokens and locations
  tesserac parse <file.ter>                   Show syntax after import expansion
  tesserac run <file.ter> [--native | --interpret] [--tier a|b|c] [-- args...]
  tesserac run <file.tbc> [-- args...]        Run saved Tessera bytecode
  tesserac build <file.ter> [-o output] [--emit native|bytecode|rust] [--tier a|b|c]

Run uses Tessera bytecode by default. Build produces a native executable with rustc.
Tier a is portable. The x86-64 tiers b and c enable POPCNT and AVX2/BMI2 respectively.
Use --version to print the compiler version.";

fn new_project(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let dir = args
        .next()
        .filter(|s| !s.starts_with('-') && !s.is_empty())
        .ok_or("expected a new directory name")?;
    let server = match args.next().as_deref() {
        None => false,
        Some("--server") if args.next().is_none() => true,
        _ => return Err("usage: tesserac new <directory> [--server]".into()),
    };
    let dir = Path::new(&dir);
    fs::create_dir(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let source = if server {
        fs::write(
            dir.join("http.ter"),
            include_str!("../../../../std/http.ter"),
        )
        .map_err(|e| format!("cannot write http.ter: {e}"))?;
        include_str!("../templates/server.ter")
    } else {
        include_str!("../../../samples/hello.ter")
    };
    let entry = dir.join("main.ter");
    fs::write(&entry, source).map_err(|e| format!("cannot write {}: {e}", entry.display()))?;
    println!(
        "Created {}\nRun with tesserac run \"{}\"",
        dir.display(),
        entry.display()
    );
    Ok(())
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Mode {
    Bytecode,
    Interpret,
    Native,
    Rust,
}

struct Options {
    command: String,
    path: PathBuf,
    mode: Mode,
    output: Option<PathBuf>,
    tier: char,
    dump: bool,
    args: Vec<String>,
}

fn options(command: String, mut rest: impl Iterator<Item = String>) -> Result<Options, String> {
    let build = command == "build";
    let run = command == "run";
    if !matches!(
        command.as_str(),
        "build" | "run" | "check" | "lex" | "parse"
    ) {
        return Err(format!("unknown command `{command}`"));
    }
    let (mut path, mut output, mut mode, mut tier) = (None, None, None, None);
    let mut args = Vec::new();
    let mut dump = false;
    while let Some(arg) = rest.next() {
        let mut next = || {
            rest.next()
                .filter(|s| !s.starts_with('-') && !s.is_empty())
                .ok_or_else(|| format!("missing value for `{arg}`"))
        };
        match arg.as_str() {
            "--" if run => {
                args.extend(rest);
                break;
            }
            "--native" if run && mode.is_none() => mode = Some(Mode::Native),
            "--interpret" if run && mode.is_none() => mode = Some(Mode::Interpret),
            "--dump" if command == "check" => dump = true,
            "-o" if build && output.is_none() => output = Some(PathBuf::from(next()?)),
            "--tier" if (build || run) && tier.is_none() => {
                tier = Some(match next()?.to_ascii_lowercase().as_str() {
                    "a" | "1" => 'a',
                    "b" | "2" => 'b',
                    "c" | "3" => 'c',
                    _ => return Err("expected tier a, b or c".into()),
                });
            }
            "--emit" if build && mode.is_none() => {
                mode = Some(match next()?.as_str() {
                    "bytecode" => Mode::Bytecode,
                    "rust" => Mode::Rust,
                    "native" => Mode::Native,
                    _ => return Err("expected --emit native, bytecode or rust".into()),
                });
            }
            _ if !arg.starts_with('-') && path.is_none() => path = Some(PathBuf::from(arg)),
            _ => return Err(format!("unexpected argument `{arg}` for {command}")),
        }
    }
    let path = path.ok_or("missing input file")?;
    let mode = mode.unwrap_or(if build { Mode::Native } else { Mode::Bytecode });
    if tier.is_some() && mode != Mode::Native {
        return Err("--tier requires native compilation".into());
    }
    if path.extension().is_some_and(|ext| ext == "tbc") && !(run && mode == Mode::Bytecode) {
        return Err("use `tesserac run file.tbc` to execute bytecode".into());
    }
    Ok(Options {
        command,
        path,
        mode,
        output,
        tier: tier.unwrap_or('a'),
        dump,
        args,
    })
}

fn lex(path: &Path) -> Result<(), String> {
    let src = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let sf = SourceFile::new(path.display().to_string(), src);
    let (tokens, errors) = tokenize(&sf.src);
    for e in &errors {
        eprint!(
            "{}",
            sf.render(
                "E0001",
                &e.message,
                (e.span.lo, e.span.hi),
                "",
                e.help.as_deref().unwrap_or_default()
            )
        );
    }
    if !errors.is_empty() {
        return Err(format!("{} lexical error(s)", errors.len()));
    }
    for token in tokens {
        let (line, col) = sf.line_col(token.span.lo);
        let text = if token.tok == Tok::Eof {
            "<eof>"
        } else {
            token.text(&sf.src)
        };
        println!("{line:>4}:{col:<3} {:<9?} {text}", token.tok);
    }
    Ok(())
}

fn report(path: &str, src: &str, error: &tessera_parser::ParseError) {
    let sf = SourceFile::new(path, src);
    eprint!(
        "{}",
        sf.render(
            "E0002",
            &error.message,
            (error.span.lo, error.span.hi),
            "",
            error.help.as_deref().unwrap_or_default()
        )
    );
}

fn execute(opts: Options) -> Result<i32, String> {
    let path = &opts.path;
    let mut vm = Vm::interactive();
    vm.set_args(opts.args.clone());
    if path.extension().is_some_and(|ext| ext == "tbc") {
        let code = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        return tessera_bytecode::execute(&code, &mut vm).map(|n| n as i32);
    }
    if opts.command == "lex" {
        return lex(path).map(|_| 0);
    }
    let (module, errors, imported, origins) = parse_file_mapped(path);
    if !errors.is_empty() || !imported.is_empty() {
        let src = fs::read_to_string(path).unwrap_or_default();
        for e in &errors {
            report(&path.display().to_string(), &src, e);
        }
        for e in &imported {
            report(&e.path, &e.src, &e.err);
        }
        return Err(format!("{} source error(s)", errors.len() + imported.len()));
    }
    if opts.command == "parse" {
        println!("parsed {} item(s) OK\n{module:#?}", module.items.len());
        return Ok(0);
    }
    let (prog, errors) = check(&module);
    for e in &errors {
        let sf = if let Some((origin, src)) = e.item_index.and_then(|i| origins.get(i)) {
            SourceFile::new(origin, &**src)
        } else {
            SourceFile::new(
                path.display().to_string(),
                fs::read_to_string(path).unwrap_or_default(),
            )
        };
        eprint!(
            "{}",
            sf.render(
                "E0003",
                &e.message,
                (e.span.lo, e.span.hi),
                "",
                e.help.as_deref().unwrap_or_default()
            )
        );
    }
    if !errors.is_empty() {
        return Err(format!("{} type error(s)", errors.len()));
    }
    if opts.command == "check" {
        println!("typechecked OK: {} function(s)", prog.funcs.len());
        if opts.dump {
            println!("{prog:#?}");
        }
        return Ok(0);
    }
    let main = prog
        .funcs
        .iter()
        .find(|f| f.name == "main")
        .ok_or("missing `fn main()` entry point")?;
    if main.arity != 0 || !(main.ret.is_int() || main.ret == Type::Unit) {
        return Err("`main` must take no parameters and return an integer or unit".into());
    }
    if opts.command == "build" {
        let output = opts.output.clone().unwrap_or_else(|| {
            path.with_extension(match opts.mode {
                Mode::Bytecode => "tbc",
                Mode::Rust => "rs",
                _ => env::consts::EXE_EXTENSION,
            })
        });
        if let Ok(existing) = output.canonicalize() {
            if path.canonicalize().as_ref().ok() == Some(&existing)
                || origins.iter().any(|(file, _)| {
                    Path::new(file).canonicalize().ok().as_ref() == Some(&existing)
                })
            {
                return Err("output would overwrite the input or an imported file".into());
            }
        }
        build(&prog, &output, &opts)?;
        println!("built {}", output.display());
        return Ok(0);
    }
    match opts.mode {
        Mode::Interpret => {
            vm.load_program(&prog);
            vm.run_main()
                .map(|n| n as i32)
                .map_err(|e| format!("runtime error: {e}"))
        }
        Mode::Bytecode => {
            tessera_bytecode::execute(&tessera_bytecode::compile(&prog)?, &mut vm).map(|n| n as i32)
        }
        Mode::Native => native::run(&prog, opts.tier, &opts.args),
        Mode::Rust => unreachable!(),
    }
}

fn build(prog: &Program, output: &Path, opts: &Options) -> Result<(), String> {
    let bytes = match opts.mode {
        Mode::Native => return native::build(prog, opts.tier, output),
        Mode::Bytecode => tessera_bytecode::compile(prog)?,
        Mode::Rust => tessera_backend_rust::emit_rust(prog).into_bytes(),
        Mode::Interpret => unreachable!(),
    };
    fs::write(output, bytes).map_err(|e| format!("cannot write {}: {e}", output.display()))
}

fn main() {
    let mut args = env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "--help".into());
    match command.as_str() {
        "new" => {
            if let Err(error) = new_project(args) {
                eprintln!("error: {error}");
                std::process::exit(2);
            }
            return;
        }
        "--help" | "-h" | "help" => {
            println!("{HELP}");
            return;
        }
        "--version" | "-V" => {
            println!("tesserac {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        _ => {}
    }
    let opts = options(command, args).unwrap_or_else(|e| {
        eprintln!("error: {e}\nTry `tesserac --help`.");
        std::process::exit(2);
    });
    // Recursive descent and reference interpretation need more than the small
    // default Windows stack for real programs. Bytecode uses its own stack.
    let worker = std::thread::Builder::new()
        .stack_size(32 * 1024 * 1024)
        .spawn(move || execute(opts));
    let result = worker.map_err(|e| e.to_string()).and_then(|thread| {
        thread
            .join()
            .unwrap_or_else(|_| Err("internal compiler error".into()))
    });
    std::process::exit(result.unwrap_or_else(|e| {
        eprintln!("error: {e}");
        1
    }));
}
