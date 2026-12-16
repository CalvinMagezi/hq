# `hq_tools::harness_alias` is a re-export

`canonical_name` moved to `hq_core::harness_alias` so `hq-db` and the config can use it. The old
path stays for its callers in `hq-tools`. Remove it when they name `hq_core` directly.
