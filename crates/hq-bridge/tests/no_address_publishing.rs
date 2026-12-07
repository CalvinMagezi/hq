//! A bridge endpoint must never publish its address to a public directory. With a public relay in use
//! (the default), the relay is the only third party that learns a device is online. iroh's `N0` preset
//! would also publish the device id and its addresses to n0's DNS service, so every endpoint here is
//! built from `presets::Minimal` and this test fails if any source file reaches for another preset.

use std::{fs, path::Path};

const FORBIDDEN: &[&str] = &[
    "presets::N0",
    "presets::N0DisableRelay",
    "PkarrPublisher",
    "DnsDiscovery",
    "address_lookup(",
];

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn no_bridge_endpoint_publishes_or_looks_up_addresses_in_a_public_directory() {
    let mut files = Vec::new();
    rust_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    assert!(!files.is_empty());
    for file in files {
        let text = fs::read_to_string(&file).unwrap();
        for word in FORBIDDEN {
            assert!(
                !text.contains(word),
                "{} uses {word}: a bridge endpoint must not use a public address directory",
                file.display()
            );
        }
    }
}
