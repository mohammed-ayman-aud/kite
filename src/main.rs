//! kitec: compiler for Kite, a small statically typed language, to x86-64.
//!
//! Pipeline: lex -> parse -> type check -> optimise (AST) -> x86-64 asm -> cc (assemble + link).

mod ast;
mod check;
mod codegen;
mod error;
mod fold;
mod lexer;
mod parser;

use std::path::{Path, PathBuf};
use std::process::{exit, Command};

const USAGE: &str = "usage: kitec <file.kite> [-o out] [-S] [-O0] [--run]
  -o out   output executable (default: file name without extension)
  -S       write assembly (out.s) and stop
  -O0      disable the optimiser
  --run    run the program after compiling";

pub fn compile(src: &str, optimize: bool) -> Result<String, error::CompileError> {
    let toks = lexer::lex(src)?;
    let mut prog = parser::Parser::new(toks).program()?;
    check::check(&mut prog)?;
    if optimize {
        fold::optimize(&mut prog);
    }
    Ok(codegen::generate(&prog, &codegen::Options { optimize }))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut input, mut out, mut asm_only, mut opt, mut run) = (None, None, false, true, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-o" => out = it.next().cloned(),
            "-S" => asm_only = true,
            "-O0" => opt = false,
            "--run" => run = true,
            "-h" | "--help" => { println!("{USAGE}"); return; }
            _ if input.is_none() => input = Some(a.clone()),
            _ => { eprintln!("{USAGE}"); exit(2); }
        }
    }
    let Some(input) = input else { eprintln!("{USAGE}"); exit(2) };
    let src = std::fs::read_to_string(&input).unwrap_or_else(|e| { eprintln!("kitec: cannot read {input}: {e}"); exit(2) });
    let asm = match compile(&src, opt) {
        Ok(a) => a,
        Err(e) => { eprint!("{}", e.render(&input, &src)); exit(1) }
    };
    let exe = PathBuf::from(out.unwrap_or_else(|| Path::new(&input).with_extension("").to_string_lossy().into_owned()));
    let asm_path = exe.with_extension("s");
    std::fs::write(&asm_path, &asm).expect("write asm");
    if asm_only { return; }
    let st = Command::new("cc").arg(&asm_path).arg("-o").arg(&exe).status().expect("run cc");
    let _ = std::fs::remove_file(&asm_path);
    if !st.success() { eprintln!("kitec: assembler/linker failed"); exit(1); }
    if run {
        let exe_run = if exe.is_absolute() || exe.components().count() > 1 { exe.clone() } else { Path::new(".").join(&exe) };
        let st = Command::new(exe_run).status().expect("run program");
        exit(st.code().unwrap_or(1));
    }
}
