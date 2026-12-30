use super::*;
use std::collections::VecDeque;
use std::sync::Mutex;

/// What one request comes to.
enum Try {
    /// No signal: it fails at once.
    Dead,
    /// The provider says no.
    Refused,
    /// Sent, and nothing ever comes back.
    Hangs,
    /// Words after so many seconds. With `true` the line dies after the last one, else it ends.
    Says(u64, &'static [&'static str], bool),
}

#[derive(Default)]
struct Line {
    tries: Mutex<VecDeque<Try>>,
    /// What each request was to go on from, and whether over a new connection.
    asked: Mutex<Vec<(String, bool)>>,
    began: Mutex<Option<Duration>>,
}

#[async_trait]
impl Asks for Line {
    async fn ask(&self, so_far: &str, fresh: bool) -> Result<Words> {
        self.asked.lock().unwrap().push((so_far.into(), fresh));
        let next = self.tries.lock().unwrap().pop_front();
        match next.unwrap_or(Try::Dead) {
            Try::Dead => Err(LlmError::Network("no route".into()).into()),
            Try::Refused => Err(LlmError::Refused {
                status: 400,
                message: "no".into(),
            }
            .into()),
            Try::Hangs => std::future::pending().await,
            Try::Says(after, words, dies) => {
                tokio::time::sleep(Duration::from_secs(after)).await;
                let words = futures::stream::iter(words.iter().map(|w| Ok(w.to_string())));
                if dies {
                    return Ok(words.chain(futures::stream::pending()).boxed());
                }
                Ok(words.boxed())
            }
        }
    }

    fn began(&self, after: Duration) {
        *self.began.lock().unwrap() = Some(after);
    }
}

/// The answer, how it ended, how long it took, and what was asked.
async fn over(tries: Vec<Try>) -> (String, Option<anyhow::Error>, u64, Vec<(String, bool)>) {
    let line = Arc::new(Line {
        tries: Mutex::new(tries.into()),
        ..Line::default()
    });
    let from = Instant::now();
    let mut words = steady(line.clone(), Patience::on(None));
    let (mut said, mut error) = (String::new(), None);
    while let Some(word) = words.next().await {
        match word {
            Ok(word) => said.push_str(&word),
            Err(e) => error = Some(e),
        }
    }
    let asked = line.asked.lock().unwrap().clone();
    (said, error, from.elapsed().as_secs(), asked)
}

#[tokio::test(start_paused = true)]
async fn on_a_good_line_it_asks_once_and_says_all_of_it() {
    let (said, error, _, asked) = over(vec![Try::Says(
        1,
        &["It is ", "sun", "ny out", "side."],
        false,
    )])
    .await;
    assert_eq!(said, "It is sunny outside.");
    assert!(error.is_none());
    assert_eq!(asked, [(String::new(), false)]);
}

#[tokio::test(start_paused = true)]
async fn a_request_that_hangs_is_asked_again_over_a_new_connection() {
    let (said, error, took, asked) =
        over(vec![Try::Hangs, Try::Says(1, &["Here it is."], false)]).await;
    assert_eq!(said, "Here it is.");
    assert!(error.is_none());
    assert_eq!(took, 5, "four seconds of patience and one for the answer");
    assert!(asked[1].1, "over a new connection");
}

