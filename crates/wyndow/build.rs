//! TEMPORARY (T01 acceptance): proves the CI size check fails. Reverted next.

fn main() {
    let out = std::env::var("OUT_DIR").expect("OUT_DIR");
    std::fs::write(format!("{out}/dummy.bin"), vec![0xAB_u8; 5 * 1024 * 1024]).expect("write");
}
