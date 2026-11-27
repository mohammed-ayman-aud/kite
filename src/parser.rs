//! Recursive-descent parser with Pratt-style precedence climbing for expressions.

use crate::ast::*;
use crate::error::{CompileError, Pos};
use crate::lexer::{Tok, Token};

pub struct Parser {
    toks: Vec<Token>,
    i: usize,
}

type R<T> = Result<T, CompileError>;

impl Parser {
    pub fn new(toks: Vec<Token>) -> Self {
        Parser { toks, i: 0 }
    }

    fn peek(&self) -> &Tok { &self.toks[self.i].tok }
    fn pos(&self) -> Pos { self.toks[self.i].pos }
    fn next(&mut self) -> Token {
        let t = self.toks[self.i].clone();
        if self.i < self.toks.len() - 1 { self.i += 1; }
        t
    }
    fn eat(&mut self, t: &Tok) -> bool {
        if self.peek() == t { self.next(); true } else { false }
    }
    fn expect(&mut self, t: Tok, what: &str) -> R<Token> {
        if *self.peek() == t { Ok(self.next()) } else {
            Err(CompileError::new(self.pos(), format!("expected {what}, found {}", describe(self.peek()))))
        }
    }
    fn ident(&mut self, what: &str) -> R<(String, Pos)> {
        let pos = self.pos();
        match self.next().tok {
            Tok::Ident(s) => Ok((s, pos)),
            t => Err(CompileError::new(pos, format!("expected {what}, found {}", describe(&t)))),
        }
    }

    pub fn program(&mut self) -> R<Program> {
        let mut funcs = Vec::new();
        while *self.peek() != Tok::Eof {
            funcs.push(self.func()?);
        }
        Ok(Program { funcs })
    }

    fn ty(&mut self) -> R<Type> {
        let pos = self.pos();
        match self.next().tok {
            Tok::TInt => Ok(Type::Int),
            Tok::TBool => Ok(Type::Bool),
            Tok::LBracket => {
                self.expect(Tok::TInt, "`int` (only [int] arrays are supported)")?;
                self.expect(Tok::RBracket, "`]`")?;
                Ok(Type::Array)
            }
            t => Err(CompileError::new(pos, format!("expected a type, found {}", describe(&t)))),
        }
    }

    fn func(&mut self) -> R<Func> {
        let pos = self.expect(Tok::Fn, "`fn`")?.pos;
        let (name, _) = self.ident("function name")?;
        self.expect(Tok::LParen, "`(`")?;
        let mut params = Vec::new();
        if !self.eat(&Tok::RParen) {
            loop {
                let (p, _) = self.ident("parameter name")?;
                self.expect(Tok::Colon, "`:` and a parameter type")?;
                params.push((p, self.ty()?));
                if self.eat(&Tok::RParen) { break; }
                self.expect(Tok::Comma, "`,` or `)`")?;
            }
        }
        let ret = if self.eat(&Tok::Arrow) { self.ty()? } else { Type::Void };
        let body = self.block()?;
        Ok(Func { name, params, ret, body, pos })
    }

    fn block(&mut self) -> R<Vec<Stmt>> {
        self.expect(Tok::LBrace, "`{`")?;
        let mut v = Vec::new();
        while !self.eat(&Tok::RBrace) {
            if *self.peek() == Tok::Eof {
                return Err(CompileError::new(self.pos(), "unexpected end of file: missing `}`"));
            }
            v.push(self.stmt()?);
        }
        Ok(v)
    }

