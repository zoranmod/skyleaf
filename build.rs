//! Embeds the manifest, icon and version info, puts pdfium.dll next to the built exe, and turns
//! the Sky family's design tokens into Rust constants.
use std::path::PathBuf;

#[path = "build_tokens.rs"]
mod build_tokens;

fn main() {
    println!("cargo:rerun-if-changed=design/sky-tokens.json");
    println!("cargo:rerun-if-changed=build_tokens.rs");
    let json = std::fs::read_to_string("design/sky-tokens.json").expect("design/sky-tokens.json");
    let code = build_tokens::generate(&json).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("sky_tokens.rs"), code).unwrap();

    println!("cargo:rerun-if-changed=resources");
    check_version(env!("CARGO_PKG_VERSION"));
    println!("cargo:rerun-if-changed=vendor/pdfium/pdfium.dll");
    embed_resource::compile("resources/skyleaf.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();

    // Local builds display today's date. CI may pin the date to the source revision.
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let secs = match std::env::var("SOURCE_DATE_EPOCH") {
        Ok(epoch) => epoch.parse::<u64>().expect("SOURCE_DATE_EPOCH must be UTC seconds since 1970"),
        Err(_) => std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
    };
    println!("cargo:rustc-env=SKYLEAF_BUILD_DATE={}", civil_date((secs / 86_400) as i64));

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
        let stale = match (std::fs::read(&src), std::fs::read(&dst)) {
            (Ok(a), Ok(b)) => a != b,
            (Ok(_), Err(_)) => true,
            _ => false,
        };
        if std::fs::metadata(&src).is_err() {
            println!("cargo:warning=vendor/pdfium/pdfium.dll is missing: the app won't open PDFs (see README)");
        }
        if stale {
            if let Err(e) = std::fs::copy(&src, &dst) {
                // (not fatal: the copy there may be in use by a running Skyleaf)
                println!("cargo:warning=pdfium.dll could not be copied to {}: {e}", dst.display());
            }
        }
    }
}

/// A manual version bump must also update Explorer's fields and the manifest.
fn check_version(version: &str) {
    let rc = std::fs::read_to_string("resources/skyleaf.rc").expect("skyleaf.rc");
    let manifest = std::fs::read_to_string("resources/skyleaf.manifest.xml").expect("skyleaf.manifest.xml");
    let numeric = version.replace('.', ",");
    for field in ["FileVersion", "ProductVersion"] {
        for expected in [format!("{field} {numeric},0").to_uppercase(), format!("VALUE \"{field}\", \"{version}\"")] {
            assert!(rc.lines().any(|s| s.trim() == expected), "skyleaf.rc should contain {expected}");
        }
    }
    let expected = format!("version=\"{version}.0\"");
    assert!(manifest.lines().any(|s| s.contains("<assemblyIdentity") && s.contains("name=\"Skyleaf\"")
        && s.contains(&expected)), "skyleaf.manifest.xml should contain {expected}");
}

/// Days since 1970-01-01 as "29 Nov 2026" (H. Hinnant's civil-from-days).
fn civil_date(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{day} {} {year}", MONTHS[(month - 1) as usize])
}
