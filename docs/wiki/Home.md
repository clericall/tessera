# Tessera

Tessera is a statically typed language with a compiler written in Rust. Use `tesserac`
to run a `.ter` file as bytecode or build a native executable with `rustc`.

Start with [Getting Started](Getting-Started.md) to install
the compiler. Try this from the repository root with `tesserac` on your path.

```sh
tesserac run compiler/samples/hello.ter -- Ada
```

The program prints `Hello, Ada!`.

## Write and run programs

- [Language Guide](Language-Guide.md) walks through a program that counts bits in an array.
- [Compiler](Compiler.md) covers diagnostics, execution modes and build outputs.
- [Troubleshooting](Troubleshooting.md) covers installation, source errors and runtime issues.

## Explore the examples

- [Backend Development](Backend-Development.md) shows how [Buildboard](https://github.com/clericall/tessera/blob/main/apps/buildboard.ter) serves CI build status as JSON.
- [Chess Engine](Chess-Engine.md) shows how to run [the UCI engine](https://github.com/clericall/tessera/blob/main/engine/bb.ter), check move generation and try a trained evaluation network.

Find the [language reference](https://github.com/clericall/tessera/blob/main/docs/spec.md) and
[documentation index](https://github.com/clericall/tessera/blob/main/docs/README.md) in the repository.
For offline reading, open `docs/README.md` in your checkout.
