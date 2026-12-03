// The reader and renderer intentionally abort on panic. The DLL lives in a Shell host:
// every COM entry needs an actual unwind boundary. Cargo's panic profile cannot be
// overridden per workspace member. The shim has no crate dependencies, so build
// this one DLL with its own panic strategy and the same Rust compiler and target.
use std::{env, path::PathBuf, process::Command};

fn main() {
    for file in ["lib.rs", "broker.rs", "protocol.rs"] {
        println!("cargo:rerun-if-changed=../src/{file}");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let profile = env::var_os("PROFILE").unwrap();
    // Cargo versions add a different number of directories between build/ and out/.
    let profile_dir = out
        .ancestors()
        .find(|p| {
            p.file_name().is_some_and(|n| n == "build")
                && p.parent().is_some_and(|v| v.file_name() == Some(&profile))
        })
        .and_then(|p| p.parent())
        .expect("Cargo profile directory");
    let stage = out.join("skyleaf_thumbnail.dll");
    let result = Command::new(env::var_os("RUSTC").unwrap())
        .args([
            "--crate-name",
            "skyleaf_thumbnail",
            "--crate-type=cdylib",
            "--edition=2021",
            "--target",
        ])
        .arg(env::var_os("TARGET").unwrap())
        .args([
            "-Cpanic=unwind",
            "-Copt-level=s",
            "-Clto=fat",
            "-Ccodegen-units=1",
            "-Cdebuginfo=0",
            "-Clink-arg=/NOIMPLIB",
            "../src/lib.rs",
            "-o",
        ])
        .arg(&stage)
        .status()
        .expect("building the Explorer thumbnail DLL");
    assert!(result.success(), "could not build the Explorer thumbnail DLL");
    let dll = profile_dir.join("skyleaf_thumbnail.dll");
    if std::fs::read(&dll).ok() != std::fs::read(&stage).ok() {
        std::fs::copy(stage, dll).expect("staging the Explorer thumbnail DLL");
    }
}
