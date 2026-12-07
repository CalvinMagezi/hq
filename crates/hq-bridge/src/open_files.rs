//! The bridge holds one descriptor per local connection it forwards and per peer stream, and macOS
//! starts a launchd job at 256, which a long wait on an away phone could fill. Raising the soft
//! limit to a safe ceiling at start keeps one stuck forward from taking the whole process down.

/// Descriptors the bridge may hold. Well below the usual hard limit, well above 256.
pub const WANTED: u64 = 8192;

/// Raises the soft limit to [`WANTED`], or the hard limit if that is lower. Returns the soft limit
/// now in force, or `None` when it could not be read or set (the process keeps what it had).
#[cfg(unix)]
pub fn raise() -> Option<u64> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is a valid out-pointer for the call.
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) } != 0 {
        return None;
    }
    // macOS reports an unlimited hard limit but refuses a soft limit above OPEN_MAX.
    let ceiling = if limit.rlim_max == libc::RLIM_INFINITY {
        WANTED
    } else {
        WANTED.min(limit.rlim_max)
    };
    if limit.rlim_cur >= ceiling {
        return Some(limit.rlim_cur);
    }
    limit.rlim_cur = ceiling;
    // SAFETY: `limit` is a valid in-pointer for the call.
    (unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) } == 0).then_some(ceiling)
}

#[cfg(not(unix))]
pub fn raise() -> Option<u64> {
    None
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn the_soft_limit_is_never_left_lower_than_it_was() {
        let before = {
            let mut l = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut l) };
            l.rlim_cur
        };
        let now = raise().expect("the limit can be read and set in a test");
        assert!(now >= before.min(WANTED));
    }
}
