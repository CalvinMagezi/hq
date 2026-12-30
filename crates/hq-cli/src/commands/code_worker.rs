//! `hq code-worker`: HQ's own coder on a computer that is not running HQ's brain, started by the
//! host (`coder.open`) inside its sandbox and never typed. It reads no config and holds no key:
//! the model is HQ, on the other end of standard input and output.

#[cfg(unix)]
pub fn run() -> i32 {
    let Ok(checkout) = std::env::current_dir() else {
        return 1;
    };
    match tokio::runtime::Runtime::new() {
        Ok(runtime) => {
            runtime.block_on(hq_agent::computer_coder::worker::serve_stdio(checkout));
            0
        }
        Err(e) => {
            eprintln!("hq code-worker: {e}");
            1
        }
    }
}

#[cfg(not(unix))]
pub fn run() -> i32 {
    eprintln!("hq code-worker is not built for this platform");
    1
}
