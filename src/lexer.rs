//! Hand-written lexer: source text -> tokens with line:col positions.

use crate::error::{CompileError, Pos};

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Int(i64),
    Ident(String),
    Str(String),
    // keywords
    Fn, Let, Var, If, Else, While, For, In, Return, Break, Continue, True, False,
    TInt, TBool,
    // punctuation
    LParen, RParen, LBrace, RBrace, LBracket, RBracket,
    Comma, Colon, Semi, Arrow, DotDot,
    Assign, Eq, Ne, Lt, Le, Gt, Ge,
    Plus, Minus, Star, Slash, Percent, AndAnd, OrOr, Bang,
    PlusEq, MinusEq,
    Eof,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub tok: Tok,
    pub pos: Pos,
}

pub fn lex(src: &str) -> Result<Vec<Token>, CompileError> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let (mut i, mut line, mut col) = (0usize, 1u32, 1u32);

    macro_rules! bump {
        () => {{
            if chars[i] == '\n' { line += 1; col = 1; } else { col += 1; }
            i += 1;
        }};
    }

    while i < chars.len() {
        let c = chars[i];
        let pos = Pos { line, col };
        if c.is_whitespace() { bump!(); continue; }
        if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' { bump!(); }
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_') { bump!(); }
            let text: String = chars[start..i].iter().filter(|&&ch| ch != '_').collect();
            let v = text.parse::<i64>()
                .map_err(|_| CompileError::new(pos, format!("integer literal `{text}` does not fit in 64 bits")))?;
            out.push(Token { tok: Tok::Int(v), pos });
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') { bump!(); }
            let word: String = chars[start..i].iter().collect();
            let tok = match word.as_str() {
                "fn" => Tok::Fn, "let" => Tok::Let, "var" => Tok::Var, "if" => Tok::If,
                "else" => Tok::Else, "while" => Tok::While, "for" => Tok::For, "in" => Tok::In,
                "return" => Tok::Return, "break" => Tok::Break, "continue" => Tok::Continue,
                "true" => Tok::True, "false" => Tok::False, "int" => Tok::TInt, "bool" => Tok::TBool,
                _ => Tok::Ident(word),
            };
            out.push(Token { tok, pos });
            continue;
        }
        if c == '\'' {
            // character literal -> integer, e.g. '#' or '\n'
            bump!();
            let ch = match chars.get(i) {
                Some('\\') => { bump!(); let e = *chars.get(i).ok_or_else(|| CompileError::new(pos, "unterminated character literal"))?; escape(e, pos)? }
                Some(&ch) => ch,
                None => return Err(CompileError::new(pos, "unterminated character literal")),
            };
            bump!();
            if chars.get(i) != Some(&'\'') { return Err(CompileError::new(pos, "unterminated character literal")); }
            bump!();
            out.push(Token { tok: Tok::Int(ch as i64), pos });
            continue;
        }
        if c == '"' {
            bump!();
            let mut s = String::new();
            loop {
                match chars.get(i) {
                    None | Some('\n') => return Err(CompileError::new(pos, "unterminated string literal")),
                    Some('"') => { bump!(); break; }
                    Some('\\') => { bump!(); let e = *chars.get(i).ok_or_else(|| CompileError::new(pos, "unterminated string literal"))?; s.push(escape(e, pos)?); bump!(); }
                    Some(&ch) => { s.push(ch); bump!(); }
                }
            }
            out.push(Token { tok: Tok::Str(s), pos });
            continue;
        }
        let next = chars.get(i + 1).copied();
        let (tok, len) = match (c, next) {
            ('-', Some('>')) => (Tok::Arrow, 2),
            ('.', Some('.')) => (Tok::DotDot, 2),
            ('=', Some('=')) => (Tok::Eq, 2),
            ('!', Some('=')) => (Tok::Ne, 2),
            ('<', Some('=')) => (Tok::Le, 2),
            ('>', Some('=')) => (Tok::Ge, 2),
            ('&', Some('&')) => (Tok::AndAnd, 2),
            ('|', Some('|')) => (Tok::OrOr, 2),
            ('+', Some('=')) => (Tok::PlusEq, 2),
            ('-', Some('=')) => (Tok::MinusEq, 2),
            ('(', _) => (Tok::LParen, 1), (')', _) => (Tok::RParen, 1),
            ('{', _) => (Tok::LBrace, 1), ('}', _) => (Tok::RBrace, 1),
            ('[', _) => (Tok::LBracket, 1), (']', _) => (Tok::RBracket, 1),
            (',', _) => (Tok::Comma, 1), (':', _) => (Tok::Colon, 1), (';', _) => (Tok::Semi, 1),
            ('=', _) => (Tok::Assign, 1), ('<', _) => (Tok::Lt, 1), ('>', _) => (Tok::Gt, 1),
            ('+', _) => (Tok::Plus, 1), ('-', _) => (Tok::Minus, 1), ('*', _) => (Tok::Star, 1),
            ('/', _) => (Tok::Slash, 1), ('%', _) => (Tok::Percent, 1), ('!', _) => (Tok::Bang, 1),
            _ => return Err(CompileError::new(pos, format!("unexpected character `{c}`"))),
        };
        for _ in 0..len { bump!(); }
        out.push(Token { tok, pos });
    }
    out.push(Token { tok: Tok::Eof, pos: Pos { line, col } });
    Ok(out)
}

fn escape(e: char, pos: Pos) -> Result<char, CompileError> {
    Ok(match e {
        'n' => '\n', 't' => '\t', '\\' => '\\', '"' => '"', '\'' => '\'', '0' => '\0',
        _ => return Err(CompileError::new(pos, format!("unknown escape `\\{e}`"))),
    })
}
