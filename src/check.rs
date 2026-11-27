//! Static checks: name resolution, types, mutability, control flow.
//! Annotates every expression with its type for the code generator.

use std::collections::HashMap;

use crate::ast::*;
use crate::error::{CompileError, Pos};

pub struct Sig {
    pub params: Vec<Type>,
    pub ret: Type,
}

pub const BUILTINS: &[&str] = &["print", "prints", "putc", "array", "len"];

struct Checker<'a> {
    sigs: &'a HashMap<String, Sig>,
    scopes: Vec<HashMap<String, (Type, bool)>>, // name -> (type, mutable)
    ret: Type,
    loops: usize,
}

type R<T> = Result<T, CompileError>;

pub fn check(prog: &mut Program) -> R<()> {
    let mut sigs = HashMap::new();
    for f in &prog.funcs {
        if BUILTINS.contains(&f.name.as_str()) {
            return Err(CompileError::new(f.pos, format!("`{}` is a built-in function and cannot be redefined", f.name)));
        }
        if f.params.len() > 6 {
            return Err(CompileError::new(f.pos, "functions take at most 6 parameters"));
        }
        let sig = Sig { params: f.params.iter().map(|p| p.1).collect(), ret: f.ret };
        if sigs.insert(f.name.clone(), sig).is_some() {
            return Err(CompileError::new(f.pos, format!("function `{}` is defined twice", f.name)));
        }
    }
    match prog.funcs.iter().find(|f| f.name == "main") {
        None => return Err(CompileError::new(Pos { line: 1, col: 1 }, "program has no `main` function")),
        Some(m) if !m.params.is_empty() || !matches!(m.ret, Type::Int | Type::Void) =>
            return Err(CompileError::new(m.pos, "`main` must take no parameters and return `int` or nothing")),
        _ => {}
    }
    for f in &mut prog.funcs {
        let mut c = Checker { sigs: &sigs, scopes: vec![HashMap::new()], ret: f.ret, loops: 0 };
        for (p, t) in &f.params {
            if c.scopes[0].insert(p.clone(), (*t, false)).is_some() {
                return Err(CompileError::new(f.pos, format!("parameter `{p}` appears twice")));
            }
        }
        c.block(&mut f.body)?;
        if f.ret != Type::Void && f.name != "main" && !returns(&f.body) {
            return Err(CompileError::new(f.pos, format!("function `{}` can reach its end without returning a `{}`", f.name, f.ret)));
        }
    }
    Ok(())
}

/// Conservative "does every path end in return?" analysis.
fn returns(body: &[Stmt]) -> bool {
    body.iter().any(|s| match s {
        Stmt::Return { .. } => true,
        Stmt::If { then, els: Some(e), .. } => returns(then) && returns(e),
        Stmt::Block(b) => returns(b),
        Stmt::While { cond, body } => matches!(cond.kind, ExprKind::Bool(true)) && !breaks(body),
        _ => false,
    })
}

fn breaks(body: &[Stmt]) -> bool {
    body.iter().any(|s| match s {
        Stmt::Break(_) => true,
        Stmt::If { then, els, .. } => breaks(then) || els.as_ref().map_or(false, |e| breaks(e)),
        Stmt::Block(b) => breaks(b),
        _ => false, // breaks inside nested loops belong to those loops
    })
}

impl<'a> Checker<'a> {
    fn lookup(&self, name: &str) -> Option<(Type, bool)> {
        self.scopes.iter().rev().find_map(|s| s.get(name).copied())
    }

    fn block(&mut self, b: &mut [Stmt]) -> R<()> {
        self.scopes.push(HashMap::new());
        for s in b.iter_mut() { self.stmt(s)?; }
        self.scopes.pop();
        Ok(())
    }

    fn expect(&mut self, e: &mut Expr, want: Type, ctx: &str) -> R<()> {
        let t = self.expr(e)?;
        if t != want {
            return Err(CompileError::new(e.pos, format!("{ctx} must be `{want}`, but this is `{t}`")));
        }
        Ok(())
    }

