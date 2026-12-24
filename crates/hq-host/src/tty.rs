//! The controlling side of a pseudo-terminal, held as a plain descriptor so that it can be passed
//! to a new build of the host (see `handoff`). The terminal library opens terminals but cannot
//! take one over, so everything a running pane needs from one is here.

use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
use rustix::io::{FdFlags, fcntl_getfd, fcntl_setfd};
use rustix::termios::{Winsize, tcsetwinsize};
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};

/// A copy of a descriptor something else owns, closed on exec like any other.
///
/// `raw` must be open and stay open for the length of the call.
pub(crate) fn duplicate(raw: RawFd) -> io::Result<OwnedFd> {
    // SAFETY: the caller holds the owner of `raw` open for the length of this call, and the
    // borrow does not outlive it.
    let borrowed = unsafe { BorrowedFd::borrow_raw(raw) };
    borrowed.try_clone_to_owned()
}

/// Takes ownership of a descriptor this process inherited across `exec`, and closes it on the
/// next one. Refused when nothing is open under that number.
///
/// Each number may be taken once: only the handoff that named it calls this.
pub(crate) fn inherited(raw: RawFd) -> io::Result<OwnedFd> {
    if raw <= 2 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("descriptor {raw} is a standard stream"),
        ));
    }
    // SAFETY: only reads the descriptor's flags, which is harmless for a number that is not open.
    let probe = unsafe { BorrowedFd::borrow_raw(raw) };
    fcntl_getfd(probe)?;
    // SAFETY: the descriptor is open, and it was left open across exec for this process to own.
    // Nothing else here holds it: the old image that did is gone.
    let owned = unsafe { OwnedFd::from_raw_fd(raw) };
    fcntl_setfd(&owned, FdFlags::CLOEXEC)?;
    Ok(owned)
}

/// Whether the descriptor survives the next `exec`.
pub(crate) fn keep_across_exec(fd: &impl AsFd, keep: bool) -> io::Result<()> {
    let flags = if keep {
        FdFlags::empty()
    } else {
        FdFlags::CLOEXEC
    };
    Ok(fcntl_setfd(fd, flags)?)
}

/// Sets the terminal's size. The kernel tells the programs in the foreground when it changes.
pub(crate) fn set_size(tty: &OwnedFd, rows: u16, cols: u16) -> io::Result<()> {
    let size = Winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    Ok(tcsetwinsize(tty, size)?)
}

/// Blocks until a read would not: output waiting, or the far side gone. False when the
/// descriptor can no longer be waited on.
pub(crate) fn wait_readable(tty: &File) -> bool {
    loop {
        let mut fds = [PollFd::new(tty.as_fd(), PollFlags::POLLIN)];
        match poll(&mut fds, PollTimeout::NONE) {
            Ok(_) => {
                return !fds[0]
                    .revents()
                    .is_some_and(|r| r.contains(PollFlags::POLLNVAL));
            }
            Err(nix::errno::Errno::EINTR) => {}
            Err(_) => return false,
        }
    }
}
