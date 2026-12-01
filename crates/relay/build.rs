//! Build script for the relay crate.
//!
//! On Linux targets only, compile the tiny X11 helpers and link libX11 /
//! libXtst. `xpointer.c` reads the pointer (R1 cursor overlay);
//! `xtest.c` drives XTest input (R3 viewer control on a real X11
//! desktop — Luna's own Linux adapter implements no input ops, so
//! coordinate clicks/typing go through XTest, after the grant,
//! lease, and policy checks in `control.rs`). On other platforms
//! there are no helpers and both paths fail honestly.
//!
//! NOTE: the target is decided from the `TARGET` environment variable,
//! not `cfg(target_os = ...)`. A build script is compiled for the
//! *host*, so `cfg(target_os)` is the host OS — cross-compiling for
//! Windows from Linux would otherwise try to build the X11 helpers
//! with the MinGW compiler and fail (Windows build, 2026-12-01).

fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("linux") {
        cc::Build::new()
            .file("src/xpointer.c")
            .compile("luna_xpointer");
        cc::Build::new().file("src/xtest.c").compile("luna_xtest");
        println!("cargo:rustc-link-lib=X11");
        println!("cargo:rustc-link-lib=Xtst");
        println!("cargo:rerun-if-changed=src/xpointer.c");
        println!("cargo:rerun-if-changed=src/xtest.c");
    }
}
