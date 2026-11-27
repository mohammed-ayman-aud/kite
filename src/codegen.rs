//! x86-64 code generator (System V ABI, AT&T syntax, links against libc).
//!
//! Strategy: expression results live in %rax; temporaries go on the machine
//! stack. Cheap peephole-style wins are applied at generation time:
//!  * operands that are constants or locals are used directly as instruction
//!    operands instead of being pushed/popped,
//!  * conditions in `if`/`while`/`for` compile to compare-and-branch
//!    (no setcc/test round trip), with short-circuit && / || as jumps,
//!  * loops are rotated so each iteration executes one conditional branch,
//!  * a final peephole pass removes push/pop pairs and jumps to the next line.

use std::collections::HashMap;
use std::fmt::Write;

use crate::ast::*;

const ARG_REGS: [&str; 6] = ["%rdi", "%rsi", "%rdx", "%rcx", "%r8", "%r9"];

pub struct Options {
    pub optimize: bool,
}

pub fn generate(prog: &Program, opts: &Options) -> String {
    let mut g = Gen { out: String::new(), strings: Vec::new(), label: 0, opts, f: FnState::default() };
    g.emit_runtime();
    for f in &prog.funcs {
        g.func(f);
    }
    g.emit_data();
    if opts.optimize { peephole(&g.out) } else { g.out }
}

/// Line-level peephole optimizer over the emitted assembly:
///  * `pushq A; popq B`  ->  `movq A, B` (or nothing when A == B)
///  * `jmp L` immediately followed by `L:`  ->  dropped
fn peephole(asm: &str) -> String {
    let lines: Vec<&str> = asm.lines().collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        let cur = lines[i].trim();
        let next = lines.get(i + 1).map(|l| l.trim()).unwrap_or("");
        if let (Some(a), Some(b)) = (cur.strip_prefix("pushq "), next.strip_prefix("popq ")) {
            if a != b { out.push(format!("\tmovq {a}, {b}")); }
            i += 2;
            continue;
        }
        if let Some(l) = cur.strip_prefix("jmp ") {
            if next == format!("{l}:") { i += 1; continue; }
        }
        out.push(lines[i].to_string());
        i += 1;
    }
    out.join("\n") + "\n"
}

#[derive(Default)]
struct FnState {
    scopes: Vec<HashMap<String, i32>>,
    next_slot: i32,
    depth: i32,                       // 8-byte pushes outstanding (for call alignment)
    loops: Vec<(String, String)>,     // (continue label, break label)
    ret_label: String,
    panics: Vec<(String, &'static str, u32)>, // (label, runtime routine, line)
}

struct Gen<'a> {
    out: String,
    strings: Vec<String>,
    label: usize,
    opts: &'a Options,
    f: FnState,
}

macro_rules! asm {
    ($g:expr, $($arg:tt)*) => {{ let _ = writeln!($g.out, "\t{}", format!($($arg)*)); }};
}

/// An operand usable directly in an instruction, avoiding a push/pop.
fn fits_i32(v: i64) -> bool { v >= i32::MIN as i64 && v <= i32::MAX as i64 }

impl<'a> Gen<'a> {
    fn new_label(&mut self) -> String {
        self.label += 1;
        format!(".L{}", self.label)
    }

    fn lookup(&self, name: &str) -> i32 {
        *self.f.scopes.iter().rev().find_map(|s| s.get(name)).expect("checked")
    }

    fn declare(&mut self, name: &str) -> i32 {
        self.f.next_slot += 1;
        let off = -8 * self.f.next_slot;
        self.f.scopes.last_mut().unwrap().insert(name.to_string(), off);
        off
    }

    fn hidden_slot(&mut self) -> i32 {
        self.f.next_slot += 1;
        -8 * self.f.next_slot
    }

    fn push(&mut self, r: &str) { asm!(self, "pushq {r}"); self.f.depth += 1; }
    fn pop(&mut self, r: &str) { asm!(self, "popq {r}"); self.f.depth -= 1; }

    fn panic_stub(&mut self, routine: &'static str, line: u32) -> String {
        let l = self.new_label();
        self.f.panics.push((l.clone(), routine, line));
        l
    }

    /// If `e` can be an instruction operand directly, return it.
    fn operand(&self, e: &Expr) -> Option<String> {
        if !self.opts.optimize { return None; }
        match &e.kind {
            ExprKind::Int(v) if fits_i32(*v) => Some(format!("${v}")),
            ExprKind::Bool(b) => Some(format!("${}", *b as i32)),
            ExprKind::Var(n) => Some(format!("{}(%rbp)", self.lookup(n))),
            _ => None,
        }
    }

