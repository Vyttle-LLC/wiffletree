#[allow(dead_code)] // The bindings generator uses the rest.
#[path = "build/archive.rs"]
mod archive;

use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build/archive.rs");
    println!("cargo:rerun-if-env-changed={}", archive::DIRECTORY_VARIABLE);
    if variable("CARGO_CFG_TARGET_OS") != "macos" {
        return;
    }
    match library() {
        Ok(folder) => {
            println!("cargo:rustc-link-search=native={}", folder.display());
            println!("cargo:rustc-link-lib=static=ghostty-vt");
        }
        Err(error) => {
            eprintln!("\nghostty-vt: {error}\n");
            std::process::exit(1);
        }
    }
}

fn library() -> Result<PathBuf, String> {
    let architecture = match variable("CARGO_CFG_TARGET_ARCH").as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        other => return Err(format!("libghostty-vt has no macOS library for {other}.")),
    };
    let directory = std::env::var_os(archive::DIRECTORY_VARIABLE).map(PathBuf::from);
    if let Some(directory) = &directory {
        let file = directory.join(archive::FILE_NAME);
        println!("cargo:rerun-if-changed={}", file.display());
    }
    let out = variable("OUT_DIR");
    let out = Path::new(&out);
    let file = archive::obtain(directory.as_deref(), out, archive::download)?;
    archive::unpack_library(&file, out, architecture)
}

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("Cargo sets {name}"))
}
