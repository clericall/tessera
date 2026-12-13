# Tessera documentation

From the repository root, use a Rust toolchain with Cargo to install `tesserac` and run the greeting.

```sh
cargo install --locked --path compiler/crates/tesserac
tesserac run compiler/samples/hello.ter -- Ada
```

You should see `Hello, Ada!`.

## Guides and reference

| Task | Read |
| --- | --- |
| Install the compiler and build an executable | [Getting started](wiki/Getting-Started.md) |
| Write a program | [Language tutorial](language.md), [bit counting example](wiki/Language-Guide.md) and [samples](../compiler/samples/) |
| Look up syntax, types and core builtins | [Language reference](spec.md) |
| Choose a run mode or save bytecode | [Compiler commands](wiki/Compiler.md) |
| Serve CI build status as JSON | [Backend development](wiki/Backend-Development.md), [Buildboard source](../apps/buildboard.ter) and [app instructions](../apps/README.md) |
| Run the chess engine and verify move counts | [Chess engine](wiki/Chess-Engine.md) |
| Diagnose a build or runtime problem | [Troubleshooting](wiki/Troubleshooting.md) |

Start at [Wiki Home](wiki/Home.md) to browse these guides offline. The Markdown files in
`docs/wiki/` are the source for the GitHub wiki. GitHub creates its separate Git repository
when a maintainer saves the first page in the Wiki tab. To import all guides, save that page
as **Home** in Markdown with only `Import Tessera` in the body. The [wiki workflow](../.github/workflows/wiki.yml)
checks for that placeholder and skips any wiki containing other pages. To publish later
updates, run `python tools/publish_wiki.py` from a checkout with Git push access.

## Historical records

The [original design](design.md) describes proposed features. The [milestones](milestones/)
record earlier compiler and engine versions. Use the guides above for current build commands.

The [October 2026 results](results/) cover earlier builds on the [test machine](machine-profile.md).
The [parser fix](milestones/M9-precedence-fix.md) explains why the
[later matches](results/strength-2026-10-14-after-precedence-fix.md) supersede the initial results.
The [training report](results/trainer-2026-10-14.md) explains the validation split used in the
[data scaling experiment](results/data-scaling-2026-10-14.md).
