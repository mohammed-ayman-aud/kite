# Kite: a from-scratch x86-64 compiler

I developed Kite, a compact statically typed language, to further my understanding of compiler internals. `kitec` compiles it directly to
x86-64 assembly, which is then assembled and linked against libc using `cc`. There is no LLVM, parser generator or external library.
The code is roughly 1,500 lines of Rust.

```
source ─► lexer ─► parser ─► type checker ─► AST optimizer ─► x86-64 codegen ─► peephole ─► cc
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

## Getting started

```bash
cargo build --release
./target/release/kitec examples/mandelbrot.kite --run     # compile and run
./target/release/kitec examples/nqueens.kite -S           # just generate examples/nqueens.s
./target/release/kitec examples/life.kite -O0 -o life     # unoptimized build
cargo test --release                                      # run end-to-end tests
python3 bench/run.py                                      # benchmark against gcc and CPython
```

Linux on x86-64 is required (WSL is fine). You also need a Rust toolchain and `cc` (gcc or clang).

## Language

| Feature | Syntax |
|---|---|
| Types | `int` (64-bit, wrapping), `bool`, `[int]` (heap array with a length) |
| Bindings | `let x = 1;` (immutable), `var y: int = 2;` (mutable), block scoping and shadowing |
| Control flow | `if / else if / else`, `while`, `for i in lo..hi`, `break`, `continue`, `return` |
| Operators | `+ - * / %`, `== != < <= > >=`, `&& \|\| !` (short-circuit), `+= -=` |
| Functions | `fn name(a: int, b: [int]) -> int { ... }`, up to 6 parameters, recursion |
| Built-ins | `print(int\|bool)`, `prints("str")`, `putc('c')`, `array(n)`, `len(a)` |
| Literals | `1_000_000`, `'a'`, `'\n'`, `"strings"` (only as the argument to `prints`) |

Certain aspects are validated at runtime. An out-of-bounds array index, division by zero or a negative
array length all terminate the program with exit code 1 and print the source line number:

```
$ ./bounds
42
runtime error (line 5): array index out of bounds
```

Compilation errors identify precisely which column is erroneous:

```
error: cannot assign to `x`: it was declared with `let` (use `var` for a mutable variable)
  --> tests/errors/immutable.kite:2:24
   |
  2| fn main() { let x = 1; x = 2; }
   |                        ^
```

## Compiler mechanism

| File | Function |
|---|---|
| `src/lexer.rs` | Manually coded lexer, keeping track of line:column for each token. Deals with escape characters, character literals and `1_000` digit separators. |
| `src/parser.rs` | Recursive descent for statements. Precedence climbing for expressions. `x += e` is desugared here. |
| `src/check.rs` | Name resolution, type checking, immutability enforcement for `let`, arity validation, correct placement of break/continue, and a "do all paths return?" analysis. All expressions are annotated with their type. |
| `src/fold.rs` | Optimizes the AST: constant folding with wrapping semantics, algebraic identities (`x*1`, `x+0`, `x*0` only when `x` is pure), `!!x`, removal of dead `if`/`while` branches, and removal of unreachable code after `return`/`break`. |
| `src/codegen.rs` | x86-64 System V code generator, described below. |

Code generator details:

* Every expression leaves its value in register `%rax`, and temporary values are stored on the machine stack. The generator
  tracks how many pushes are outstanding, so `%rsp` is always 16-byte aligned at function calls, in accordance with the ABI.
* If an operand is a constant or a local variable, it is incorporated directly into the instruction
  (`cmpq $2, %rax`, `addq -8(%rbp), %rax`) rather than being pushed to and popped from the stack.
* Conditions are converted directly into compare and branch instructions. For example, `if a < b && c` is translated into `cmp` and `jge`,
  avoiding intervening `setcc`/`test` instructions. `&&` and `||` use jumps for short-circuiting.
* Loops are restructured into a 'jump to test', 'loop body', 'test' format (`jmp test; body: ...; test: cmp; jl body`), so only one branch is executed per iteration.
* `x = x + c` compiles to `addq $c, off(%rbp)`.
* Array bounds checking is a single unsigned `cmp` and `jae`, which also detects negative indices. Should it fail, it
  jumps to a small out-of-line stub which loads the line number.
* A final peephole pass changes `push A; pop B` into `mov A, B` and removes jumps to the very next line.
* The runtime (printing, array allocation and panics) is also compact and manually coded in assembly, on top of libc.

Below is the generated code for `fib`:

```asm
kite_fn_fib:
	pushq %rbp
	movq %rsp, %rbp
	subq $16, %rsp
	movq %rdi, -8(%rbp)
	movq -8(%rbp), %rax
	cmpq $2, %rax              # n < 2, merged into a conditional branch
	jge .L2
	movq -8(%rbp), %rax
	jmp .L1
.L2:
	movq -8(%rbp), %rax
	subq $1, %rax
	movq %rax, %rdi            # before the peephole pass, this was a push/pop
	call kite_fn_fib
	...
```

## Benchmarking

`python3 bench/run.py` performs 3 runs and takes the best. All versions must produce identical output.
The programs tested are `fib(38)`, 10 iterations of a 5M sieve and 12-queens. Timing is in seconds.

| program | kite -O0 | kite | gcc -O0 | gcc -O2 | python3 |
|---|---|---|---|---|---|
| fib | 0.384 | 0.261 | 0.265 | 0.054 | 3.154 |
| sieve | 0.656 | 0.890 | 0.799 | 0.528 | 4.013 |
| queens | 0.209 | 0.161 | 0.181 | 0.086 | 3.073 |

Observations:

* Optimized Kite is broadly similar in speed to `gcc -O0` (a little faster on `fib` and `queens`, 11% slower on the sieve). It is 12x quicker than CPython on `fib`, 19x on `queens` and 4.5x on the sieve.
* My optimizer sped up `fib` by 1.5x and `queens` by 1.3x relative to Kite `-O0`.
* Unfortunately, the sieve did not benefit from optimization, and the optimized version was even slower in this run. As this program is predominantly memory-bound, and given the noisy nature of these runs, I am not yet fully confident in this figure (see the next point).
* All benchmarking took place on a shared 4-core cloud VM while another task was running. Consequently, these figures are
  approximate. I am keen to re-test on my own machine.
* Much of the difference between Kite and `gcc -O2` relates to register allocation, as all local variables are currently
  stored on the stack. This is my first priority.

## Testing

`cargo test --release` compiles and runs every program in `tests/run/` at both optimized and unoptimized levels.
The output and exit code are then compared to a stored `.out` file. The test programs include runtime panics, Mandelbrot, Life
and N-Queens. It also verifies that every program in `tests/errors/` fails with the correct error message. As each program is
run at both levels, optimizer bugs show up as differences between the two builds.

## Future development

1. **Register allocation.** Convert the AST to a linear intermediate representation, establish liveness information, and then
   perform linear-scan allocation onto callee-saved registers. This should largely close the gap to `gcc -O2` on `fib` and `queens`.
2. **Move bounds checks out of loops** such as `for i in 0..len(a)`, where the index cannot possibly be out of bounds.
3. **Further language features:** bitwise operators, structs, `[bool]` and nested arrays, and string values.
4. **A fuzzer.** Automatically generate random programs that type-check and ensure that the `-O0` and optimized builds always agree.

I am interested to see how close to `gcc -O2` Kite can get with a basic register allocator.
