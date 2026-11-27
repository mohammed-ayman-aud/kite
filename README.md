# Kite: a from-scratch compiler to x86-64

Kite is a small, statically typed language. `kitec` compiles it straight to
x86-64 assembly and then hands the result to `cc` to assemble and link against libc.
There is no LLVM, no parser generator and no dependencies: the pipeline is about 1,500 lines of Rust.

```
source ─► lexer ─► parser ─► type checker ─► AST optimiser ─► x86-64 codegen ─► peephole ─► cc
          tokens   AST       typed AST       folded AST       AT&T assembly     assembly     ELF
```

```rust
// examples/nqueens.kite
fn ok(q: [int], row: int, col: int) -> bool {
    for r in 0..row {
        let c = q[r];
        if c == col || c - col == row - r || col - c == row - r { return false; }
    }
    return true;
}

fn solve(q: [int], row: int, n: int) -> int {
    if row == n { return 1; }
    var count = 0;
    for col in 0..n {
        if ok(q, row, col) { q[row] = col; count += solve(q, row + 1, n); }
    }
    return count;
}

fn main() {
    for n in 1..11 { prints("N="); print(n); prints("  solutions: "); print(solve(array(n), 0, n)); }
}
```

## Quick start

```bash
cargo build --release
./target/release/kitec examples/mandelbrot.kite --run     # compile + run
./target/release/kitec examples/nqueens.kite -S           # just emit examples/nqueens.s
./target/release/kitec examples/life.kite -O0 -o life     # unoptimised build
cargo test --release                                      # end-to-end test suite
python3 bench/run.py                                      # benchmarks vs gcc and CPython
```

You need Linux on x86-64, with a Rust toolchain and `cc` (gcc or clang).

## The language

| Feature | Syntax |
|---|---|
| Types | `int` (64-bit, wrapping), `bool`, `[int]` (heap array with a length) |
| Bindings | `let x = 1;` (immutable), `var y: int = 2;` (mutable), block scoping and shadowing |
| Control flow | `if / else if / else`, `while`, `for i in lo..hi`, `break`, `continue`, `return` |
| Operators | `+ - * / %`, `== != < <= > >=`, `&& \|\| !` (short-circuit), `+= -=` |
| Functions | `fn name(a: int, b: [int]) -> int { ... }`, up to 6 parameters, recursion |
| Built-ins | `print(int\|bool)`, `prints("str")`, `putc('c')`, `array(n)`, `len(a)` |
| Literals | `1_000_000`, `'a'`, `'\n'`, `"strings"` (only as the argument to `prints`) |

Safety is checked at runtime: an array index out of bounds, a division by zero or a negative
array length stops the program with exit code 1 and the source line:

```
$ ./bounds
42
runtime error (line 5): array index out of bounds
```

Compile errors point at the offending column:

```
error: cannot assign to `x`: it was declared with `let` (use `var` for a mutable variable)
  --> tests/errors/immutable.kite:2:24
   |
  2| fn main() { let x = 1; x = 2; }
   |                        ^
```

## How it works

| File | What it does |
|---|---|
| `src/lexer.rs` | Hand-written lexer that tracks line:col for every token. Handles escapes, char literals and `1_000` digit separators. |
| `src/parser.rs` | Recursive descent for statements, precedence climbing for expressions. `x += e` is desugared here. |
| `src/check.rs` | Name resolution, type checking, `let` immutability, arity checks, break/continue placement, and a "does every path return?" analysis. Annotates every expression with its type. |
| `src/fold.rs` | AST optimiser: constant folding with wrapping semantics, algebraic identities (`x*1`, `x+0`, `x*0` only when `x` is pure), `!!x`, dead `if`/`while` branches, and unreachable code after `return`/`break`. |
| `src/codegen.rs` | x86-64 System V code generator, described below. |

Notes on the code generator:

* Every expression leaves its value in `%rax`, and temporaries go on the machine stack. The generator
  counts outstanding pushes, so `%rsp` is 16-byte aligned at every call as the ABI requires.
* When an operand is a constant or a local, it goes straight into the instruction
  (`cmpq $2, %rax`, `addq -8(%rbp), %rax`) instead of being pushed and popped.
* Conditions compile to compare-and-branch: `if a < b && c` becomes `cmp` plus `jge`, with no
  `setcc`/`test` round trip. `&&` and `||` short-circuit through jumps.
* Loops are rotated (`jmp test; body: ...; test: cmp; jl body`), so each iteration runs one branch.
* `x = x + c` compiles to `addq $c, off(%rbp)`.
* Bounds checks use a single unsigned `cmp`/`jae`, which also catches negative indices. Each failure
  site jumps to an out-of-line stub that loads its line number.
* A last peephole pass turns `push A; pop B` into `mov A, B` and deletes jumps to the next line.
* The small runtime (printing, array allocation, panics) is hand-written assembly on top of libc.

Here is what `fib` compiles to:

```asm
kite_fn_fib:
	pushq %rbp
	movq %rsp, %rbp
	subq $16, %rsp
	movq %rdi, -8(%rbp)
	movq -8(%rbp), %rax
	cmpq $2, %rax              # n < 2, fused into a branch
	jge .L2
	movq -8(%rbp), %rax
	jmp .L1
.L2:
	movq -8(%rbp), %rax
	subq $1, %rax
	movq %rax, %rdi            # was push/pop before the peephole pass
	call kite_fn_fib
	...
```

## Benchmarks

`python3 bench/run.py` reports the best of 3 wall-clock runs. Every implementation must print the
same output. The programs are `fib(38)`, a 5M sieve run 10 times, and 12-queens. Times are in seconds.

| program | kite -O0 | kite | gcc -O0 | gcc -O2 | python3 |
|---|---|---|---|---|---|
| fib | 0.384 | 0.261 | 0.265 | 0.054 | 3.154 |
| sieve | 0.656 | 0.890 | 0.799 | 0.528 | 4.013 |
| queens | 0.209 | 0.161 | 0.181 | 0.086 | 3.073 |

What these show:

* Optimised Kite runs about as fast as `gcc -O0` and 12 to 19 times faster than CPython.
* The Kite optimiser speeds up `fib` by 1.5x and `queens` by 1.3x over Kite `-O0`.
* The sieve is memory-bound, so the three non-`-O2` builds are within run-to-run noise of each other.
* Everything here was measured on a shared 4-core cloud VM while another job was running, so treat
  the numbers as rough. Rerun `bench/run.py` on your own machine before you quote them.
* The remaining gap to `gcc -O2` is register allocation, since every local lives on the stack.
  That is the first item on the roadmap.

## Tests

`cargo test --release` compiles every program in `tests/run/` at both optimisation levels, runs it,
and checks its stdout and exit code against the `.out` golden file. The programs include runtime
panics, Mandelbrot, Life and N-Queens. It also checks that every program in `tests/errors/` fails with the
expected diagnostic. Running each program at both levels means an optimiser bug shows up as a
mismatch between the two builds.

## Roadmap

1. **Register allocation.** Lower the AST to a linear IR, compute liveness, and run linear-scan
   allocation onto callee-saved registers. This should close most of the gap to `gcc -O2` on `fib` and `queens`.
2. **Hoist bounds checks** out of `for i in 0..len(a)` loops, where they can be proven redundant.
3. **More language:** bitwise operators, structs, `[bool]` and nested arrays, string values.
4. **A fuzzer.** Generate random well-typed programs and differentially test `-O0` against the default build.
