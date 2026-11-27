//! End-to-end tests: compile every program in tests/run at -O0 and -O2,
//! run it, and compare stdout + exit code; check tests/errors produce the
//! expected diagnostic.
use std::path::Path;
use std::process::Command;

fn kitec() -> &'static str { env!("CARGO_BIN_EXE_kitec") }

#[test]
fn run_programs() {
    let tmp = std::env::temp_dir().join("kite-tests");
    std::fs::create_dir_all(&tmp).unwrap();
    let mut n = 0;
    for entry in std::fs::read_dir("tests/run").unwrap() {
        let p = entry.unwrap().path();
        if p.extension().and_then(|e| e.to_str()) != Some("kite") { continue; }
        let src = std::fs::read_to_string(&p).unwrap();
        let want_exit: i32 = src.lines().next().and_then(|l| l.strip_prefix("// expect-exit: ")).map_or(0, |v| v.trim().parse().unwrap());
        let want_out = std::fs::read_to_string(p.with_extension("out")).unwrap();
        for opt in [true, false] {
            let exe = tmp.join(format!("{}-{}", p.file_stem().unwrap().to_str().unwrap(), opt));
            let mut cmd = Command::new(kitec());
            cmd.arg(&p).arg("-o").arg(&exe);
            if !opt { cmd.arg("-O0"); }
            let c = cmd.output().unwrap();
            assert!(c.status.success(), "{} failed to compile: {}", p.display(), String::from_utf8_lossy(&c.stderr));
            let r = Command::new(&exe).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&r.stdout), want_out, "stdout of {} (opt={opt})", p.display());
            assert_eq!(r.status.code(), Some(want_exit), "exit code of {} (opt={opt})", p.display());
            n += 1;
        }
    }
    assert!(n > 0);
}

#[test]
fn compile_errors() {
    for entry in std::fs::read_dir("tests/errors").unwrap() {
        let p = entry.unwrap().path();
        let src = std::fs::read_to_string(&p).unwrap();
        let want = src.lines().next().unwrap().strip_prefix("// error: ").expect("first line must be `// error: ...`");
        let c = Command::new(kitec()).arg(&p).arg("-S").arg("-o").arg(std::env::temp_dir().join("kite-err")).output().unwrap();
        assert!(!c.status.success(), "{} should not compile", p.display());
        let err = String::from_utf8_lossy(&c.stderr);
        assert!(err.contains(want), "{}: expected `{want}` in:\n{err}", p.display());
        assert!(err.contains(&format!("{}:", Path::new(&p).display())), "error should name the file");
    }
}
