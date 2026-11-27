//! AST optimization pass: constant folding, algebraic identities, and
//! dead-branch elimination. Runs after type checking.
//!
//! Integer arithmetic wraps (two's complement), matching the generated code.
//! Division/remainder by a constant zero is left alone so it still panics at runtime.

use crate::ast::*;

pub fn optimize(prog: &mut Program) {
    for f in &mut prog.funcs {
        block(&mut f.body);
    }
}

fn block(b: &mut Vec<Stmt>) {
    let old = std::mem::take(b);
    for mut s in old {
        stmt(&mut s);
        match s {
            // `if true {A} else {B}` -> A ; `if false {A} else {B}` -> B
            Stmt::If { cond: Expr { kind: ExprKind::Bool(c), .. }, then, els } => {
                if c { b.push(Stmt::Block(then)); } else if let Some(e) = els { b.push(Stmt::Block(e)); }
            }
            Stmt::While { cond: Expr { kind: ExprKind::Bool(false), .. }, .. } => {}
            other => {
                let ends = matches!(other, Stmt::Return { .. } | Stmt::Break(_) | Stmt::Continue(_));
                b.push(other);
                if ends { break; } // anything after an unconditional jump is unreachable
            }
        }
    }
}

fn stmt(s: &mut Stmt) {
    match s {
        Stmt::Let { init, .. } => expr(init),
        Stmt::Assign { value, .. } => expr(value),
        Stmt::IndexAssign { array, index, value, .. } => { expr(array); expr(index); expr(value); }
        Stmt::If { cond, then, els } => { expr(cond); block(then); if let Some(e) = els { block(e); } }
        Stmt::While { cond, body } => { expr(cond); block(body); }
        Stmt::For { lo, hi, body, .. } => { expr(lo); expr(hi); block(body); }
        Stmt::Return { value: Some(v), .. } => expr(v),
        Stmt::Expr(e) => expr(e),
        Stmt::Block(b) => block(b),
        _ => {}
    }
}

/// An expression with no side effects (no calls, no array reads that may panic).
fn pure(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Int(_) | ExprKind::Bool(_) | ExprKind::Var(_) => true,
        ExprKind::Unary(_, x) => pure(x),
        ExprKind::Binary(op, l, r) => !matches!(op, BinOp::Div | BinOp::Rem) && pure(l) && pure(r),
        _ => false,
    }
}

pub fn expr(e: &mut Expr) {
    use BinOp::*;
    use ExprKind as K;
    match &mut e.kind {
        K::Unary(_, x) => expr(x),
        K::Binary(_, l, r) => { expr(l); expr(r); }
        K::Index(a, i) => { expr(a); expr(i); }
        K::Call(_, args) => args.iter_mut().for_each(expr),
        _ => return,
    }
    let new = match &e.kind {
        K::Unary(UnOp::Neg, x) => match x.kind { K::Int(v) => Some(K::Int(v.wrapping_neg())), _ => None },
        K::Unary(UnOp::Not, x) => match &x.kind {
            K::Bool(v) => Some(K::Bool(!v)),
            K::Unary(UnOp::Not, inner) => Some(inner.kind.clone()), // !!x -> x
            _ => None,
        },
        K::Binary(op, l, r) => match (&l.kind, &r.kind) {
            (K::Int(a), K::Int(b)) => {
                let (a, b) = (*a, *b);
                match op {
                    Add => Some(K::Int(a.wrapping_add(b))),
                    Sub => Some(K::Int(a.wrapping_sub(b))),
                    Mul => Some(K::Int(a.wrapping_mul(b))),
                    Div if b != 0 => Some(K::Int(a.wrapping_div(b))),
                    Rem if b != 0 => Some(K::Int(a.wrapping_rem(b))),
                    Eq => Some(K::Bool(a == b)), Ne => Some(K::Bool(a != b)),
                    Lt => Some(K::Bool(a < b)), Le => Some(K::Bool(a <= b)),
                    Gt => Some(K::Bool(a > b)), Ge => Some(K::Bool(a >= b)),
                    _ => None,
                }
            }
            (K::Bool(a), K::Bool(b)) => match op {
                And => Some(K::Bool(*a && *b)), Or => Some(K::Bool(*a || *b)),
                Eq => Some(K::Bool(a == b)), Ne => Some(K::Bool(a != b)),
                _ => None,
            },
            // identities: x+0, 0+x, x-0, x*1, 1*x, x/1
            (_, K::Int(0)) if matches!(op, Add | Sub) => Some(l.kind.clone()),
            (K::Int(0), _) if *op == Add => Some(r.kind.clone()),
            (_, K::Int(1)) if matches!(op, Mul | Div) => Some(l.kind.clone()),
            (K::Int(1), _) if *op == Mul => Some(r.kind.clone()),
            (_, K::Int(0)) if *op == Mul && pure(l) => Some(K::Int(0)),
            (K::Int(0), _) if *op == Mul && pure(r) => Some(K::Int(0)),
            // short-circuit with a constant left side
            (K::Bool(true), _) if *op == And => Some(r.kind.clone()),
            (K::Bool(false), _) if *op == Or => Some(r.kind.clone()),
            (K::Bool(false), _) if *op == And => Some(K::Bool(false)),
            (K::Bool(true), _) if *op == Or => Some(K::Bool(true)),
            _ => None,
        },
        _ => None,
    };
    if let Some(k) = new {
        e.kind = k;
    }
}
