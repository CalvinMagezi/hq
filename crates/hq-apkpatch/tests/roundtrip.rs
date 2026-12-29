//! A release repacked, then patched from the one before it, comes out byte for byte.

use std::io::Write;

/// A tiny zip writer: `(name, contents, deflated)`, at another level than ours as a build tool might.
fn zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, raw, deflated) in entries {
        let data = if deflated {
            miniz_oxide::deflate::compress_to_vec(raw, 1)
        } else {
            raw.to_vec()
        };
        let method: u16 = if deflated { 8 } else { 0 };
        let local = out.len() as u32;
        let mut fields = Vec::new();
        fields.write_all(&method.to_le_bytes()).unwrap();
        fields.extend_from_slice(&[0; 4]); // time, date
        fields.extend_from_slice(&0u32.to_le_bytes()); // crc, unchecked here
        fields.extend_from_slice(&(data.len() as u32).to_le_bytes());
        fields.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        fields.extend_from_slice(&(name.len() as u16).to_le_bytes());
        fields.extend_from_slice(&0u16.to_le_bytes()); // extra
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&[20, 0, 0, 0]);
        out.extend_from_slice(&fields);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&data);
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&[20, 0, 20, 0, 0, 0]);
        central.extend_from_slice(&fields);
        central.extend_from_slice(&[0; 10]); // comment, disk, attributes
        central.extend_from_slice(&local.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let at = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    let n = (entries.len() as u16).to_le_bytes();
    out.extend_from_slice(&n);
    out.extend_from_slice(&n);
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&at.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Bytes that deflate somewhat but not to nothing.
fn program(seed: u64, len: usize) -> Vec<u8> {
    let mut x = seed;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % 61) as u8
        })
        .collect()
}

fn releases() -> (Vec<u8>, Vec<u8>) {
    let lib = program(1, 3 << 20);
    let mut changed = lib.clone();
    changed[1000..1100].fill(7);
    changed.splice(2_000_000..2_000_000, program(2, 5000));
    let font = program(3, 200_000);
    let old = zip(&[
        ("lib/arm64-v8a/libhq.so", &lib, true),
        ("res/font.ttf", &font, true),
        ("resources.arsc", b"old table", false),
    ]);
    let new = zip(&[
        ("lib/arm64-v8a/libhq.so", &changed, true),
        ("res/font.ttf", &font, true),
        ("resources.arsc", b"new table", false),
    ]);
    (old, new)
}

#[test]
fn a_patch_rebuilds_the_repacked_release_and_is_much_smaller() {
    let (old, new) = releases();
    let new = hq_apkpatch::repack(&new).unwrap();
    let patch = hq_apkpatch::make(&old, &new).unwrap();
    let mut back = Vec::new();
    let (size, sum) = hq_apkpatch::apply(&old, &patch, &mut back).unwrap();
    assert_eq!(back, new);
    assert_eq!(size, new.len() as u64);
    assert_eq!(sum.len(), 64);
    assert!(
        patch.len() * 20 < new.len(),
        "{} of {}",
        patch.len(),
        new.len()
    );
}

#[test]
fn an_entry_that_was_not_repacked_is_carried_whole() {
    let (old, new) = releases();
    let patch = hq_apkpatch::make(&old, &new).unwrap();
    let mut back = Vec::new();
    hq_apkpatch::apply(&old, &patch, &mut back).unwrap();
    assert_eq!(back, new);
    assert!(patch.len() > 1 << 20);
}

#[test]
fn a_patch_for_another_apk_or_a_cut_one_is_an_error_not_a_crash() {
    let (old, new) = releases();
    let new = hq_apkpatch::repack(&new).unwrap();
    let patch = hq_apkpatch::make(&old, &new).unwrap();
    let other = zip(&[("a.txt", b"something else", false)]);
    assert!(hq_apkpatch::apply(&other, &patch, Vec::new()).is_err());
    assert!(hq_apkpatch::apply(&old, &patch[..patch.len() / 2], Vec::new()).is_err());
    assert!(hq_apkpatch::apply(&old, b"nonsense", Vec::new()).is_err());
}