    // ---------------------------------------------------------------- functions

    fn func(&mut self, f: &Func) {
        let name = mangle(&f.name);
        self.f = FnState { scopes: vec![HashMap::new()], ret_label: self.new_label(), ..Default::default() };
        let slots = f.params.len() as i32 + count_slots(&f.body);
        let frame = (slots * 8 + 15) / 16 * 16;
        let _ = writeln!(self.out, "\n\t.globl {name}\n\t.type {name}, @function\n{name}:");
        asm!(self, "pushq %rbp");
        asm!(self, "movq %rsp, %rbp");
        if frame > 0 { asm!(self, "subq ${frame}, %rsp"); }
        for (i, (p, _)) in f.params.iter().enumerate() {
            let off = self.declare(p);
            asm!(self, "movq {}, {off}(%rbp)", ARG_REGS[i]);
        }
        self.stmts(&f.body);
        if f.name == "main" { asm!(self, "xorl %eax, %eax"); }
        let ret = self.f.ret_label.clone();
        let _ = writeln!(self.out, "{ret}:");
        asm!(self, "leave");
        asm!(self, "ret");
        for (l, routine, line) in std::mem::take(&mut self.f.panics) {
            let _ = writeln!(self.out, "{l}:");
            asm!(self, "movq ${line}, %rdi");
            asm!(self, "jmp {routine}");
        }
    }

    // ---------------------------------------------------------------- statements

    fn stmts(&mut self, b: &[Stmt]) {
        self.f.scopes.push(HashMap::new());
        for s in b { self.stmt(s); }
        self.f.scopes.pop();
    }

    fn stmt(&mut self, s: &Stmt) {
        match s {
            Stmt::Let { name, init, .. } => {
                self.expr(init);
                let off = self.declare(name);
                asm!(self, "movq %rax, {off}(%rbp)");
            }
            Stmt::Assign { name, value, .. } => {
                let off = self.lookup(name);
                // x = x + c  ->  addq $c, off(%rbp)
                if self.opts.optimize {
                    if let ExprKind::Binary(op @ (BinOp::Add | BinOp::Sub), l, r) = &value.kind {
                        if let (ExprKind::Var(v), ExprKind::Int(c)) = (&l.kind, &r.kind) {
                            if v == name && fits_i32(*c) {
                                let ins = if *op == BinOp::Add { "addq" } else { "subq" };
                                asm!(self, "{ins} ${c}, {off}(%rbp)");
                                return;
                            }
                        }
                    }
                }
                self.expr(value);
                asm!(self, "movq %rax, {off}(%rbp)");
            }
            Stmt::IndexAssign { array, index, value, pos } => {
                self.expr(array);
                self.push("%rax");
                self.expr(index);
                self.push("%rax");
                self.expr(value);
                asm!(self, "movq %rax, %rdx");
                self.pop("%rcx");
                self.pop("%rax");
                let l = self.panic_stub("kite_panic_bounds", pos.line);
                asm!(self, "cmpq (%rax), %rcx");
                asm!(self, "jae {l}");
                asm!(self, "movq %rdx, 8(%rax,%rcx,8)");
            }
            Stmt::If { cond, then, els } => {
                let else_l = self.new_label();
                self.jump(cond, &else_l, false);
                self.stmts(then);
                if let Some(e) = els {
                    let end = self.new_label();
                    asm!(self, "jmp {end}");
                    let _ = writeln!(self.out, "{else_l}:");
                    self.stmts(e);
                    let _ = writeln!(self.out, "{end}:");
                } else {
                    let _ = writeln!(self.out, "{else_l}:");
                }
            }
            Stmt::While { cond, body } => {
                let (top, test, end) = (self.new_label(), self.new_label(), self.new_label());
                asm!(self, "jmp {test}");
                let _ = writeln!(self.out, "{top}:");
                self.f.loops.push((test.clone(), end.clone()));
                self.stmts(body);
                self.f.loops.pop();
                let _ = writeln!(self.out, "{test}:");
                self.jump(cond, &top, true);
                let _ = writeln!(self.out, "{end}:");
            }
            Stmt::For { var, lo, hi, body, .. } => {
                self.expr(hi);
                let hi_off = self.hidden_slot();
                asm!(self, "movq %rax, {hi_off}(%rbp)");
                self.expr(lo);
                self.f.scopes.push(HashMap::new());
                let i_off = self.declare(var);
                asm!(self, "movq %rax, {i_off}(%rbp)");
                let (top, step, test, end) = (self.new_label(), self.new_label(), self.new_label(), self.new_label());
                asm!(self, "jmp {test}");
                let _ = writeln!(self.out, "{top}:");
                self.f.loops.push((step.clone(), end.clone()));
                self.stmts(body);
                self.f.loops.pop();
                let _ = writeln!(self.out, "{step}:");
                asm!(self, "incq {i_off}(%rbp)");
                let _ = writeln!(self.out, "{test}:");
                asm!(self, "movq {i_off}(%rbp), %rax");
                asm!(self, "cmpq {hi_off}(%rbp), %rax");
                asm!(self, "jl {top}");
                let _ = writeln!(self.out, "{end}:");
                self.f.scopes.pop();
            }
            Stmt::Return { value, .. } => {
                if let Some(v) = value { self.expr(v); }
                let l = self.f.ret_label.clone();
                asm!(self, "jmp {l}");
            }
            Stmt::Break(_) => { let l = self.f.loops.last().unwrap().1.clone(); asm!(self, "jmp {l}"); }
            Stmt::Continue(_) => { let l = self.f.loops.last().unwrap().0.clone(); asm!(self, "jmp {l}"); }
            Stmt::Expr(e) => self.expr(e),
            Stmt::Block(b) => self.stmts(b),
        }
    }

