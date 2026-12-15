//! Finds libmpv to link against. On macOS a Homebrew install wins; without
//! one, the copy inside IINA.app is used. `SLIDER_LIBMPV_DIR` overrides both.
//! The folder is also written into the binary's rpath, so it runs without
//! extra environment variables.

use std::path::{Path, PathBuf};

const IINA: &str = "/Applications/IINA.app/Contents/Frameworks";

fn main() {
    println!("cargo:rerun-if-env-changed=SLIDER_LIBMPV_DIR");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return; // Linux: libmpv comes from the system's library path.
    }
    let candidates: Vec<PathBuf> = std::env::var_os("SLIDER_LIBMPV_DIR")
        .map(|d| vec![PathBuf::from(d)])
        .unwrap_or_else(|| {
            ["/opt/homebrew/lib", "/usr/local/lib", IINA]
                .iter()
                .map(PathBuf::from)
                .collect()
        });
    let Some((dir, file)) = candidates.iter().find_map(|d| find(d)) else {
        println!(
            "cargo:warning=libmpv not found: install IINA or `brew install mpv`, or set SLIDER_LIBMPV_DIR"
        );
        return;
    };
    // The linker wants `libmpv.dylib`; IINA ships only `libmpv.2.dylib`.
    let link_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("libmpv");
    std::fs::create_dir_all(&link_dir).unwrap();
    let link = link_dir.join("libmpv.dylib");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&file, &link).unwrap();
    println!("cargo:rustc-link-search=native={}", link_dir.display());
    println!("cargo:rustc-link-arg=-Wl,-rpath,{}", dir.display());
    println!("cargo:rerun-if-changed={}", file.display());
}

fn find(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    ["libmpv.dylib", "libmpv.2.dylib"]
        .iter()
        .map(|f| dir.join(f))
        .find(|p| p.exists())
        .map(|p| (dir.to_path_buf(), p))
}
