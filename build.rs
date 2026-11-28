//! Embeds the manifest, icon and version info, and puts pdfium.dll next to the built exe.
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=resources");
    println!("cargo:rerun-if-changed=vendor/pdfium/pdfium.dll");
    embed_resource::compile("resources/skyleaf.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();

    // OUT_DIR lies somewhere under target/<profile>/build/ (the depth differs between Cargo
    // versions): the exe lands in target/<profile>.
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let profile = std::env::var("PROFILE").unwrap();
    let target_dir = out
        .ancestors()
        .find(|a| a.file_name().is_some_and(|n| n == "build") && a.parent().is_some_and(|p| p.ends_with(&profile)))
        .and_then(|b| b.parent());
    if let Some(dir) = target_dir {
        let src = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("vendor/pdfium/pdfium.dll");
        let dst = dir.join("pdfium.dll");
        let stale = match (std::fs::metadata(&src), std::fs::metadata(&dst)) {
            (Ok(a), Ok(b)) => a.len() != b.len() || a.modified().ok() > b.modified().ok(),
            (Ok(_), Err(_)) => true,
            _ => false,
        };
        if stale {
            let _ = std::fs::copy(&src, &dst);
        }
    }
}
