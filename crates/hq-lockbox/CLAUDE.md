# CLAUDE.md for `crates/hq-lockbox/`

The store behind the Lockbox: keys, tool sign-ins and website logins. Read
`docs/security/LOCKBOX.md` first, it says what is promised to the owner and where each part lives.

## Rules

- **No network, no model and nothing of HQ in here.** The crate takes a folder and a `KeySource`.
- **`Lockbox::open` is the one door to a value.** It checks the freeze, the owner's switch and the
  caller's permission, and writes the record before it answers. No second way in, and no `Debug`,
  `Serialize` or `Display` on `Secret` or `MasterKey`.
- **What can be read without the key is bound to the seal** (`seal.rs`, `Meta`). A new field that
  decides where or how a value is sent goes into `Meta`, so an edit on disk breaks the item.
- **Never make a key while sealed things exist** (`store.rs`), and never replace one that cannot be
  read: both would lose what is sealed.
- **Freezing needs no key.** It is a plain marker file, so Stop everything works on a broken Lockbox.
- **Errors name an item, never a value.** They are shown to the owner and to the model.
- Who the caller is comes from HQ (`Who`), never from what a model wrote.

`src/store_tests.rs` has the behaviour: tampering, a swapped key, permissions, expiry, freezing and
the record.
