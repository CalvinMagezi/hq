//! Sleeping until a caller arrives.

use nix::poll::{PollFd, PollFlags, poll};
use std::os::fd::AsFd;
use std::os::unix::net::UnixListener;
use std::time::Duration;

/// Sleeps until a caller connects on either socket, or `longest` passes (so the stop flag is
/// seen). The host used to look every 50 ms whether anyone had come, which kept a quiet host
/// waking 20 times a second; this wakes only when someone connects.
pub(super) fn for_callers(operator: &UnixListener, agents: &UnixListener, longest: Duration) {
    let mut fds = [
        PollFd::new(operator.as_fd(), PollFlags::POLLIN),
        PollFd::new(agents.as_fd(), PollFlags::POLLIN),
    ];
    // A failed wait (a signal, say) just means looking again at once.
    let _ = poll(&mut fds, longest.as_millis() as u16);
}
