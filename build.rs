//! Embeds the manifest, icon and version info, and puts pdfium.dll next to the built exe.
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=resources");
    println!("cargo:rerun-if-changed=vendor/pdfium/pdfium.dll");
    embed_resource::compile("resources/skyleaf.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();

    // the build's date, shown beside the version ("29 Nov 2026"); this script runs again when
    // the version changes (it is in resources/skyleaf.rc), so it is the date of each version
    println!("cargo:rerun-if-changed=Cargo.toml");
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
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
        let stale = match (std::fs::metadata(&src), std::fs::metadata(&dst)) {
            (Ok(a), Ok(b)) => a.len() != b.len() || a.modified().ok() > b.modified().ok(),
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
