//! Injects the real application version into the compiled binary.
//!
//! Release builds receive `SMTP4DEV_VERSION` from the CI version job (for
//! example `4.0.0` for a tagged release or `4.0.0-ci20261226265` for a
//! prerelease). Local developer builds use `<cargo version>-dev+<git hash>`
//! instead of a stale hard-coded upstream version.

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=SMTP4DEV_VERSION");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    // Local dev versions embed the current git hash and dirty flag. Cargo
    // otherwise treats the build script output as fresh after a commit, which
    // leaves the reported version pointing at an older commit.
    if let Ok(manifest_dir) = std::env::var("CARGO_MANIFEST_DIR") {
        let manifest_dir = std::path::PathBuf::from(manifest_dir);
        for ancestor in manifest_dir.ancestors() {
            let git_dir = ancestor.join(".git");
            if git_dir.is_dir() {
                for marker in ["HEAD", "index"] {
                    let path = git_dir.join(marker);
                    if path.exists() {
                        println!("cargo:rerun-if-changed={}", path.display());
                    }
                }
                break;
            } else if git_dir.is_file() {
                println!("cargo:rerun-if-changed={}", git_dir.display());
                break;
            }
        }
    }
    let base = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".into());

    let version = match std::env::var("SMTP4DEV_VERSION") {
        Ok(value) if !value.trim().is_empty() => value.trim().trim_start_matches(['v', 'V']).to_string(),
        _ => dev_version(&base),
    };

    let assembly = assembly_version(&version, &base);
    println!("cargo:rustc-env=SMTP4DEV_BUILD_VERSION={version}");
    println!("cargo:rustc-env=SMTP4DEV_ASSEMBLY_VERSION={assembly}");
    let rustc = Command::new("rustc")
        .arg("--version")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().split_whitespace().take(2).collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("rustc {}", env!("CARGO_PKG_VERSION")));
    println!("cargo:rustc-env=SMTP4DEV_RUSTC_VERSION={rustc}");
}

fn dev_version(base: &str) -> String {
    let hash = Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty());

    match Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| !output.stdout.is_empty())
        .unwrap_or(false)
    {
        true => match hash {
            Some(hash) => format!("{base}-dev+{hash}.dirty"),
            None => format!("{base}-dev.dirty"),
        },
        false => match hash {
            Some(hash) => format!("{base}-dev+{hash}"),
            None => format!("{base}-dev"),
        },
    }
}

fn assembly_version(version: &str, fallback_base: &str) -> String {
    let numeric = version.split(['-', '+']).next().unwrap_or(version);
    let parts: Vec<&str> = numeric.split('.').collect();
    if parts.len() >= 3 && parts.iter().take(3).all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit())) {
        let mut out = parts.iter().take(4).map(|part| (*part).to_string()).collect::<Vec<_>>();
        while out.len() < 4 {
            out.push("0".into());
        }
        return out.join(".");
    }
    let parts: Vec<&str> = fallback_base.split(['-', '+']).next().unwrap_or(fallback_base).split('.').collect();
    let mut out = parts.iter().take(4).map(|part| (*part).to_string()).collect::<Vec<_>>();
    while out.len() < 4 {
        out.push("0".into());
    }
    out.join(".")
}