#[tokio::test(start_paused = true)]
async fn a_slow_first_request_still_wins_when_it_begins_first() {
    let (said, _, took, asked) = over(vec![Try::Says(5, &["The first."], false), Try::Hangs]).await;
    assert_eq!((said.as_str(), took, asked.len()), ("The first.", 5, 2));
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_breaks_off_goes_on_where_it_stopped() {
    let (said, error, _, asked) = over(vec![
        Try::Says(1, &["The tank holds two thou"], true),
        Try::Says(1, &[" thousand", " litres."], false),
    ])
    .await;
    assert_eq!(said, "The tank holds two thousand litres.");
    assert!(error.is_none());
    // The half word was never told, so nobody heard it.
    assert_eq!(asked[1], ("The tank holds two ".to_string(), true));
}

#[tokio::test(start_paused = true)]
async fn without_a_signal_it_says_so_within_seconds() {
    let (said, error, took, _) = over(vec![]).await;
    assert!(said.is_empty());
    assert!(error.unwrap().is::<NoLine>());
    assert!((5..=6).contains(&took), "{took}");
}

#[tokio::test(start_paused = true)]
async fn a_line_that_swallows_everything_is_given_up_with_few_requests() {
    let (_, error, took, asked) = over(vec![Try::Hangs, Try::Hangs, Try::Hangs, Try::Hangs]).await;
    assert!(error.unwrap().is::<NoLine>());
    assert_eq!((took, asked.len()), (18, AT_ONCE));
}

#[tokio::test(start_paused = true)]
async fn a_refusal_is_not_the_lines_fault_and_is_not_asked_again() {
    let (_, error, _, asked) = over(vec![Try::Refused]).await;
    assert!(!error.unwrap().is::<NoLine>());
    assert_eq!(asked.len(), 1);
}

#[test]
fn it_waits_longer_on_a_line_that_is_always_slow() {
    let again = |ms| {
        Patience::on(Some(Duration::from_millis(ms)))
            .again
            .as_millis()
    };
    assert_eq!(
        (again(500), again(2_000), again(9_000)),
        (2_500, 4_000, 7_000)
    );
}

/// A line in a bad hour: one request in four is swallowed, one answer in six dies half way, and
/// answers begin after one to six seconds.
struct BadLine {
    seed: u64,
    asked: std::sync::atomic::AtomicU64,
}

impl BadLine {
    /// The same numbers in every run, from 0 to 99.
    fn dice(&self, which: u64) -> u64 {
        let mixed = (self.seed * 31 + which).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        (mixed ^ (mixed >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 32 & 0xFFFF_FFFF
    }
}

#[async_trait]
impl Asks for BadLine {
    async fn ask(&self, _: &str, _: bool) -> Result<Words> {
        let n = self
            .asked
            .fetch_add(3, std::sync::atomic::Ordering::Relaxed);
        if self.dice(n).is_multiple_of(4) {
            std::future::pending::<()>().await;
        }
        tokio::time::sleep(Duration::from_millis(1_000 + self.dice(n + 1) % 5_000)).await;
        let words = futures::stream::iter(["One ", "two ", "three."].map(|w| Ok(w.to_string())));
        if self.dice(n + 2).is_multiple_of(6) {
            return Ok(words.take(2).chain(futures::stream::pending()).boxed());
        }
        Ok(words.boxed())
    }
}

/// How many of 400 questions got a whole answer, and when half and nine in ten of all had begun.
async fn a_bad_hour(asks_again: bool) -> (usize, Duration, Duration) {
    let gave_up = Duration::from_secs(20);
    let (mut whole, mut begins) = (0, Vec::new());
    for seed in 1..=400 {
        let line = Arc::new(BadLine {
            seed,
            asked: std::sync::atomic::AtomicU64::new(0),
        });
        let from = Instant::now();
        let mut words = if asks_again {
            steady(line, Patience::on(None))
        } else {
            match timeout(gave_up, line.ask("", false)).await {
                Ok(words) => words.unwrap(),
                Err(_) => futures::stream::empty().boxed(),
            }
        };
        let (mut began, mut last) = (gave_up, String::new());
        while let Ok(Some(Ok(word))) = timeout(gave_up, words.next()).await {
            began = began.min(from.elapsed());
            last = word;
        }
        whole += usize::from(last == "three.");
        begins.push(began);
    }
    begins.sort();
    (whole, begins[200], begins[360])
}

#[tokio::test(start_paused = true)]
async fn in_a_bad_hour_nearly_every_question_still_gets_its_whole_answer() {
    let (once, once_half, once_most) = a_bad_hour(false).await;
    let (whole, half, most) = a_bad_hour(true).await;
    println!(
        "asked once: {once} of 400 whole, half begin by {once_half:?}, nine in ten {once_most:?}"
    );
    println!("asked again: {whole} of 400 whole, half begin by {half:?}, nine in ten {most:?}");
    assert!(once < 280, "the line is bad: {once}");
    assert!(whole >= 390, "{whole}");
    assert!(most < Duration::from_secs(9), "{most:?}");
}
