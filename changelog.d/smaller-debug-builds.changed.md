**Debug and test builds take far less disk.** Workspace crates now build with line tables only and
dependencies with no debug info, so a debug `hq` binary drops from about 2.1 GB to 0.7 GB and a
clean `target/` roughly halves. Panic backtraces still show file and line for HQ code. Set
`CARGO_PROFILE_DEV_DEBUG=2` when you need full debug info for a debugger.