    fn stmt(&mut self, s: &mut Stmt) -> R<()> {
        match s {
            Stmt::Let { name, mutable, ty, init, pos } => {
                let t = self.expr(init)?;
                if t == Type::Void { return Err(CompileError::new(init.pos, "cannot store the result of a function that returns nothing")); }
                if let Some(want) = ty {
                    if *want != t { return Err(CompileError::new(*pos, format!("`{name}` is declared `{want}` but initialised with `{t}`"))); }
                }
                self.scopes.last_mut().unwrap().insert(name.clone(), (t, *mutable));
            }
            Stmt::Assign { name, value, pos } => {
                let (t, m) = self.lookup(name).ok_or_else(|| CompileError::new(*pos, format!("unknown variable `{name}`")))?;
                if !m { return Err(CompileError::new(*pos, format!("cannot assign to `{name}`: it was declared with `let` (use `var` for a mutable variable)"))); }
                self.expect(value, t, &format!("value assigned to `{name}`"))?;
            }
            Stmt::IndexAssign { array, index, value, .. } => {
                self.expect(array, Type::Array, "indexed value")?;
                self.expect(index, Type::Int, "array index")?;
                self.expect(value, Type::Int, "array element")?;
            }
            Stmt::If { cond, then, els } => {
                self.expect(cond, Type::Bool, "`if` condition")?;
                self.block(then)?;
                if let Some(e) = els { self.block(e)?; }
            }
            Stmt::While { cond, body } => {
                self.expect(cond, Type::Bool, "`while` condition")?;
                self.loops += 1;
                self.block(body)?;
                self.loops -= 1;
            }
            Stmt::For { var, lo, hi, body, .. } => {
                self.expect(lo, Type::Int, "range start")?;
                self.expect(hi, Type::Int, "range end")?;
                self.scopes.push(HashMap::from([(var.clone(), (Type::Int, false))]));
                self.loops += 1;
                self.block(body)?;
                self.loops -= 1;
                self.scopes.pop();
            }
            Stmt::Return { value, pos } => match (value, self.ret) {
                (None, Type::Void) => {}
                (None, t) => return Err(CompileError::new(*pos, format!("this function must return a `{t}`"))),
                (Some(v), Type::Void) => return Err(CompileError::new(v.pos, "this function returns nothing, but a value is returned")),
                (Some(v), t) => self.expect(v, t, "returned value")?,
            },
            Stmt::Break(p) | Stmt::Continue(p) => {
                if self.loops == 0 { return Err(CompileError::new(*p, "`break`/`continue` outside of a loop")); }
            }
            Stmt::Expr(e) => { self.expr(e)?; }
            Stmt::Block(b) => self.block(b)?,
        }
        Ok(())
    }

    fn expr(&mut self, e: &mut Expr) -> R<Type> {
        let pos = e.pos;
        let t = match &mut e.kind {
            ExprKind::Int(_) => Type::Int,
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::Str(_) => return Err(CompileError::new(pos, "string literals can only be passed to `prints`")),
            ExprKind::Var(name) => self.lookup(name).ok_or_else(|| CompileError::new(pos, format!("unknown variable `{name}`")))?.0,
            ExprKind::Unary(op, x) => match op {
                UnOp::Neg => { self.expect(x, Type::Int, "operand of `-`")?; Type::Int }
                UnOp::Not => { self.expect(x, Type::Bool, "operand of `!`")?; Type::Bool }
            },
            ExprKind::Binary(op, l, r) => {
                use BinOp::*;
                match op {
                    Add | Sub | Mul | Div | Rem => { self.expect(l, Type::Int, "arithmetic operand")?; self.expect(r, Type::Int, "arithmetic operand")?; Type::Int }
                    Lt | Le | Gt | Ge => { self.expect(l, Type::Int, "comparison operand")?; self.expect(r, Type::Int, "comparison operand")?; Type::Bool }
                    And | Or => { self.expect(l, Type::Bool, "logical operand")?; self.expect(r, Type::Bool, "logical operand")?; Type::Bool }
                    Eq | Ne => {
                        let lt = self.expr(l)?;
                        if !matches!(lt, Type::Int | Type::Bool) { return Err(CompileError::new(l.pos, format!("cannot compare values of type `{lt}`"))); }
                        self.expect(r, lt, "right side of the comparison")?;
                        Type::Bool
                    }
                }
            }
            ExprKind::Index(a, i) => {
                self.expect(a, Type::Array, "indexed value")?;
                self.expect(i, Type::Int, "array index")?;
                Type::Int
            }
            ExprKind::Call(name, args) => self.call(name.clone(), args, pos)?,
        };
        e.ty = t;
        Ok(t)
    }

    fn call(&mut self, name: String, args: &mut [Expr], pos: Pos) -> R<Type> {
        let arity = |n: usize| -> R<()> {
            if args.len() != n { Err(CompileError::new(pos, format!("`{name}` takes {n} argument(s), but {} were given", args.len()))) } else { Ok(()) }
        };
        match name.as_str() {
            "print" => {
                arity(1)?;
                let t = self.expr(&mut args[0])?;
                if !matches!(t, Type::Int | Type::Bool) { return Err(CompileError::new(args[0].pos, format!("cannot print a value of type `{t}`"))); }
                Ok(Type::Void)
            }
            "prints" => {
                arity(1)?;
                if !matches!(args[0].kind, ExprKind::Str(_)) { return Err(CompileError::new(args[0].pos, "`prints` takes a string literal")); }
                Ok(Type::Void)
            }
            "putc" => { arity(1)?; self.expect(&mut args[0], Type::Int, "character code")?; Ok(Type::Void) }
            "array" => { arity(1)?; self.expect(&mut args[0], Type::Int, "array length")?; Ok(Type::Array) }
            "len" => { arity(1)?; self.expect(&mut args[0], Type::Array, "argument of `len`")?; Ok(Type::Int) }
            _ => {
                let sig = self.sigs.get(&name).ok_or_else(|| CompileError::new(pos, format!("unknown function `{name}`")))?;
                let (params, ret) = (sig.params.clone(), sig.ret);
                arity(params.len())?;
                for (i, (a, t)) in args.iter_mut().zip(params).enumerate() {
                    self.expect(a, t, &format!("argument {} of `{name}`", i + 1))?;
                }
                Ok(ret)
            }
        }
    }
}
