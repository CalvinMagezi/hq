**A curve25519 library bug is patched or ruled out.** `curve25519-dalek` 5 moves to 5.1.0, which
fixes RUSTSEC-2026-0620, a wrong result in its AVX-512 code. Version 4.1.3 stays because the private
network library still needs it; its AVX-512 code is only built by a nightly Rust compiler, which HQ
releases do not use.
