# Tessera

<img src="tessera-mosaic.png" alt="Tessera mosaic" width="112" align="right" />

Tessera is a small, statically typed language for developer tools, local HTTP services and bit-heavy programs. Its compiler, `tesserac`, builds and runs its own bytecode. You can also compile a program to a standalone native executable through Rust. Neither path generates C or invokes Clang.

[Getting started](docs/wiki/Getting-Started.md) · [Language tutorial](docs/language.md) · [Reference](docs/spec.md) · [Wiki](docs/wiki/Home.md) · [Compiler commands](docs/wiki/Compiler.md)

## Run a service

Install a current stable Rust toolchain with Cargo and a platform linker. From the repository root, run

```sh
cargo install --locked --path compiler/crates/tesserac
tesserac run apps/buildboard.ter
```

You can also download a Windows or Linux artifact from a successful [Tessera workflow](https://github.com/clericall/tessera/actions/workflows/compiler.yml). It contains `tesserac`, Buildboard and the compiled `buildboard.tbc` file. On Linux, use `chmod +x tesserac buildboard` after extracting the archive. Run `./tesserac run buildboard.tbc` on Linux or `.\tesserac.exe run buildboard.tbc` on Windows.

[Buildboard](apps/README.md) records the latest result of each local build or test job. Publish an update and read it back from a second terminal. Use `curl.exe` in Windows PowerShell.

```sh
curl -fsS -X PUT --data-binary passed http://127.0.0.1:8080/builds/compiler
curl -fsS http://127.0.0.1:8080/builds/compiler
```

Buildboard writes `buildboard-compiler.json` to the current directory. Restart the service and the result is still there. The [app guide](apps/README.md) includes a shell script that reports the exit status of a real test run.

### Why use Tessera for a backend?

For a small service such as a webhook receiver or build monitor, the runtime supplies HTTP, JSON string escaping, timestamps and file I/O. You can keep the routing and validation in ordinary typed functions. The compiler checks calls across imported modules, and a native build packages the runtime with the program. There are no third-party Cargo dependencies.

To create a service of your own, stop Buildboard with Ctrl+C and run these commands in a directory where `api` does not yet exist.

```sh
tesserac new api --server
tesserac run api/main.ter
```

The generated `api/main.ter` handles `GET /health` and `POST /echo`. Edit `route` to add endpoints. The project includes a local `http.ter` module and runs independently of the Tessera checkout.

For example, a handler using [`std/http.ter`](std/http.ter) can return JSON like this.

```tessera
fn health(req: Request) -> i64 {
    if req.method != "GET" {
        return reply_error(req, 405, "use GET");
    }
    return reply_json(req, 200, "{\"ok\":true}");
}
```

The [backend guide](docs/wiki/Backend-Development.md) shows a complete server. The current HTTP runtime handles one connection at a time and uses plain HTTP. Buildboard binds to loopback by default and suits low-volume internal automation.

## Write a program

Save this as `greet.ter`.

```tessera
fn main() {
    let name = if argc() > 0 { arg(0) } else { "Tessera" };
    print_str("Hello, " + name + "!");
}
```

```sh
tesserac check greet.ter
tesserac run greet.ter -- Ada
tesserac build greet.ter --emit bytecode -o greet.tbc
tesserac run greet.tbc -- Ada
```

Both runs print `Hello, Ada!`. Once installed, `tesserac` can check, compile and run bytecode without any external compiler. It also includes a tree interpreter for debugging with `run --interpret`.

For a standalone executable, `tesserac build greet.ter` uses `rustc` and your system linker. Run `./greet Ada` on Unix or `.\greet.exe Ada` on Windows. `build --emit rust` saves the generated Rust for inspection.

## Explore the language

- [Buildboard](apps/buildboard.ter) uses imports, strings, typed request handlers, persistent data and HTTP.
- [Compile-time tables](compiler/samples/tables.ter) use `const fn`, fixed-size arrays, range loops and array returns.
- [The UCI chess engine](engine/bb.ter) uses 64-bit bitboards, population counts, bit extraction, position structs and large static tables. Run `tesserac run engine/bb.ter --native` and enter `perft 3` to check six positions. See the [engine guide](docs/wiki/Chess-Engine.md) for move search and neural evaluation.

The [reference](docs/spec.md) describes supported language features. The [original design](docs/design.md) also covers proposals such as slices, pointers and SIMD types. The [engine measurements](docs/results/) document earlier compiler versions and the [machine used for those tests](docs/machine-profile.md).

## Work on the compiler

```sh
cargo test --locked --manifest-path compiler/Cargo.toml --workspace
cargo build --release --locked --manifest-path compiler/Cargo.toml -p tesserac
```

The [workspace](compiler/crates/) contains the lexer, parser, checker, constant evaluator, bytecode compiler, interpreter and Rust backend. [End-to-end tests](compiler/crates/tesserac/tests/) run programs, start Buildboard on a temporary port and verify the engine's move counts.

[MIT license](LICENSE)
