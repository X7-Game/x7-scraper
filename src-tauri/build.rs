// SPDX-License-Identifier: GPL-3.0-or-later
//
// The ScreenScraper developer credentials are not in the repository. They
// come from the environment at build time (GitHub Actions secrets in CI,
// or variables set by the developer for a local build):
//
//   X7_SS_DEVID        the developer login
//   X7_SS_DEVPASSWORD  the developer password
//   X7_SS_SOFTNAME     optional, the software name sent to the API
//
// They are XOR-masked so they are not plain strings in the binary. That is
// not encryption (anyone can recover them from the program); it only keeps
// them out of a casual `strings` listing, as other scrapers do.

use std::env;
use std::fs;
use std::path::Path;

fn masked(name: &str, value: &str, key: &[u8]) -> String {
    let bytes: Vec<String> = value
        .bytes()
        .enumerate()
        .map(|(i, b)| format!("{}", b ^ key[i % key.len()]))
        .collect();
    format!("pub const {}: &[u8] = &[{}];\n", name, bytes.join(", "))
}

fn main() {
    for v in ["X7_SS_DEVID", "X7_SS_DEVPASSWORD", "X7_SS_SOFTNAME"] {
        println!("cargo:rerun-if-env-changed={v}");
    }
    let devid = env::var("X7_SS_DEVID").unwrap_or_default();
    let devpass = env::var("X7_SS_DEVPASSWORD").unwrap_or_default();
    let soft = env::var("X7_SS_SOFTNAME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("X7GameScraper/{}", env::var("CARGO_PKG_VERSION").unwrap()));

    // a key that changes with the build, derived from things the build has
    let seed = format!(
        "{}{}",
        env::var("CARGO_PKG_VERSION").unwrap_or_default(),
        env::var("TARGET").unwrap_or_default()
    );
    let mut key: Vec<u8> = seed
        .bytes()
        .enumerate()
        .map(|(i, b)| b.wrapping_mul(31).wrapping_add((i as u8).wrapping_mul(17)) ^ 0x5A)
        .collect();
    if key.is_empty() {
        key.push(0x5A);
    }

    let mut out = String::new();
    out.push_str(&format!(
        "pub const KEY: &[u8] = &[{}];\n",
        key.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(", ")
    ));
    out.push_str(&masked("DEVID", devid.trim(), &key));
    out.push_str(&masked("DEVPASSWORD", devpass.trim(), &key));
    out.push_str(&masked("SOFTNAME", soft.trim(), &key));
    let dest = Path::new(&env::var("OUT_DIR").unwrap()).join("devkey.rs");
    fs::write(dest, out).unwrap();

    tauri_build::build()
}
