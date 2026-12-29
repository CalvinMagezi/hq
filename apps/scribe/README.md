# hq-scribe

Writes out a recording as text, on the phone. Share a voice note or a recording to AgentHQ and the
words appear in the share sheet; only the words go to the chat. The sound stays on the device.

It is built on [tinyasr](https://github.com/dkaraush/tinyasr), the speech recognition code and models
Telegram uses on the device.

## Licence

tinyasr and its models are GPL-3.0-or-later, so this program is too (`LICENSE`). It is kept apart on
purpose: it has its own Cargo workspace, nothing in HQ links it, and the app runs it as a separate
process that reads sound on standard input and writes lines of JSON on standard output. HQ's own code
stays MIT. An APK built with `-Phq.scribe` carries a GPL program, and whoever hands that APK on owes
its source: this folder plus the tinyasr commit pinned in `fetch-tinyasr.sh`.
`hq-scribe --license` prints the licence text from inside the built program.

The models are not packaged. The phone downloads them from the tinyasr repository at the pinned
commit, with a size and SHA-256 check (`ScribeParts.kt`).

## Build

```bash
cd apps/scribe
./fetch-tinyasr.sh        # about 1 MB of source, at the pinned commit
cargo test --locked
```

For the phone, with the Android NDK:

```bash
rustup target add aarch64-linux-android
CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android26-clang \
  cargo build --release --locked --target aarch64-linux-android
```

Then build the app with `-Phq.scribe=<absolute path to hq-scribe>`. Without it the app offers no
writing out and hands a shared recording to HQ as a file.

## Protocol

```bash
hq-scribe --model en-es-it-pt.tzf --vad silero_vad.onnx [--lang en] [--hint Ekyuma] < audio.f32
```

Input is 16 kHz mono 32-bit float, little endian, no header. Output is one object per line:
`{"type":"text","text":"...","at":1.2}`, then `{"type":"done","seconds":3.4}`, or
`{"type":"error","message":"..."}` with a non-zero exit.

## Moving to a newer tinyasr

Change the commit in `fetch-tinyasr.sh` and `ScribeParts.kt` together, with the sizes and hashes of
the two model files, then `cargo update -p tinyasr` and run the tests.
