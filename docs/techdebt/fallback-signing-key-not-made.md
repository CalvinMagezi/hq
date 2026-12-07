# The second release signature is built but its key has not been made, so a Mac with no Homebrew cannot run install.sh

**Reason skipped:** making the key and storing its private half as a repository secret is the owner's step, and a session must not hold a release signing key.
**Date:** 2026-12-07
**Where:** `apps/site/public/install.sh` (`FALLBACK_PUBKEY=""`), `release/fallback-signing.pub` (absent), `scripts/release/fallback-setup.sh`
**Remove when:** `scripts/release/fallback-setup.sh` has been run, its pull request merged, and a release carries `manifest.json.ecdsa`.

Until then `install.sh` stops on a Mac with neither minisign nor OpenSSL 3 with "install minisign (brew install minisign)", which needs Homebrew first. The README and `docs/JOIN_A_MACHINE.md` keep the `brew install minisign` line for that reason; drop it when this file goes.
