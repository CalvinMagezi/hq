# One-app screen control: what is untried or rough

**Reason skipped:** the change was built and tested on Linux, with no Mac or Windows PC to try it on.
**Date:** 2026-12-27
**Where:** `crates/hq-screen/src/only.rs`, `crates/hq-screen/src/mac.rs`, `crates/hq-tools/src/computer_screen/app.rs`
**Remove when:** a real Mac and Windows run has settled the points below.

`crates/hq-screen/src/only.rs` limits a session to one app. It ran against a real X server, with and without a window
manager, and compiles for macOS and Windows. It has not run on a real Mac or a real Windows PC.

- macOS: whether `screencapture -l` works from the host's session, whether window owner names match the names people
  use (`Code` for Visual Studio Code), and whether some system window at layer 0 makes HQ think another app has the
  keyboard are all unchecked.
- macOS: clicks are checked against ordinary windows and known prompts only. The Dock or a notification banner drawn
  over the app's window could take a click. The picture never shows them, so nothing is seen, but the click lands.
- macOS: the menu bar is not part of the app's picture or names, so menus are reached by shortcut.
- Linux and Windows: the screen is pictured and the rest blacked out, so an app's popup with no app name of its own is
  black too.
- Phones (`adb` and `this-phone`) have no one-app limit.
- The watch view says who is using the screen, not that they hold one app.
