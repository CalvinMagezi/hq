//! A backup must have no code path to a model or the network: it is sealed on the device and the
//! only thing that leaves is a file the person moves. The cheapest proof is that this crate
//! cannot name the crates that could send it anywhere.

const FORBIDDEN: &[&str] = &[
    "hq-llm",
    "hq-agent",
    "hq-web",
    "hq-relay",
    "hq-bridge",
    "reqwest",
    "hyper",
    "ureq",
    "async-openai",
];

#[test]
fn manifest_has_no_path_to_a_model_or_the_network() {
    let manifest = include_str!("../Cargo.toml");
    let deps = manifest
        .split("[dependencies]")
        .nth(1)
        .expect("has dependencies");
    for name in FORBIDDEN {
        let named = deps.lines().any(|l| l.trim_start().starts_with(name));
        assert!(!named, "{name} must not be a dependency");
    }
}
