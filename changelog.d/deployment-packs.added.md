**A checker for deployment packs.** A new `hq-pack` crate reads and validates a pack: one `pack.yaml`
that can set brand colors, the app name, replacement wording, which tools and built-in skills stay on,
a few defaults and the order of the first-run steps. It refuses anything that is not plain data and
treats the file as untrusted. Nothing loads a pack yet, so HQ behaves as before; see `docs/PACKS.md`.