    fn stmt(&mut self) -> R<Stmt> {
        let pos = self.pos();
        match self.peek().clone() {
            Tok::Let | Tok::Var => {
                let mutable = self.next().tok == Tok::Var;
                let (name, _) = self.ident("variable name")?;
                let ty = if self.eat(&Tok::Colon) { Some(self.ty()?) } else { None };
                self.expect(Tok::Assign, "`=` (variables must be initialized)")?;
                let init = self.expr()?;
                self.expect(Tok::Semi, "`;`")?;
                Ok(Stmt::Let { name, mutable, ty, init, pos })
            }
            Tok::If => self.if_stmt(),
            Tok::While => {
                self.next();
                let cond = self.expr()?;
                let body = self.block()?;
                Ok(Stmt::While { cond, body })
            }
            Tok::For => {
                self.next();
                let (var, _) = self.ident("loop variable")?;
                self.expect(Tok::In, "`in`")?;
                let lo = self.expr()?;
                self.expect(Tok::DotDot, "`..`")?;
                let hi = self.expr()?;
                let body = self.block()?;
                Ok(Stmt::For { var, lo, hi, body, pos })
            }
            Tok::Return => {
                self.next();
                let value = if *self.peek() == Tok::Semi { None } else { Some(self.expr()?) };
                self.expect(Tok::Semi, "`;`")?;
                Ok(Stmt::Return { value, pos })
            }
            Tok::Break => { self.next(); self.expect(Tok::Semi, "`;`")?; Ok(Stmt::Break(pos)) }
            Tok::Continue => { self.next(); self.expect(Tok::Semi, "`;`")?; Ok(Stmt::Continue(pos)) }
            Tok::LBrace => Ok(Stmt::Block(self.block()?)),
            _ => {
                let e = self.expr()?;
                let op = self.peek().clone();
                if matches!(op, Tok::Assign | Tok::PlusEq | Tok::MinusEq) {
                    let apos = self.pos();
                    self.next();
                    let mut value = self.expr()?;
                    self.expect(Tok::Semi, "`;`")?;
                    if op != Tok::Assign {
                        // desugar `x += v` into `x = x + v`
                        let bop = if op == Tok::PlusEq { BinOp::Add } else { BinOp::Sub };
                        value = Expr::new(ExprKind::Binary(bop, Box::new(e.clone()), Box::new(value)), apos);
                    }
                    return match e.kind {
                        ExprKind::Var(name) => Ok(Stmt::Assign { name, value, pos: e.pos }),
                        ExprKind::Index(a, i) => Ok(Stmt::IndexAssign { array: *a, index: *i, value, pos: e.pos }),
                        _ => Err(CompileError::new(e.pos, "left side of assignment must be a variable or `array[index]`")),
                    };
                }
                self.expect(Tok::Semi, "`;`")?;
                Ok(Stmt::Expr(e))
            }
        }
    }

    fn if_stmt(&mut self) -> R<Stmt> {
        self.expect(Tok::If, "`if`")?;
        let cond = self.expr()?;
        let then = self.block()?;
        let els = if self.eat(&Tok::Else) {
            if *self.peek() == Tok::If { Some(vec![self.if_stmt()?]) } else { Some(self.block()?) }
        } else { None };
        Ok(Stmt::If { cond, then, els })
    }

    pub fn expr(&mut self) -> R<Expr> { self.binary(1) }

    fn binary(&mut self, min_prec: u8) -> R<Expr> {
        let mut lhs = self.unary()?;
        loop {
            let (op, prec) = match self.peek() {
                Tok::OrOr => (BinOp::Or, 1),
                Tok::AndAnd => (BinOp::And, 2),
                Tok::Eq => (BinOp::Eq, 3), Tok::Ne => (BinOp::Ne, 3),
                Tok::Lt => (BinOp::Lt, 4), Tok::Le => (BinOp::Le, 4),
                Tok::Gt => (BinOp::Gt, 4), Tok::Ge => (BinOp::Ge, 4),
                Tok::Plus => (BinOp::Add, 5), Tok::Minus => (BinOp::Sub, 5),
                Tok::Star => (BinOp::Mul, 6), Tok::Slash => (BinOp::Div, 6), Tok::Percent => (BinOp::Rem, 6),
                _ => break,
            };
            if prec < min_prec { break; }
            let pos = self.pos();
            self.next();
            let rhs = self.binary(prec + 1)?; // left associative
            lhs = Expr::new(ExprKind::Binary(op, Box::new(lhs), Box::new(rhs)), pos);
        }
        Ok(lhs)
    }

