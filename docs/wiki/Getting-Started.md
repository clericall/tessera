# Getting started

## Install `tesserac`

Install a current stable Rust toolchain with Cargo and a linker for your platform.
If you already have a checkout, start in its root directory and skip the first two commands.

```sh
git clone https://github.com/clericall/tessera.git
cd tessera
cargo install --locked --path compiler/crates/tesserac
tesserac --version
```

If your shell cannot find `tesserac`, see [Troubleshooting](Troubleshooting.md).

## Run your first program

Save this as `program.ter` in the repository root. A copy lives in
[`compiler/samples/hello.ter`](https://github.com/clericall/tessera/blob/main/compiler/samples/hello.ter).

```tessera
fn main() {
    let name = if argc() > 0 { arg(0) } else { "Tessera" };
    putstr("Hello, ");
    print_str(concat(name, "!"));
}
```

```sh
tesserac check program.ter
tesserac run program.ter
tesserac run program.ter -- "Ada Lovelace"
```

`check` verifies the source. Both `run` commands compile to bytecode in memory.
The first prints `Hello, Tessera!`. The second prints `Hello, Ada Lovelace!`.
Everything after `--` goes to the program. Quotes keep the full name in one argument.

## Build an executable

Native builds use `rustc`. On Linux and macOS, run the executable from the current directory.

```sh
tesserac build program.ter -o app
./app Ada
```

On Windows, use PowerShell.

```powershell
tesserac build program.ter -o app.exe
.\app.exe Ada
```

Both versions print `Hello, Ada!`. Pass arguments directly to the executable.

Continue with the [Language Guide](Language-Guide.md)
or use the [compiler commands](Compiler.md) to save and run bytecode.