    /// Emit a branch to `target` taken when `cond` evaluates to `when`.
    fn jump(&mut self, cond: &Expr, target: &str, when: bool) {
        use BinOp::*;
        // && and || always compile to jumps (short-circuit semantics); the
        // remaining cases are optimizations.
        let fuse = self.opts.optimize || matches!(cond.kind, ExprKind::Binary(And | Or, ..));
        if fuse {
            match &cond.kind {
                ExprKind::Bool(b) => {
                    if *b == when { asm!(self, "jmp {target}"); }
                    return;
                }
                ExprKind::Unary(UnOp::Not, x) => return self.jump(x, target, !when),
                ExprKind::Binary(And, l, r) => {
                    if when {
                        let skip = self.new_label();
                        self.jump(l, &skip, false);
                        self.jump(r, target, true);
                        let _ = writeln!(self.out, "{skip}:");
                    } else {
                        self.jump(l, target, false);
                        self.jump(r, target, false);
                    }
                    return;
                }
                ExprKind::Binary(Or, l, r) => {
                    if when {
                        self.jump(l, target, true);
                        self.jump(r, target, true);
                    } else {
                        let skip = self.new_label();
                        self.jump(l, &skip, true);
                        self.jump(r, target, false);
                        let _ = writeln!(self.out, "{skip}:");
                    }
                    return;
                }
                ExprKind::Binary(op @ (Eq | Ne | Lt | Le | Gt | Ge), l, r) => {
                    self.compare(l, r);
                    let cc = cc(*op);
                    let cc = if when { cc } else { invert(cc) };
                    asm!(self, "j{cc} {target}");
                    return;
                }
                _ => {}
            }
        }
        self.expr(cond);
        asm!(self, "testq %rax, %rax");
        asm!(self, "{} {target}", if when { "jnz" } else { "jz" });
    }

    /// Leaves flags set as for `l <cmp> r` (cmpq r, l).
    fn compare(&mut self, l: &Expr, r: &Expr) {
        if let Some(op) = self.operand(r) {
            self.expr(l);
            asm!(self, "cmpq {op}, %rax");
        } else {
            self.expr(l);
            self.push("%rax");
            self.expr(r);
            asm!(self, "movq %rax, %rcx");
            self.pop("%rax");
            asm!(self, "cmpq %rcx, %rax");
        }
    }

    // ---------------------------------------------------------------- expressions

