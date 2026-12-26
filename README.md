# Kite

Kite is a small programming language and this is its compiler. Around 1,500 lines of Rust code translate Kite code directly into x86-64 assembly (without using LLVM or a parser generator). I developed this to explore how compilers work.

```rust
fn fib(n: int) -> int {
    if n < 2 { return n; }
    return fib(n - 1) + fib(n - 2);
}

fn main() {
    print(fib(38));
}
```

Kite includes 64-bit integers and boolean values. Arrays of integers are supported together with `if` statements and `while` and `for` (range) loops. Functions may also call themselves. Values can be declared as unchangeable (`let`) or changeable (`var`). Errors specify precisely where they occur:

```
error: cannot assign to `x`: it was declared with `let` (use `var` for a mutable variable)
  --> tests/errors/immutable.kite:2:24
   |
  2| fn main() { let x = 1; x = 2; }
   |                        ^
```

During program execution, Kite also checks for errors. Going beyond the end of an array and dividing by zero cause program termination and print the relevant line number.

Larger programs are provided in `examples/` (Mandelbrot, Game of Life and N-Queens).

## How it works

There are five stages in processing programs. Each is in a separate file in `src/`:

1. `lexer.rs` breaks text up into tokens.
2. `parser.rs` constructs a tree from tokens.
3. `check.rs` checks types and detects, for example, attempts to alter `let` variables and failure to return from functions.
4. `fold.rs` simplifies the tree. It pre-calculates mathematical expressions involving constants and removes code which cannot execute.
5. `codegen.rs` generates assembly code and then re-processes it to eliminate unnecessary instructions (for example, pushing then immediately popping from a stack).

Finally, gcc or clang assembles the assembly code to create an executable program.

## Speed

Fastest of three runs (seconds):

| | Kite | gcc -O0 | gcc -O2 | Python |
|---|---|---|---|---|
| fib(38) | 0.261 | 0.265 | 0.054 | 3.154 |
| sieve | 0.890 | 0.799 | 0.528 | 4.013 |
| 12-queens | 0.161 | 0.181 | 0.086 | 3.073 |

Kite is roughly as fast as gcc with optimization turned off and 4.5 to 19 times faster than Python. However, gcc -O2 remains much faster largely because Kite stores all variables on the stack (rather than in CPU registers).

Kite's optimizer sped up fib by around 1.5x and queens by 1.3x. However, the sieve became slower (0.656 without the optimizer). These were run on a shared cloud computer and the results are somewhat erratic. I am not yet sure about this result.

## To run

You will need a Linux environment (including WSL), Rust, and gcc or clang.

```bash
cargo build --release
./target/release/kitec examples/nqueens.kite --run
cargo test --release
```

Tests run all programs in `tests/run` with and without the optimizer and confirm that correct outputs are produced in both cases. They also verify that programs in `tests/errors` produce appropriate error messages.

## To do

- Store variables in CPU registers (rather than on the stack)
- Avoid checking arrays where a loop cannot go out-of-bounds
- Add support for structures and bitwise operations
