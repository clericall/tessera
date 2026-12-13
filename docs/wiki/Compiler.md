# Compiler

Install `tesserac` with [Getting Started](Getting-Started.md).
The commands below use `program.ter` from that page. Run `tesserac --help` for the command list
and `tesserac --version` to identify your installation.

## Start a project

`tesserac new demo` writes a greeting to `demo/main.ter`. `tesserac new api --server`
creates an HTTP service with two routes and a local module. The target directory must
be new. Run `tesserac run api/main.ter` and follow the [backend guide](Backend-Development.md).

## Run a program

| Command | Execution mode |
| --- | --- |
| `tesserac run program.ter` | Compile to bytecode in memory and execute it. This is the default. |
| `tesserac run program.ter --interpret` | Walk the checked expression tree. Use this to compare results during debugging. |
| `tesserac run program.ter --native` | Generate Rust, compile with `rustc` and run the executable. |
| `tesserac run app.tbc` | Execute a saved bytecode file. |

Put compiler options before `--` and program arguments after it. The general form is
`tesserac run program.ter [--native|--interpret] -- args...`.
Each command below prints `Hello, Ada!`.

```sh
tesserac run program.ter -- Ada
tesserac run program.ter --interpret -- Ada
tesserac run program.ter --native -- Ada
```

`argc()` counts program arguments and `arg(0)` returns the first. The program name is excluded.
An invalid index returns `""`.

## Save the output

Use `-o` to name the output file. `build` defaults to `--emit native` for a standalone
program. Choose bytecode for execution with `tesserac` or Rust source to inspect the generated code.

```sh
tesserac build program.ter -o app
tesserac build program.ter --emit bytecode -o app.tbc
tesserac run app.tbc
tesserac run app.tbc -- Ada
tesserac build program.ter --emit rust -o app.rs
```

On Windows, use `-o app.exe` for the native executable. Keep the `.tbc` extension so
`run` recognizes saved bytecode. Once you have `tesserac`, bytecode and tree execution
need no external compiler.

## Native CPU tiers

Native compilation requires `rustc` and a working linker. Use `--tier` with a native
`build` or `run --native`. Choose a tier supported by the CPU where the program will run.

| Tier | CPU requirements |
| --- | --- |
| `a` (default) | Standard `rustc` target settings |
| `b` | x86-64 with POPCNT |
| `c` | x86-64 with POPCNT, AVX2 and BMI2 |

```sh
tesserac build program.ter -o app --tier a
```

## Inspect source

| Command | What to look for |
| --- | --- |
| `tesserac lex program.ter` | Tokens and their locations, including literal boundaries. |
| `tesserac parse program.ter` | The syntax tree, including how operators group and imports expand. |
| `tesserac check program.ter` | Name resolution, types and compile-time evaluation errors. |
| `tesserac check program.ter --dump` | The compiler's typed representation after a successful check. |

Use [Troubleshooting](Troubleshooting.md) for common diagnostics.
The [language reference](https://github.com/clericall/tessera/blob/main/docs/spec.md) gives the operator order and builtin signatures.
