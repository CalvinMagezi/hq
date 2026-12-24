//! What a device answers its paired peers itself (its state, the follow grant, a handover, its facts,
//! its apps, a lease) is answered inside the process: the paired list is the only way in, so no such
//! service may sit on an address another program on the machine could open.

use hq_bridge::{
    DoorTarget, EndpointId, Services, apps, apps::AppsListener, facts, facts::FactsListener,
    follow, follow::FollowListener, handover, handover::HandoverListener, lease,
    lease::LeaseListener, state, state::StateListener,
};
use hq_db::Database;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

fn some_peer() -> BTreeSet<EndpointId> {
    [iroh::SecretKey::from_bytes(&[7; 32]).public()].into()
}

#[tokio::test]
async fn no_service_a_device_answers_itself_has_an_address() {
    let mut services = Services::new(BTreeMap::new());
    let follow = FollowListener::serve(Arc::new(|| Some("made-up".into())));
    follow.offer(&mut services, some_peer());
    let handover = HandoverListener::serve(Arc::new(|| {
        Box::pin(async { handover::Reply::refused("made-up") })
    }));
    handover.offer(&mut services, some_peer());
    let state = StateListener::serve(Arc::new(state::State::unknown));
    state.offer(&mut services, some_peer());
    let facts = FactsListener::serve(Arc::new(Vec::new));
    facts.offer(&mut services, some_peer());
    let apps = AppsListener::serve(Arc::new(|_| Vec::new()));
    apps.offer(&mut services, some_peer());
    let voter = lease::open_voter(&Database::open_memory().unwrap()).unwrap();
    let lease = LeaseListener::serve(voter);
    lease.offer(&mut services, some_peer());

    let offered: BTreeSet<&str> = services.targets.keys().map(String::as_str).collect();
    let expected = [
        follow::SERVICE,
        handover::SERVICE,
        state::SERVICE,
        facts::SERVICE,
        apps::SERVICE,
        lease::SERVICE,
    ];
    assert_eq!(offered, expected.into());
    for (name, target) in &services.targets {
        assert!(
            matches!(target, DoorTarget::InProcess(_)),
            "{name} answers on {target:?}, which any program on this machine can open"
        );
        assert!(
            services.peers.contains_key(name),
            "{name} is offered to every paired device"
        );
    }
}