    fn expr(&mut self, e: &Expr) {
        use BinOp::*;
        match &e.kind {
            ExprKind::Int(v) => {
                if *v == 0 { asm!(self, "xorl %eax, %eax"); }
                else if fits_i32(*v) { asm!(self, "movq ${v}, %rax"); }
                else { asm!(self, "movabsq ${v}, %rax"); }
            }
            ExprKind::Bool(b) => asm!(self, "movq ${}, %rax", *b as i32),
            ExprKind::Str(_) => unreachable!("checked"),
            ExprKind::Var(n) => { let off = self.lookup(n); asm!(self, "movq {off}(%rbp), %rax"); }
            ExprKind::Unary(UnOp::Neg, x) => { self.expr(x); asm!(self, "negq %rax"); }
            ExprKind::Unary(UnOp::Not, x) => { self.expr(x); asm!(self, "xorq $1, %rax"); }
            ExprKind::Binary(And | Or, ..) => {
                let (f, end) = (self.new_label(), self.new_label());
                self.jump(e, &f, false);
                asm!(self, "movq $1, %rax");
                asm!(self, "jmp {end}");
                let _ = writeln!(self.out, "{f}:");
                asm!(self, "xorl %eax, %eax");
                let _ = writeln!(self.out, "{end}:");
            }
            ExprKind::Binary(op @ (Eq | Ne | Lt | Le | Gt | Ge), l, r) => {
                self.compare(l, r);
                asm!(self, "set{} %al", cc(*op));
                asm!(self, "movzbq %al, %rax");
            }
            ExprKind::Binary(op, l, r) => self.arith(*op, l, r, e.pos.line),
            ExprKind::Index(a, i) => {
                self.expr(a);
                if let Some(op) = self.operand(i) {
                    asm!(self, "movq {op}, %rcx");
                } else {
                    self.push("%rax");
                    self.expr(i);
                    asm!(self, "movq %rax, %rcx");
                    self.pop("%rax");
                }
                let l = self.panic_stub("kite_panic_bounds", e.pos.line);
                asm!(self, "cmpq (%rax), %rcx"); // unsigned compare also rejects negative indices
                asm!(self, "jae {l}");
                asm!(self, "movq 8(%rax,%rcx,8), %rax");
            }
            ExprKind::Call(name, args) => self.call(name, args, e.pos.line),
        }
    }

    fn arith(&mut self, op: BinOp, l: &Expr, r: &Expr, line: u32) {
        // rhs in an operand (or %rcx), lhs in %rax
        let rhs = match self.operand(r) {
            Some(o) if !matches!(op, BinOp::Div | BinOp::Rem) => { self.expr(l); o }
            _ => {
                self.expr(l);
                self.push("%rax");
                self.expr(r);
                asm!(self, "movq %rax, %rcx");
                self.pop("%rax");
                "%rcx".to_string()
            }
        };
        match op {
            BinOp::Add => asm!(self, "addq {rhs}, %rax"),
            BinOp::Sub => asm!(self, "subq {rhs}, %rax"),
            BinOp::Mul => {
                if rhs.starts_with('$') { asm!(self, "imulq {rhs}, %rax, %rax"); } else { asm!(self, "imulq {rhs}, %rax"); }
            }
            BinOp::Div | BinOp::Rem => {
                let l = self.panic_stub("kite_panic_div", line);
                asm!(self, "testq %rcx, %rcx");
                asm!(self, "jz {l}");
                asm!(self, "cqto");
                asm!(self, "idivq %rcx");
                if op == BinOp::Rem { asm!(self, "movq %rdx, %rax"); }
            }
            _ => unreachable!(),
        }
    }

    fn call(&mut self, name: &str, args: &[Expr], line: u32) {
        match name {
            "print" => {
                self.expr(&args[0]);
                let routine = if args[0].ty == Type::Bool { "kite_print_bool" } else { "kite_print_int" };
                asm!(self, "movq %rax, %rdi");
                self.aligned_call(routine);
            }
            "prints" => {
                let ExprKind::Str(s) = &args[0].kind else { unreachable!() };
                let id = self.strings.len();
                self.strings.push(s.clone());
                asm!(self, "leaq .Lstr{id}(%rip), %rdi");
                self.aligned_call("kite_prints");
            }
            "putc" => {
                self.expr(&args[0]);
                asm!(self, "movq %rax, %rdi");
                self.aligned_call("putchar@PLT");
            }
            "array" => {
                self.expr(&args[0]);
                asm!(self, "movq %rax, %rdi");
                asm!(self, "movq ${line}, %rsi");
                self.aligned_call("kite_array");
            }
            "len" => { self.expr(&args[0]); asm!(self, "movq (%rax), %rax"); }
            _ => {
                for a in args { self.expr(a); self.push("%rax"); }
                for i in (0..args.len()).rev() { self.pop(ARG_REGS[i]); }
                self.aligned_call(&mangle(name));
            }
        }
    }

    fn aligned_call(&mut self, target: &str) {
        let pad = self.f.depth % 2 != 0;
        if pad { asm!(self, "subq $8, %rsp"); }
        asm!(self, "call {target}");
        if pad { asm!(self, "addq $8, %rsp"); }
    }

    // ---------------------------------------------------------------- runtime + data

    fn emit_runtime(&mut self) {
        self.out.push_str(RUNTIME);
    }

