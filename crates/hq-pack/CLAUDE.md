# Deployment packs (`hq-pack`)

A pack is a directory holding exactly one file, `pack.yaml`. This crate reads and checks it. It is a
leaf: it depends on `serde`, `serde_yaml`, `serde_json`, `thiserror`,
`unsafe-libyaml` (already in the lock through serde_yaml) and (unix) `libc`, never on `hq-core`. Nothing loads a pack yet; the reference for authors is `docs/PACKS.md`, the plan is
`docs/plans/deployment-packs.md`.

## Entry points

| What | Path |
|------|------|
| Manifest types (every struct refuses unknown keys), the token list | `src/manifest.rs` |
| The English strings catalogue, embedded with `include_str!` from `apps/strings/en.yaml`, and the placeholder reader that mirrors `scripts/strings/build.ts` | `src/catalogue.rs` |
| The `defaults` allowlist and the deny list | `src/policy.rs` |
| Stock token values and the WCAG contrast ratio | `src/contrast.rs` |
| `load_dir`, `validate_bytes`, `validate_text`, `Problem`, `Pack`, `PackView` | `src/validate.rs` |
| Accept, refuse and hostile-input tests; fixtures are real directories only when they hold no symlink or odd mode | `tests/` |

## Rules

- **The pack is untrusted input.** No function here may panic, hang or recurse without a bound on any
  bytes. `tests/hostile.rs` feeds random, truncated and mutated input; add a case there for every new
  parser path.
- Collect every problem and return them together; `Problem` values never carry more than a short
  excerpt of what the pack said.
- Wording that reaches a screen is checked here (`src/text.rs`: no control or invisible characters, no `//`, no `%`, a length cap,
  the catalogue's placeholders). A new rule gets a `refuses_*` test in `tests/refuse.rs`.
- Tools, skills and defaults stay out of `PackView`. The view is what the apps see; widening it is a
  privacy decision (the pack tells which vertical runs here).
- Any new `defaults` key goes on `DEFAULT_KEYS` and must not match the deny list
  (`policy::tests::the_allowlist_never_meets_the_deny_list`). Security settings never go on it.
- `serde_yaml` drops `!!` tags, so `src/yamlscan.rs` walks the libyaml parser events instead and
  refuses any tag, any `%TAG` directive and nesting past 64, before serde_yaml sees the text. The
  only unsafe code is that one function (`scan`) and the unix fd calls in `src/dir.rs`. Keep both small, and keep `refuses_a_yaml_tag` and `a_bang_inside_quotes_a_comment_or_a_word_is_not_a_tag` passing.
- The catalogue is embedded, so a renamed sentence key in `apps/strings/en.yaml` makes a pack that
  overrides it fail validation. That is intended.
