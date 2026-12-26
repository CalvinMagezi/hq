use super::*;

fn talks(dir: &Path) -> Arc<Talks> {
    Arc::new(Talks::new(dir, None, Arc::new(|_| {})))
}

#[test]
fn a_choice_is_kept_and_a_voice_nobody_picked_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let first = talks(dir.path());
    assert_eq!(first.choices().voice, 0);
    first
        .choose(5, EarsKind::Kroko, Listening::Earbuds)
        .unwrap();
    let again = talks(dir.path()).choices();
    assert_eq!(
        (again.voice, again.ears, again.listening),
        (5, EarsKind::Kroko, Listening::Earbuds)
    );
    first.choose(99, EarsKind::Kroko, Listening::Auto).unwrap();
    assert_eq!(first.choices().voice, 5);
}

#[test]
fn a_file_with_only_a_wait_changed_is_read() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("talk")).unwrap();
    std::fs::write(
        dir.path().join("talk/choices.json"),
        r#"{"timing":{"pause_ms":300},"later":1}"#,
    )
    .unwrap();
    let read = talks(dir.path()).choices();
    assert_eq!(read.timing.pause_ms, 300);
    assert_eq!(read.timing.give_up_ms, Timing::default().give_up_ms);
}

#[test]
fn the_waits_are_told_as_two_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let talks = talks(dir.path());
    assert_eq!(usual(&talks.waits.lock().unwrap()), None);
    for think in 1..=300u64 {
        talks.waited(Waits {
            think,
            ..Waits::default()
        });
    }
    let told = usual(&talks.waits.lock().unwrap()).unwrap();
    assert_eq!(
        (told.answers, told.half_within, told.most_within),
        (50, 275, 295)
    );
    let of = |think| Waits {
        think,
        ..Waits::default()
    };
    let few = usual(&[of(900), of(6_700), of(3_100)]).unwrap();
    assert_eq!((few.half_within, few.most_within), (3_100, 6_700));
    let kept: Vec<Waits> = read(&dir.path().join("talk/waits.json"));
    assert_eq!(kept.len(), WAITS_KEPT);
}

#[test]
fn nothing_is_going_on_until_somebody_begins() {
    let dir = tempfile::tempdir().unwrap();
    let talks = talks(dir.path());
    assert!(!talks.act(Act::End));
    assert!(!dir.path().join("talk").exists(), "and nothing is written");
}

#[test]
fn the_window_sits_in_the_top_right_corner_and_always_on_the_screen() {
    let screen = Rect {
        x: 100.0,
        y: 0.0,
        w: 3024.0,
        h: 1964.0,
    };
    let at = place_on(screen, 2.0);
    assert_eq!((at.w, at.h), (840.0, 1040.0));
    assert_eq!((at.x, at.y), (100.0 + 3024.0 - 840.0 - 48.0, 112.0));
    let tiny = Rect {
        x: 0.0,
        y: 0.0,
        w: 400.0,
        h: 300.0,
    };
    assert_eq!(place_on(tiny, 1.0), tiny);
}

#[test]
fn its_key_and_menu_id_are_its_own() {
    assert_ne!(MENU_ACCELERATOR, crate::deskbar::MENU_ACCELERATOR);
    let taken = crate::menu::sections()
        .into_iter()
        .flat_map(|s| s.items)
        .any(|i| i.accelerator == MENU_ACCELERATOR || i.id == MENU_ID);
    assert!(!taken);
}

#[cfg(unix)]
#[tokio::test]
async fn the_model_is_lent_only_while_the_door_is_open() {
    use hq_talk::loan::{Borrowed, No, NotLent};
    use tokio::net::UnixStream;
    let dir = tempfile::tempdir().unwrap();
    let talks = talks(dir.path());
    assert!(!talks.choices().lend, "off until the owner turns it on");
    let bridge = dir.path().join("bridge");
    let socket = bridge.join(hq_core::config::TALK_MODEL_SOCKET);
    // Nothing answers on this port, so there is no model to lend, and it says so.
    let open = lend::open(talks.clone(), &bridge, "127.0.0.1:1".into()).unwrap();
    let ask = Borrowed::open(UnixStream::connect(&socket).await.unwrap()).await;
    assert!(matches!(ask.err(), Some(NotLent::No(No::NoModel))));
    let (say, _going) = unbounded_channel();
    talks.now.lock().unwrap().going = Some(say);
    let ask = Borrowed::open(UnixStream::connect(&socket).await.unwrap()).await;
    assert!(matches!(ask.err(), Some(NotLent::No(No::Busy))));
    drop(open);
    assert!(UnixStream::connect(&socket).await.is_err());
}
