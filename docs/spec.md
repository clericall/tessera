# Tessera language reference

This reference covers the language accepted by `tesserac`. Start with the [tutorial](language.md)
for complete programs or [Compiler](wiki/Compiler.md) for commands and build outputs.

## Programs and imports

Write UTF-8 source in `.ter` files. A runnable program needs one `main` function with no
parameters. Omit the return type for a successful exit, or return an integer exit status.
Use `argc()` and `arg(i)` for program arguments.

Top-level items are `import`, `type`, `struct`, `enum`, `const`, `static`, `fn` and `const fn`.
With `import "helpers.ter";` the compiler resolves the path relative to the importing file
and includes its definitions once, even through nested imports. All files share a namespace.
See [the engine entry point](../engine/bb.ter) for an example.

## Names and literals

Names are case-sensitive. Start with an ASCII letter or `_` and continue with ASCII letters,
digits or `_`. Whitespace and newlines separate tokens. Use `//` for a line comment
and `/* ... */` for a non-nesting block comment.

| Kind | Examples | Type |
| --- | --- | --- |
| Integer | `42`, `1_000`, `0xFF`, `0b1010` | The expected integer type, otherwise `i64` |
| Float | `1.5`, `2e-3` | The expected floating-point type, otherwise `f64` |
| Boolean | `true`, `false` | `bool` |
| Byte | `'A'`, `'\n'` | `i64` |
| String | `"hello"`, `"line\n"` | `str` |
| Unit | `()` | The result of a function with no return type |

String escapes include `\n`, `\r`, `\t`, `\0`, `\\` and `\"`. A byte literal holds one ASCII
character or escape. Use `\'` for a single quote. Indexing `s[i]` returns one byte as an `i64`
in the range 0 through 255. For example, `len("é")` is 2 and `"é"[0]` is 195.
Use `+` to join two strings and `==` or `!=` to compare their bytes.

## Types and conversions

- Signed integers are `i8`, `i16`, `i32` and `i64`. Unsigned integers are `u8`, `u16`, `u32` and `u64`. `isize` and `usize` currently use 64 bits.
- Integer arithmetic wraps at the result width. Signed division truncates toward zero. Integer division and remainder by zero fail.
- Binary integer operations use the larger operand width. The common type is unsigned if either operand is unsigned. Use `as` to make a conversion explicit, especially before comparing signed and unsigned values.
- Floating-point types are `f32` and `f64`. Mixing them yields `f64`. Cast before combining integers and floats, as in `(n as f64) / 2.0`.
- Assignments, calls and returns can convert between integer types or between float types. `as` also converts between numeric types and `bool`. A narrowing integer cast keeps the low bits.
- `type Mask = u64;` gives an existing type another name.

### Arrays, structs and enums

`[T; N]` is an array of `N` elements of type `T`. The length must be a nonnegative compile-time
integer. Use `[2, 3, 5]` for a list and `[0; N]` for repetition. `len(array)` gives the
element count as an `i64`. Array reads and writes check that `0 <= i` and `i < N`.
String indexing also checks bounds.

Declare a struct with `struct Point { x: i64, y: i64 }`. Supply each field once in a
literal such as `Point { x: 2, y: 4 }`. Read fields with `p.x`. Assignments, arguments
and returns copy array and struct values, including nested fields. Updating a copy leaves
the original value intact.

`enum Color { White = 0, Black }` defines the qualified names `Color::White` and
`Color::Black` with values 0 and 1. The enum name and its variants use `i64`. An omitted
value defaults to zero for the first variant and the previous value plus one thereafter.

## Bindings, functions and control flow

| Form | Meaning |
| --- | --- |
| `let x = expr;` | Immutable local. The compiler infers its type. |
| `var x: T = expr;` | Mutable local. The type annotation is optional with an initializer. |
| `const NAME: T = expr;` | Immutable compile-time value. |
| `static NAME: T = expr;` | Mutable global with a compile-time initializer. |
| `fn add(a: i64, b: i64) -> i64 { a + b }` | Typed parameters and an integer result. |
| `fn log(s: str) { print_str(s); }` | A function returning unit. |

Use `var` for a local you plan to update, including through a field or index such as
`board.cells[i]`. A `let` binding also protects its fields and elements from assignment.
Parameters hold mutable local copies.

The last expression before `}` supplies a block's value. For example,
`let area = { let side = 3; side * side };` binds `area` to 9. The name `side` stays
inside the block. A semicolon after `side * side` would discard the result.
A function can return its final expression or use `return value;` to exit early.
Use `return;` for an early exit from a unit function.

- `if condition { a } else { b }` selects one branch. A value-producing `if` needs an `else` and compatible branch types. Use `else if` to chain tests.
- `while condition { ... }` tests before each iteration. Conditions in `if` and `while` require `bool`.
- `for i in lo..hi { ... }` counts up from `lo` to the exclusive upper bound `hi`. The loop variable is an `i64`.
- `loop { ... }` repeats unconditionally. `break;` exits the innermost loop and `continue;` starts its next iteration.

### Compile-time evaluation

The compiler evaluates constants, static initializers and array lengths before execution.
Constant data can include numbers, booleans, strings and arrays. Use a pure `const fn`
to compute a value from its arguments and constants. It can update local variables, use
loops and call other constant functions. Keep I/O, mutable globals and calls to ordinary
functions out of these computations.

