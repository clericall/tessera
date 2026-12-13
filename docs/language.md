# Writing Tessera programs

Use [Getting Started](wiki/Getting-Started.md) to install `tesserac`. Run these examples
from the repository root. Each example has its own `main` and fits in one file.

## Read a command-line argument

Open [hello.ter](../compiler/samples/hello.ter) and try both calls.

```sh
tesserac run compiler/samples/hello.ter
tesserac run compiler/samples/hello.ter -- "Ada Lovelace"
```

```text
Hello, Tessera!
Hello, Ada Lovelace!
```

The first run uses the default greeting. The second passes one argument after `--`.
`argc()` counts those arguments. `arg(0)` reads the first one, and `arg(i)` returns
`""` for an invalid index.

```tessera
fn main() {
    let name = if argc() > 0 { arg(0) } else { "Tessera" };
    putstr("Hello, ");
    print_str(concat(name, "!"));
}
```

`if` supplies a `str` in either branch. `let` makes `name` immutable. `putstr` leaves the
cursor on the same line. `print_str` accepts the string produced by `concat` and adds a newline.

## Update a copy

Save this as `score.ter`. The program gives White one point and prints the old and new scores.

```tessera
enum Color { White = 0, Black = 1 }
struct Score { points: [i64; 2] }

fn award(score: Score, side: i64) -> Score {
    var next = score;
    next.points[side] += 1;
    next
}

fn main() {
    let start = Score { points: [0; 2] };
    let result = award(start, Color::White);
    print_i64(start.points[Color::White]);
    print_i64(result.points[Color::White]);
}
```

```sh
tesserac check score.ter
tesserac run score.ter
```

You should see `0` and `1` on separate lines. `Color::White` is the integer index 0.
The array has two elements, both initialized to zero. `award` takes `Score` by value,
updates a mutable local declared with `var`, and returns it through the final expression
`next`. You could also end the function with `return next;`.

## Compute a table and return an array

Run [tables.ter](../compiler/samples/tables.ter) to see the gaps between successive squares.

```sh
tesserac run compiler/samples/tables.ter
```

1. The compiler calls the pure `const fn square` to fill `SQUARES` with `[0, 1, 4, 9]`.
2. `GAPS` is one less than `COUNT`. At runtime, `differences` allocates a local array with room for three results.
3. `for i in 0..GAPS` visits 0, 1 and 2. The largest index read from `values` is `i + 1`, or 3. Each access checks the array bounds.
4. `differences` returns the array by value. The program prints `1`, `3` and `5` on separate lines.

To try a mutable global, run [statics.ter](../compiler/samples/statics.ter).
Each call to `bump` updates the same `static ACC`.

## Read the last byte of a file

Save this as `last.ter`. It takes a path, checks the file size and seeks to the last byte.

```tessera
fn main() -> i64 {
    if argc() != 1 { return 1; }
    let h = fopen(arg(0));
    if h < 0 { return 1; }

    let size = fsize(h);
    if size <= 0 || fseek(h, size - 1) != 0 {
        fclose(h);
        return 1;
    }

    let byte = fread_u8(h);
    let short = feof(h);
    fclose(h);
    if short { return 1; }
    print_i64(byte);
    0
}
```

```sh
tesserac run last.ter -- compiler/samples/hello.ter
```

The sample ends in a newline, so the program prints `10`. `||` skips the seek if the
file is empty or the size lookup fails. A successful seek clears EOF. Reading the last
byte succeeds. A subsequent read would return `-1` and set EOF. This distinction matters
for `fread_i16` and `fread_i32`, where `-1` can also be a valid number.

## Next steps

- [Count bits in an array](wiki/Language-Guide.md) and look up the [bit operations](spec.md#bit-operations).
- [Run Buildboard](../apps/README.md) and read about the [HTTP, string and persistence builtins](wiki/Backend-Development.md).
- [Build the chess engine](wiki/Chess-Engine.md) to see how [`import`](../engine/bb.ter) combines multiple files.
