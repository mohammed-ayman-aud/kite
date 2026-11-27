use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pos {
    pub line: u32,
    pub col: u32,
}

#[derive(Debug)]
pub struct CompileError {
    pub pos: Pos,
    pub msg: String,
}

impl CompileError {
    pub fn new(pos: Pos, msg: impl Into<String>) -> Self {
        CompileError { pos, msg: msg.into() }
    }

    /// Render the error with the offending source line and a caret.
    pub fn render(&self, file: &str, src: &str) -> String {
        let line = src.lines().nth(self.pos.line as usize - 1).unwrap_or("");
        let pad = " ".repeat(self.pos.col.saturating_sub(1) as usize);
        format!(
            "error: {}\n  --> {}:{}:{}\n   |\n{:>3}| {}\n   | {}^\n",
            self.msg, file, self.pos.line, self.pos.col, self.pos.line, line, pad
        )
    }
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.pos.line, self.pos.col, self.msg)
    }
}