    fn unary(&mut self) -> R<Expr> {
        let pos = self.pos();
        if self.eat(&Tok::Minus) {
            return Ok(Expr::new(ExprKind::Unary(UnOp::Neg, Box::new(self.unary()?)), pos));
        }
        if self.eat(&Tok::Bang) {
            return Ok(Expr::new(ExprKind::Unary(UnOp::Not, Box::new(self.unary()?)), pos));
        }
        self.postfix()
    }

    fn postfix(&mut self) -> R<Expr> {
        let mut e = self.primary()?;
        while *self.peek() == Tok::LBracket {
            let pos = self.pos();
            self.next();
            let idx = self.expr()?;
            self.expect(Tok::RBracket, "`]`")?;
            e = Expr::new(ExprKind::Index(Box::new(e), Box::new(idx)), pos);
        }
        Ok(e)
    }

    fn primary(&mut self) -> R<Expr> {
        let pos = self.pos();
        match self.next().tok {
            Tok::Int(v) => Ok(Expr::new(ExprKind::Int(v), pos)),
            Tok::True => Ok(Expr::new(ExprKind::Bool(true), pos)),
            Tok::False => Ok(Expr::new(ExprKind::Bool(false), pos)),
            Tok::Str(s) => Ok(Expr::new(ExprKind::Str(s), pos)),
            Tok::LParen => {
                let e = self.expr()?;
                self.expect(Tok::RParen, "`)`")?;
                Ok(e)
            }
            Tok::Ident(name) => {
                if self.eat(&Tok::LParen) {
                    let mut args = Vec::new();
                    if !self.eat(&Tok::RParen) {
                        loop {
                            args.push(self.expr()?);
                            if self.eat(&Tok::RParen) { break; }
                            self.expect(Tok::Comma, "`,` or `)`")?;
                        }
                    }
                    Ok(Expr::new(ExprKind::Call(name, args), pos))
                } else {
                    Ok(Expr::new(ExprKind::Var(name), pos))
                }
            }
            t => Err(CompileError::new(pos, format!("expected an expression, found {}", describe(&t)))),
        }
    }
}

fn describe(t: &Tok) -> String {
    match t {
        Tok::Int(v) => format!("number `{v}`"),
        Tok::Ident(s) => format!("identifier `{s}`"),
        Tok::Str(_) => "a string".into(),
        Tok::Eof => "end of file".into(),
        other => format!("`{}`", match other {
            Tok::Fn => "fn", Tok::Let => "let", Tok::Var => "var", Tok::If => "if", Tok::Else => "else",
            Tok::While => "while", Tok::For => "for", Tok::In => "in", Tok::Return => "return",
            Tok::Break => "break", Tok::Continue => "continue", Tok::True => "true", Tok::False => "false",
            Tok::TInt => "int", Tok::TBool => "bool", Tok::LParen => "(", Tok::RParen => ")",
            Tok::LBrace => "{", Tok::RBrace => "}", Tok::LBracket => "[", Tok::RBracket => "]",
            Tok::Comma => ",", Tok::Colon => ":", Tok::Semi => ";", Tok::Arrow => "->", Tok::DotDot => "..",
            Tok::Assign => "=", Tok::Eq => "==", Tok::Ne => "!=", Tok::Lt => "<", Tok::Le => "<=",
            Tok::Gt => ">", Tok::Ge => ">=", Tok::Plus => "+", Tok::Minus => "-", Tok::Star => "*",
            Tok::Slash => "/", Tok::Percent => "%", Tok::AndAnd => "&&", Tok::OrOr => "||", Tok::Bang => "!",
            Tok::PlusEq => "+=", Tok::MinusEq => "-=",
            _ => "?",
        }),
    }
}
