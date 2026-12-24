use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/taskfold.ico");
    println!("cargo:rerun-if-changed=assets/taskfold.rc");

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "windows" {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();

    if target_env == "gnu" {
        let obj = out_dir.join("taskfold_res.o");
        let status = Command::new("windres")
            .args([
                "-I",
                "assets",
                "-i",
                "assets/taskfold.rc",
                "-O",
                "coff",
                "-o",
                obj.to_str().unwrap(),
            ])
            .status();
        match status {
            Ok(s) if s.success() => {
                println!("cargo:rustc-link-arg-bins={}", obj.display());
            }
            Ok(s) => {
                println!("cargo:warning=windres exited with status {s}; exe icon not embedded");
            }
            Err(e) => {
                println!("cargo:warning=windres not found ({e}); exe icon not embedded");
            }
        }
    } else if target_env == "msvc" {
        let res = out_dir.join("taskfold.res");
        let status = Command::new("rc.exe")
            .args([
                "/nologo",
                "/i",
                "assets",
                "/fo",
                res.to_str().unwrap(),
                "assets/taskfold.rc",
            ])
            .status();
        if let Ok(s) = status {
            if s.success() {
                println!("cargo:rustc-link-arg-bins={}", res.display());
            }
        }
    }
}
