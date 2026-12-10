//! Sets `CC_PROMPT_LOG_FINGERPRINT`, a hash of this crate's sources, so
//! `--version` and `doctor` can tell a stale build of the same version.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

/// FNV-1a 64-bit offset basis and prime.
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fnv1a(mut hash: u64, bytes: &[u8]) -> u64 {
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

/// Every file under `dir`, recursively.
fn files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            files(&path, out)?;
        } else {
            out.push(path);
        }
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let crate_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    let mut paths = vec![crate_dir.join("Cargo.toml")];
    files(&crate_dir.join("src"), &mut paths)?;
    // Hash the relative path with '/' separators, so the order and the
    // result are the same on every platform.
    let mut named: Vec<(String, PathBuf)> = paths
        .into_iter()
        .map(|p| {
            let rel = p.strip_prefix(&crate_dir).unwrap_or(&p);
            let name = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            (name, p)
        })
        .collect();
    named.sort();
    let mut hash = FNV_OFFSET;
    for (name, path) in &named {
        // CRLF and LF checkouts of the same source give the same hash.
        let text = String::from_utf8_lossy(&std::fs::read(path)?).replace("\r\n", "\n");
        hash = fnv1a(hash, name.as_bytes());
        hash = fnv1a(hash, &[0]);
        hash = fnv1a(hash, text.as_bytes());
        hash = fnv1a(hash, &[0]);
    }
    println!("cargo:rustc-env=CC_PROMPT_LOG_FINGERPRINT={hash:016x}");
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=Cargo.toml");
    Ok(())
}
