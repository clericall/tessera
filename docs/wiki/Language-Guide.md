# Language guide

Save this program as `bits.ter`. It counts set bits across three 64-bit integers.

```tessera
type Mask = u64;
const COUNT: i64 = 3;

fn total(masks: [Mask; COUNT]) -> i64 {
    var bits: i64 = 0;
    for i in 0..COUNT {
        bits += popcount(masks[i]) as i64;
    }
    bits
}

fn main() {
    let masks: [Mask; COUNT] = [0b0011, 0, 0xF0];
    let n = total(masks);
    let label = if n == 1 { " bit" } else { " bits" };
    putint(n);
    print_str(label);
}
```

```sh
tesserac run bits.ter
```

The three masks contribute two, zero and four set bits. The program prints `6 bits`.
Change the array to `[1, 0, 0]` to see `1 bit`.

## How the program works

- `type Mask = u64` gives the integer type another name. `COUNT` fixes the array length at compile time.
- `let` binds an immutable value. `var` lets `total` update its running count.
- `0..COUNT` visits indices 0, 1 and 2. Array access checks the index. Functions take arrays and structs by value and can return them.
- `popcount` counts set bits. The `as i64` cast converts the count to the accumulator type.
- The final `bits` expression gives `total` its return value. A trailing semicolon would discard that value.
- `if` selects the string to bind to `label`. `putint` leaves the line open and `print_str` finishes it with a newline.

## Try a compile-time table

From the repository root, run the [table example](https://github.com/clericall/tessera/blob/main/compiler/samples/tables.ter).

```sh
tesserac run compiler/samples/tables.ter
```

The compiler evaluates `square` for each entry. At runtime, `differences` returns the
gaps between successive squares. You should see `1`, `3` and `5` on separate lines.

See the [tutorial](https://github.com/clericall/tessera/blob/main/docs/language.md) for structs and file input,
the [reference](https://github.com/clericall/tessera/blob/main/docs/spec.md) for builtin signatures,
or [Compiler](Compiler.md) for execution modes.
