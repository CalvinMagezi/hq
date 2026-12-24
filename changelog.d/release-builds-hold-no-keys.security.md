**The key that signs HQ's Android apps no longer sits next to the build.** The apps are now built in a
job with no secrets, and a second job that builds nothing checks and signs them. Your phone sees the same
key, so updates carry on as before. Release builds of every kind start clean instead of from a shared
cache, package installs no longer run install scripts, every Android library is checked against a recorded
hash, the desktop app's Rust dependencies are checked in CI like the server's, and several outdated
libraries in the web pages and the desktop app were updated. CI fails if a workflow drops one of these rules.
