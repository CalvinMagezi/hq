//! `hq speak` by itself, so the phone app's own code can be tried on a computer without building `hq`
//! (`TalkLiveTest` in the Android app): `cargo build --release -p hq-phonon --example speak`

fn main() {
    // The first word is the command, as it is for `hq`.
    std::process::exit(hq_phonon::run(std::env::args().skip(2)));
}