    fn emit_data(&mut self) {
        self.out.push_str("\n\t.section .rodata\n");
        for (i, s) in self.strings.iter().enumerate() {
            let _ = writeln!(self.out, ".Lstr{i}:\n\t.string \"{}\"", asm_escape(s));
        }
        self.out.push_str("\t.section .note.GNU-stack,\"\",@progbits\n");
    }
}

fn mangle(name: &str) -> String {
    if name == "main" { "main".into() } else { format!("kite_fn_{name}") }
}

fn cc(op: BinOp) -> &'static str {
    match op { BinOp::Eq => "e", BinOp::Ne => "ne", BinOp::Lt => "l", BinOp::Le => "le", BinOp::Gt => "g", BinOp::Ge => "ge", _ => unreachable!() }
}

fn invert(cc: &str) -> &'static str {
    match cc { "e" => "ne", "ne" => "e", "l" => "ge", "ge" => "l", "le" => "g", "g" => "le", _ => unreachable!() }
}

fn count_slots(b: &[Stmt]) -> i32 {
    b.iter().map(|s| match s {
        Stmt::Let { .. } => 1,
        Stmt::If { then, els, .. } => count_slots(then) + els.as_ref().map_or(0, |e| count_slots(e)),
        Stmt::While { body, .. } => count_slots(body),
        Stmt::For { body, .. } => 2 + count_slots(body),
        Stmt::Block(b) => count_slots(b),
        _ => 0,
    }).sum()
}

fn asm_escape(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 32 => o.push_str(&format!("\\{:03o}", c as u32)),
            c => o.push(c),
        }
    }
    o
}

/// Tiny runtime, written directly in assembly on top of libc.
const RUNTIME: &str = r#"	.text
# ---- Kite runtime -------------------------------------------------------
kite_print_int:                 # print(int): printf("%ld\n", rdi)
	subq $8, %rsp
	movq %rdi, %rsi
	leaq .Lfmt_int(%rip), %rdi
	xorl %eax, %eax
	call printf@PLT
	addq $8, %rsp
	ret
kite_print_bool:                # print(bool)
	subq $8, %rsp
	leaq .Lfalse(%rip), %rax
	leaq .Ltrue(%rip), %rsi
	testq %rdi, %rdi
	cmovz %rax, %rsi
	leaq .Lfmt_str_nl(%rip), %rdi
	xorl %eax, %eax
	call printf@PLT
	addq $8, %rsp
	ret
kite_prints:                    # prints("..."): no newline
	subq $8, %rsp
	movq %rdi, %rsi
	leaq .Lfmt_str(%rip), %rdi
	xorl %eax, %eax
	call printf@PLT
	addq $8, %rsp
	ret
kite_array:                     # array(n): [len | n x i64], zeroed
	pushq %rbx
	testq %rdi, %rdi
	js .Lneg_len
	movq %rdi, %rbx
	leaq 1(%rdi), %rdi
	movq $8, %rsi
	call calloc@PLT
	testq %rax, %rax
	jz .Loom
	movq %rbx, (%rax)
	popq %rbx
	ret
.Lneg_len:
	movq %rsi, %rdi
	jmp kite_panic_len
.Loom:
	leaq .Lmsg_oom(%rip), %rsi
	jmp kite_die
kite_panic_bounds:
	leaq .Lmsg_bounds(%rip), %rsi
	jmp kite_die
kite_panic_div:
	leaq .Lmsg_div(%rip), %rsi
	jmp kite_die
kite_panic_len:
	leaq .Lmsg_len(%rip), %rsi
kite_die:                       # rdi = line, rsi = message
	andq $-16, %rsp
	movq %rdi, %rbx                 # we never return, so clobbering callee-saved regs is fine
	movq %rsi, %r12
	movq stdout@GOTPCREL(%rip), %rax
	movq (%rax), %rdi
	call fflush@PLT                 # keep program output ordered before the error
	movq %rbx, %rdx
	movq %r12, %rcx
	movl $2, %edi
	leaq .Lfmt_panic(%rip), %rsi
	xorl %eax, %eax
	call dprintf@PLT
	movl $1, %edi
	call exit@PLT

	.section .rodata
.Lfmt_int:	.string "%ld\n"
.Lfmt_str:	.string "%s"
.Lfmt_str_nl:	.string "%s\n"
.Ltrue:	.string "true"
.Lfalse:	.string "false"
.Lfmt_panic:	.string "runtime error (line %ld): %s\n"
.Lmsg_bounds:	.string "array index out of bounds"
.Lmsg_div:	.string "division by zero"
.Lmsg_len:	.string "negative array length"
.Lmsg_oom:	.string "out of memory"
	.text
"#;
