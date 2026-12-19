//! Link a real Windows icon into both the desktop and its entry point.
//! Only the named desktop binaries receive this resource.
use std::{env, fs, path::PathBuf, process::Command};

pub fn link(bin: &str) {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let ico = "../../assets/Brand/prismglass-icon-refined.ico";
    println!("cargo:rerun-if-changed={ico}");
    println!("cargo:rerun-if-changed=../packaging/desktop_icon.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    let object = out.join(if msvc { "desktop.res" } else { "desktop.o" });
    // Passing a relative filename avoids RC escaping of absolute Windows
    // paths and supports projects in non-ASCII directories.
    fs::copy(ico, out.join("desktop.ico")).expect("copy desktop icon");
    fs::write(out.join("desktop.rc"), "101 ICON \"desktop.ico\"\r\n").unwrap();
    let mut compiler = if msvc {
        let mut cmd = Command::new("rc.exe");
        cmd.args(["/nologo", "/fo", "desktop.res", "desktop.rc"]);
        cmd
    } else {
        println!("cargo:rerun-if-env-changed=WINDRES");
        let default = if cfg!(windows) {
            "windres.exe"
        } else {
            "x86_64-w64-mingw32-windres"
        };
        let mut cmd = Command::new(env::var_os("WINDRES").unwrap_or_else(|| default.into()));
        cmd.args(["-i", "desktop.rc", "-O", "coff", "-o", "desktop.o"]);
        cmd
    };
    match compiler.current_dir(out).status() {
        Ok(status) if status.success() => {
            println!("cargo:rustc-link-arg-bin={bin}={}", object.display())
        }
        Ok(_) => panic!("desktop icon compilation failed"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!(
                "cargo:warning=Desktop icon unavailable without the Windows resource compiler"
            );
        }
        Err(e) => panic!("desktop resource compiler failed: {e}"),
    }
}