The evaluator limits work and nesting depth. Nested expressions and dependencies count
toward that depth. A cycle or a computation that exceeds a limit gives a compile-time error.
See [tables.ter](../compiler/samples/tables.ter) for a table of squares built with `const fn`.

## Operators

The rows run from highest to lowest precedence. Binary operators at the same level
group left to right, so `10 - 3 - 2` is 5. Assignment groups right to left.

| Operators | Purpose |
| --- | --- |
| `f(x)` `a[i]` `p.field` `as` | Call, index, field, cast |
| `-` `!` `~` | Negation, logical negation, bitwise complement |
| `*` `/` `%` | Product, quotient, integer remainder |
| `+` `-` | Addition or string concatenation, subtraction |
| `<<` `>>` | Shifts |
| `&` | Bitwise AND |
| `^` | Bitwise XOR |
| `\|` | Bitwise OR |
| `<` `<=` `>` `>=` | Ordering |
| `==` `!=` | Equality, inequality |
| `&&` | Logical AND |
| `\|\|` | Logical OR |
| `..` | Range in a `for` loop |
| `=` `+=` `-=` `*=` `/=` `%=` `&=` `^=` `\|=` `<<=` `>>=` | Assignment and compound assignment |

Booleans support `==`, `!=`, `!`, `&&` and `||`. `&&` skips the right operand when the left
is false. `||` skips it when the left is true. This lets `len(s) > 0 && s[0] == 'A'`
handle an empty string safely.

## Core builtins

### Bit operations

| Signature | Result |
| --- | --- |
| `popcount(x: u64) -> i32` | Number of set bits. |
| `ctz(x: u64) -> i32` | Number of trailing zero bits, 64 for zero. |
| `clz(x: u64) -> i32` | Number of leading zero bits, 64 for zero. |
| `pext(x: u64, mask: u64) -> u64` | Pack bits selected by `mask` into low bits, in increasing bit order. |
| `pdep(x: u64, mask: u64) -> u64` | Scatter low bits of `x` into the selected positions, clearing the others. |
| `rotl(x: u64, n: u64) -> u64` | Rotate left by `n` modulo 64. |
| `rotr(x: u64, n: u64) -> u64` | Rotate right by `n` modulo 64. |
| `clmul(a: u64, b: u64) -> u64` | Low 64 bits of the carryless product, using XOR for addition. |
| `btable_index(occ: u64, mask: u64, shift: i64) -> i64` | Chess table index, equivalent to `pext(occ, mask) as i64`. The `shift` argument is ignored. |

### Strings, arguments and streams

| Signature | Behavior |
| --- | --- |
| `len(s: str) -> i64` | Count bytes. |
| `substr(s: str, start: i64, count: i64) -> str` | Take up to `count` bytes. Clamp the starting offset and length to the available range. |
| `concat(a: str, b: str) -> str` | Join two byte strings. |
| `argc() -> i64` | Count arguments, excluding the program name. |
| `arg(index: i64) -> str` | Read a zero-based argument. An invalid index returns `""`. |
| `read_line() -> str` | Read standard input and strip the line ending. A blank line and EOF both yield `""`. |
| `print_str(s: str)` | Print a string value followed by a newline. |
| `print_i64(x: i64)`, `print_uint(x: u64)`, `print_bool(x: bool)` | Print a decimal integer or `true`/`false`, followed by a newline. |
| `putstr(s: str)`, `putint(x: i64)`, `putc(x: i64)` | Write a string, decimal integer or one byte without a newline. |
| `flush()` | Flush standard output. |
| `now_ms() -> i64` | Milliseconds since the Unix epoch. |

### Binary files

Relative paths start in the program's working directory. Reads advance the file position.
Multi-byte values use little-endian byte order. A short read returns `-1` and sets EOF.

| Signature | Behavior |
| --- | --- |
| `fopen(path: str) -> i64` | Open for reading. Return a handle or `-1` on failure. |
| `fsize(h: i64) -> i64` | File length in bytes or `-1` on failure. |
| `fseek(h: i64, absolute_offset: i64) -> i64` | Seek to an absolute byte offset. Success clears EOF and returns `0`. Failure returns `-1`. |
| `fread_u8(h: i64) -> i64` | Read one unsigned byte. |
| `fread_i16(h: i64) -> i64` | Read a signed 16-bit integer. |
| `fread_i32(h: i64) -> i64` | Read a signed 32-bit integer. |
| `feof(h: i64) -> bool` | True after a short read or for an invalid handle. |
| `fclose(h: i64) -> i64` | Close the handle. Return `0` on success or `-1` for an invalid handle. |

Check `feof(h)` **after** the read. Reading the final complete value leaves EOF false.
The next read sets it. A signed read can return a valid `-1` while EOF is false.

For HTTP, additional string helpers and persistence, see [Backend Development](wiki/Backend-Development.md)
and the [Buildboard instructions](../apps/README.md).

## Design proposals

The [historical draft](design.md) includes proposals for pointers, references, slices,
tuples, SIMD vectors, attributes and inline assembly. These features are outside the
current language. Use `tesserac check` to validate a program.
