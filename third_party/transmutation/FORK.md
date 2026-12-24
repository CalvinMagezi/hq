# transmutation 0.3.5, with zip 9

This is `transmutation` 0.3.5 from crates.io (MIT, HiveLLM Team) with six changes, so the build no
longer carries zip 8.6.0 and its security advisories. The root `Cargo.toml` points `[patch.crates-io]`
here. Only the library source is kept.

1. `zip = "9"` (default features off, `deflate`) instead of `zip = "8.6"`.
2. `src/converters/archive.rs`: `file.name()` returns a `Result` in zip 9, so it is `file.name()?`.
3. `quick-xml` asks for its `serialize` feature itself. umya-spreadsheet used to switch it on for us.
4. The `authors` line (an email address) is removed, and rustfmt has run over the sources.
5. The build script, the binary, examples, benches, tests and dev-dependencies are removed.
6. Twelve libraries the sources never name are no longer asked for (`imageproc`, `comrak`,
   `pulldown-cmark`, `rayon` and others), and `image` comes only with `docling-ffi`. `imageproc` alone
   brought an AV1 video encoder, a matrix library and a Fourier transform into every HQ build.

HQ calls only the PDF text layer. Its `office` feature stays off, which also drops docx-rs and
umya-spreadsheet from this crate.

Remove this directory and the patch entry once a transmutation release uses zip 9.
