# Troubleshooting

## The shell cannot find `tesserac`

Run `cargo --version` and `rustc --version` to check your Rust installation. From the
directory that contains `compiler/`, run `cargo install --locked --path compiler/crates/tesserac`.
Add Cargo's binary directory to `PATH` if needed. The usual location is `$HOME/.cargo/bin`
on Linux and macOS or `%USERPROFILE%\.cargo\bin` on Windows. Open a new terminal and
run `tesserac --version`.

## A native build fails

Run `tesserac check program.ter` to catch source errors first. For a missing `rustc`
or linker, check the Rust toolchain and the platform build tools. Windows users with
the MSVC toolchain need the Visual Studio build tools and Windows SDK. With an installed
`tesserac` you can run `tesserac run program.ter` using the built-in bytecode engine.

If an executable fails with an illegal instruction on another CPU, rebuild with
`tesserac build program.ter -o app --tier a`. Use `-o app.exe` on Windows.

## A saved bytecode file fails to run

Keep the `.tbc` extension and run `tesserac run app.tbc`. If the compiler reports
invalid bytecode, rebuild it from source with the installed `tesserac`.

```sh
tesserac build program.ter --emit bytecode -o app.tbc
tesserac run app.tbc
```

## A source file fails to check

| Symptom | What to check |
| --- | --- |
| Import fails | Resolve the path relative to the file containing `import`. Include the `.ter` extension. |
| Assignment fails | Use `var` for a local you update, including updates through a field or array index. |
| A function is missing a result | Check for a semicolon after the last expression. Supply both branches of a value-producing `if`. |
| A constant fails to evaluate | Keep I/O and mutable globals out of `const fn`. Check that the computation terminates within the compiler's limits. |
| `bad.ter` fails to parse | This sample contains deliberate errors for testing diagnostics. Try [hello.ter](https://github.com/clericall/tessera/blob/main/compiler/samples/hello.ter) for a working program. |

## Input or output looks wrong

| Symptom | What to check |
| --- | --- |
| `arg(0)` is empty | Use `tesserac run program.ter -- "my file.bin"`. Check `argc()` before indexing. |
| `fopen` returns `-1` | Resolve the path from the program's working directory. Check that the file exists and is readable. |
| A read returns `-1` | Check `feof(h)` after reading. A signed value of `-1` can be valid data. A successful `fseek` clears EOF. |
| Output has extra line breaks | Each `print_*` appends a newline. Use `putstr`, `putint` and `putc` to build a line in parts. |
| The engine appears idle | Send `uci` and `isready` on separate lines. An empty input line ends the session. |
| The engine reports `nnue load failed` | Check the path, the `.tnn` version (1) and the hidden width (32). |

See [Compiler](Compiler.md) for inspection commands or
[Chess Engine](Chess-Engine.md) for a complete session.
