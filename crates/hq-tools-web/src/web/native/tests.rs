use super::engines::{Engine, arxiv_terms};
use super::*;
use wiremock::matchers::{method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const DDG_HTML: &str = r#"<html><body>
<div class="result results_links result--ad"><h2 class="result__title"><a class="result__a" href="https://ads.example.com/x">Sponsored</a></h2></div>
<div class="result results_links web-result"><div class="result__body">
  <h2 class="result__title"><a class="result__a" href="https://docs.rs/tokio/latest/tokio/runtime/">tokio::runtime - Rust</a></h2>
  <a class="result__snippet" href="https://docs.rs/tokio/latest/tokio/runtime/">The <b>Tokio</b> runtime. Unlike other <b>Rust</b> programs.</a>
</div></div>
<div class="result results_links web-result"><div class="result__body">
  <h2 class="result__title"><a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Ftokio.rs%2F&amp;rut=abc">Tokio</a></h2>
  <a class="result__snippet" href="x">An asynchronous Rust runtime.</a>
</div></div></body></html>"#;

const BRAVE_HTML: &str = r#"<html><body>
<div class="snippet svelte-x" data-pos="0" data-type="web"><div class="result-content"><a href="https://docs.rs/tokio/latest/tokio/runtime" class="l1"><cite class="snippet-url">docs.rs</cite><div class="title" title="tokio::runtime">tokio::runtime - Rust</div></a><div class="generic-snippet"><div class="content">The Tokio runtime.</div></div></div></div>
<div class="snippet svelte-x" id="discussions"><a href="https://reddit.com/r/rust">not a web result</a></div>
</body></html>"#;

const BING_NEWS_RSS: &str = r#"<?xml version="1.0"?><rss><channel><title>x - BingNews</title>
<item><title>Rust 2026 edition lands</title><link>http://www.bing.com/news/apiclick.aspx?ref=FexRss&amp;aid=&amp;url=https%3a%2f%2fexample.com%2fnews%2frust&amp;c=1</link><description>The edition &amp; its changes.</description><pubDate>Fri, 25 Sep 2026 15:20:00 GMT</pubDate></item>
</channel></rss>"#;

const ARXIV_ATOM: &str = r#"<?xml version='1.0'?><feed xmlns="http://www.w3.org/2005/Atom"><title>arXiv Query</title>
<entry><id>http://arxiv.org/abs/2201.00978v1</id><title>PyramidTNT:
  Improved Transformer</title><link href="https://arxiv.org/abs/2201.00978v1" rel="alternate" type="text/html"/><link href="https://arxiv.org/pdf/2201.00978v1" rel="related" type="application/pdf" title="pdf"/><summary>Transformer networks have achieved great progress.</summary><published>2022-01-04T04:56:57Z</published></entry></feed>"#;

fn hit(url: &str, snippet: &str, engine: &str) -> SearchResult {
    SearchResult {
        title: url.into(),
        url: url.into(),
        snippet: snippet.into(),
        position: 0,
        provider: "native".into(),
        domain: None,
        published: None,
        engines: vec![engine.into()],
        flagged: false,
        excerpt: None,
        unread: None,
    }
}

fn parsed(engine: Engine, body: &str) -> Vec<SearchResult> {
    engine.parse(&Value::String(body.into())).unwrap()
}

#[test]
fn duckduckgo_skips_ads_and_unwraps_redirect_links() {
    let r = parsed(Engine::DuckDuckGo, DDG_HTML);
    let urls: Vec<&str> = r.iter().map(|h| h.url.as_str()).collect();
    assert_eq!(
        urls,
        [
            "https://docs.rs/tokio/latest/tokio/runtime/",
            "https://tokio.rs/"
        ]
    );
    assert_eq!(
        r[0].snippet,
        "The Tokio runtime. Unlike other Rust programs."
    );
    assert_eq!(r[0].engines, ["duckduckgo"]);
    assert_eq!(r[0].provider, "native");
}

#[test]
fn brave_html_keeps_only_web_results() {
    let r = parsed(Engine::Brave, BRAVE_HTML);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].title, "tokio::runtime - Rust");
    assert_eq!(r[0].snippet, "The Tokio runtime.");
}

#[test]
fn bing_news_extracts_target_url_and_date() {
    let r = parsed(Engine::BingNews, BING_NEWS_RSS);
    assert_eq!(r[0].url, "https://example.com/news/rust");
    assert_eq!(r[0].snippet, "The edition & its changes.");
    assert_eq!(
        r[0].published.as_deref(),
        Some("Fri, 25 Sep 2026 15:20:00 GMT")
    );
}

#[test]
fn arxiv_prefers_the_alternate_link_and_flattens_titles() {
    let r = parsed(Engine::Arxiv, ARXIV_ATOM);
    assert_eq!(r[0].url, "https://arxiv.org/abs/2201.00978v1");
    assert_eq!(r[0].title, "PyramidTNT: Improved Transformer");
    assert_eq!(r[0].published.as_deref(), Some("2022-01-04T04:56:57Z"));
}

#[test]
fn wikipedia_answers_with_the_summary_of_a_standard_article_only() {
    let article = json!({"type": "standard", "title": "Tokio (software)", "titles": {"display": "<span class=\"mw-page-title-main\">Tokio</span> (software)"},
        "extract": "Tokio is a Rust runtime.", "content_urls": {"desktop": {"page": "https://en.wikipedia.org/wiki/Tokio_(software)"}}});
    let r = Engine::Wikipedia.parse(&article).unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(
        (r[0].title.as_str(), r[0].url.as_str()),
        (
            "Tokio (software)",
            "https://en.wikipedia.org/wiki/Tokio_(software)"
        )
    );
    assert_eq!(r[0].snippet, "Tokio is a Rust runtime.");
    for other in [
        json!({"type": "disambiguation", "title": "Tokio"}),
        Value::Null,
        json!({"type": "standard"}),
    ] {
        assert!(
            Engine::Wikipedia.parse(&other).unwrap().is_empty(),
            "{other}"
        );
    }
}

#[test]
fn hacker_news_falls_back_to_the_discussion_link() {
    let body = json!({"hits": [
        {"title": "Ask HN: Rust?", "objectID": "42", "points": 7, "num_comments": 3, "created_at": "2026-01-01T00:00:00Z"},
        {"title": "Linked story", "objectID": "43", "url": "https://example.com/a"}
    ]});
    let r = Engine::HackerNews.parse(&body).unwrap();
    assert_eq!(r[0].url, "https://news.ycombinator.com/item?id=42");
    assert_eq!(r[1].url, "https://example.com/a");
}

#[test]
fn openalex_rebuilds_the_abstract_in_word_order() {
    let body = json!({"results": [{
        "display_name": "Attention", "publication_date": "2017-06-12",
        "primary_location": {"landing_page_url": "https://arxiv.org/abs/1706.03762"},
        "abstract_inverted_index": {"is": [1], "Attention": [0], "all": [3], "you": [4], "need": [5], "what": [2]}
    }]});
    let r = Engine::OpenAlex.parse(&body).unwrap();
    assert_eq!(r[0].snippet, "Attention is what all you need");
    assert_eq!(r[0].url, "https://arxiv.org/abs/1706.03762");
}

#[test]
fn a_challenge_page_is_a_failure_but_an_empty_result_page_is_not() {
    let challenge = Engine::Brave.parse(&Value::String(
        "<html>Please solve this CAPTCHA</html>".into(),
    ));
    let challenge = challenge.unwrap_err();
    assert!(challenge.reason.contains("challenge"));
    assert_eq!(challenge.class, FailureClass::Captcha);
    let empty = Engine::Brave.parse(&Value::String(
        "<html><p>No results found for zzzz</p></html>".into(),
    ));
    assert!(empty.unwrap().is_empty());
}

#[test]
fn merge_ranks_agreement_first_and_dedupes_tracking_variants() {
    let a = vec![
        hit("https://a.com/one?utm_source=x", "short", "duckduckgo"),
        hit("https://b.com/two", "b", "duckduckgo"),
    ];
    let b = vec![
        hit("https://www.b.com/two/", "b with a longer snippet", "bing"),
        hit("https://c.com/three", "c", "bing"),
    ];
    let merged = merge(vec![(1.0, a), (1.0, b)], "");
    let urls: Vec<&str> = merged.iter().map(|r| r.url.as_str()).collect();
    assert_eq!(
        urls,
        [
            "https://b.com/two",
            "https://a.com/one?utm_source=x",
            "https://c.com/three"
        ]
    );
    assert_eq!(merged[0].engines, ["duckduckgo", "bing"]);
    assert_eq!(merged[0].snippet, "b with a longer snippet");
    assert_eq!(
        merged.iter().map(|r| r.position).collect::<Vec<_>>(),
        [1, 2, 3]
    );
}

#[test]
fn urls_that_differ_in_real_parameters_stay_distinct() {
    assert_ne!(
        normalize_url("https://a.com/p?id=1"),
        normalize_url("https://a.com/p?id=2")
    );
    assert_eq!(
        normalize_url("http://www.a.com/p/#top"),
        normalize_url("https://a.com/p")
    );
}

async fn native_server() -> MockServer {
    let server = MockServer::start().await;
    let uri = server.uri();
    HEALTH
        .lock()
        .unwrap()
        .retain(|key, _| !key.starts_with(&uri));
    super::google::forget_token(&uri);
    super::mojeek::forget_cookie(&uri);
    INFLIGHT
        .lock()
        .unwrap()
        .retain(|key, _| !key.ends_with(&uri));
    RESULT_CACHE
        .lock()
        .unwrap()
        .retain(|key, _| !key.ends_with(&uri));
    server
}

async fn mount_general(server: &MockServer, ddg_status: u16) {
    Mock::given(method("POST"))
        .and(path("/html/"))
        .respond_with(ResponseTemplate::new(ddg_status).set_body_string(DDG_HTML))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/search"))
        .and(query_param("source", "web"))
        .respond_with(ResponseTemplate::new(200).set_body_string(BRAVE_HTML))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/search"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(include_str!("fixtures/mojeek-results.html")),
        )
        .mount(server)
        .await;
    mount_wikipedia_missing(server).await;
    mount_google(server, GOOGLE_RESULTS).await;
}

async fn mount_wikipedia_missing(server: &MockServer) {
    Mock::given(method("GET"))
        .and(wiremock::matchers::path_regex(
            "^/api/rest_v1/page/summary/",
        ))
        .respond_with(ResponseTemplate::new(404))
        .mount(server)
        .await;
}

const CSE_SCRIPT: &str = r#"(function(){google.search.cse.element.render({"cx":"x","cse_token":"tok-1:1","cselibVersion":"lib1","exp":["cc","sps"]});})({"cx":"x","cse_token":"tok-1:1","cselibVersion":"lib1","exp":["cc","sps"]});"#;

const GOOGLE_RESULTS: &str = r#"/*O_o*/
_({"results":[
 {"unescapedUrl":"https://docs.rs/tokio/latest/tokio/runtime/","titleNoFormatting":"tokio::runtime - Rust","contentNoFormatting":"The Tokio runtime from Google."},
 {"unescapedUrl":"https://tokio.rs/","titleNoFormatting":"Tokio","contentNoFormatting":"An asynchronous Rust runtime."},
 {"unescapedUrl":"javascript:alert(1)","titleNoFormatting":"bad","contentNoFormatting":""}
]});"#;

async fn mount_google(server: &MockServer, body: &str) {
    Mock::given(method("GET"))
        .and(path("/cse/cse.js"))
        .respond_with(ResponseTemplate::new(200).set_body_string(CSE_SCRIPT))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/cse/element/v1"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body.to_string()))
        .mount(server)
        .await;
}

/// Mock servers are given recycled ports, so a pooled connection to a server a
/// previous test dropped would fail the next test's first request.
fn test_client() -> &'static Client {
    static CLIENT: std::sync::LazyLock<Client> = std::sync::LazyLock::new(|| {
        Client::builder()
            .pool_max_idle_per_host(0)
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap()
    });
    &CLIENT
}

fn env(base: &str) -> NativeEnv<'_> {
    NativeEnv {
        client: test_client(),
        base_override: Some(base),
        straggler_grace: None,
    }
}

async fn run(server: &MockServer, query: &str, opts: &SearchOptions) -> Result<WebSearchResults> {
    let budgets = Budgets {
        total: Duration::from_secs(5),
        searxng: Duration::from_millis(400),
        native_engine: Duration::from_secs(2),
        brave: Duration::from_millis(400),
    };
    run_with(server, query, opts, &budgets).await
}

async fn run_with(
    server: &MockServer,
    query: &str,
    opts: &SearchOptions,
    budgets: &Budgets,
) -> Result<WebSearchResults> {
    let base = server.uri();
    search_chain(query, opts, None, None, Some(&env(&base)), budgets).await
}

/// Budgets a loaded CI runner cannot miss: an engine that overruns makes the answer degraded,
/// and a degraded answer is never cached, which a cache test would read as a failure.
fn patient_budgets() -> Budgets {
    Budgets {
        total: Duration::from_secs(30),
        searxng: Duration::from_millis(400),
        native_engine: Duration::from_secs(20),
        brave: Duration::from_millis(400),
    }
}

#[tokio::test]
async fn pool_merges_engines_and_reports_each_attempt() {
    let server = native_server().await;
    mount_general(&server, 200).await;
    let r = run(&server, "tokio runtime", &SearchOptions::default())
        .await
        .unwrap();
    assert_eq!(r.backend.as_deref(), Some("native"));
    assert_eq!(
        r.results[0].url,
        "https://docs.rs/tokio/latest/tokio/runtime/"
    );
    assert_eq!(r.results[0].engines, ["google cse", "duckduckgo", "brave"]);
    let ok: Vec<&str> = r
        .attempts
        .iter()
        .filter(|a| a.outcome.starts_with("ok"))
        .map(|a| a.provider.as_str())
        .collect();
    assert_eq!(
        ok,
        ["google cse", "duckduckgo", "brave", "mojeek", "wikipedia"],
        "{:?}",
        r.attempts
    );
}

#[tokio::test]
async fn one_failing_engine_does_not_stop_the_others() {
    let server = native_server().await;
    mount_general(&server, 500).await;
    let r = run(&server, "failing engine query", &SearchOptions::default())
        .await
        .unwrap();
    assert_eq!(r.backend.as_deref(), Some("native"));
    assert!(
        r.attempts
            .iter()
            .any(|a| a.provider == "duckduckgo" && a.outcome.contains("500")),
        "{:?}",
        r.attempts
    );
    assert!(!r.results.is_empty());
}

#[tokio::test]
async fn second_identical_search_is_served_from_cache() {
    let server = native_server().await;
    mount_general(&server, 200).await;
    run(&server, "cached query", &SearchOptions::default())
        .await
        .unwrap();
    let before = server.received_requests().await.unwrap().len();
    let again = run(&server, "cached query", &SearchOptions::default())
        .await
        .unwrap();
    assert_eq!(server.received_requests().await.unwrap().len(), before);
    assert!(
        again.attempts[0].outcome.contains("cached"),
        "{:?}",
        again.attempts
    );
}

#[tokio::test]
async fn all_engines_failing_reports_every_reason() {
    let server = native_server().await;
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let err = run(&server, "everything down", &SearchOptions::default())
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("All web search backends failed"), "{err}");
    assert!(
        err.contains("duckduckgo") && err.contains("wikipedia"),
        "{err}"
    );
}

#[tokio::test]
async fn science_category_queries_arxiv_and_openalex() {
    let server = native_server().await;
    Mock::given(method("GET"))
        .and(path("/api/query"))
        .and(query_param(
            "search_query",
            "all:attention AND all:you AND all:need",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_string(ARXIV_ATOM))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/works"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"results": []})))
        .mount(&server)
        .await;
    let opts = SearchOptions {
        category: Some(Category::Science),
        ..SearchOptions::default()
    };
    let r = run(&server, "attention is all you need", &opts)
        .await
        .unwrap();
    assert_eq!(r.results[0].url, "https://arxiv.org/abs/2201.00978v1");
}

#[tokio::test]
async fn later_pages_skip_engines_that_cannot_page() {
    let server = native_server().await;
    mount_general(&server, 200).await;
    let opts = SearchOptions {
        page: 2,
        ..SearchOptions::default()
    };
    let r = run(&server, "paged query", &opts).await.unwrap();
    assert!(
        r.attempts
            .iter()
            .any(|a| a.provider == "duckduckgo" && a.outcome.contains("page 1 only")),
        "{:?}",
        r.attempts
    );
    assert_eq!(r.page, 2);
}

#[tokio::test]
async fn empty_pool_falls_through_to_brave() {
    let server = native_server().await;
    Mock::given(wiremock::matchers::any())
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    let brave = fresh_server_for_brave().await;
    let endpoint = format!("{}/res/v1/web/search", brave.uri());
    let base = server.uri();
    let budgets = Budgets {
        total: Duration::from_secs(5),
        searxng: Duration::from_millis(400),
        native_engine: Duration::from_secs(2),
        brave: Duration::from_secs(2),
    };
    let r = search_chain(
        "brave fallback",
        &SearchOptions::default(),
        None,
        Some((&endpoint, "k")),
        Some(&env(&base)),
        &budgets,
    )
    .await
    .unwrap();
    assert_eq!(r.backend.as_deref(), Some("brave"));
}

async fn fresh_server_for_brave() -> MockServer {
    let brave = MockServer::start().await;
    HEALTH
        .lock()
        .unwrap()
        .retain(|key, _| !key.starts_with(&brave.uri()));
    Mock::given(method("GET"))
        .and(path("/res/v1/web/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "type": "search",
            "web": {"results": [{"title": "t", "url": "https://example.com/", "description": "d"}]},
            "query": {"more_results_available": false}
        })))
        .mount(&brave)
        .await;
    brave
}

/// Diagnostic and weekly canary against the real engines:
/// `cargo test -p hq-tools live_native -- --ignored --nocapture`. Every engine
/// in `required` must have answered, so one broken parser cannot hide behind
/// the others. The scraped web engines (Brave, DuckDuckGo) are rotated out by
/// IP reputation: both were blocked from a GitHub runner on two runs, so a
/// runner cannot validate them. They are only reported (`warn`) when neither
/// answers, and their parsers rest on fixtures saved from real responses.
#[tokio::test]
#[ignore = "needs the network and live engines"]
async fn live_native_pool_answers_each_category() {
    type Case = (
        &'static str,
        Option<Category>,
        &'static [&'static str],
        &'static [&'static str],
    );
    let cases: [Case; 5] = [
        // Google, Brave and DuckDuckGo are rotated out by IP reputation; see above.
        (
            "tokio runtime",
            None,
            &[],
            &["google cse", "brave", "duckduckgo", "mojeek"],
        ),
        (
            "rust language",
            Some(Category::News),
            &["bing news", "hacker news"],
            &[],
        ),
        (
            "attention is all you need",
            Some(Category::Science),
            &["arxiv", "openalex", "crossref", "europe pmc"],
            &[],
        ),
        (
            "red panda",
            Some(Category::Images),
            &["wikimedia commons", "openverse"],
            &["google cse images"],
        ),
        (
            "nginx websocket proxy",
            Some(Category::Code),
            &[
                "github",
                "stack overflow",
                "askubuntu",
                "superuser",
                "mdn",
                "crates.io",
                "npm",
            ],
            &[],
        ),
    ];
    let mut broken = Vec::new();
    for (query, category, required, any_of) in cases {
        let opts = SearchOptions {
            category,
            max_results: 8,
            ..SearchOptions::default()
        };
        // The diagnostic env waits for every engine, so a slow one is still checked.
        let deadline = Instant::now() + Duration::from_secs(20);
        let (r, _) = search_pool(
            query,
            &opts,
            &NativeEnv::diagnostic(),
            deadline,
            NATIVE_ENGINE_TIMEOUT,
        )
        .await;
        println!("{query} [{category:?}]");
        for a in &r.attempts {
            println!("  {}: {}", a.provider, a.outcome);
        }
        for h in r.page.iter().flat_map(|p| &p.results) {
            println!("  {}. {} <{}> {:?}", h.position, h.title, h.url, h.engines);
        }
        let answered = |engine: &str| {
            r.attempts.iter().any(|a| {
                a.provider == engine
                    && a.outcome.starts_with("ok")
                    && !a.outcome.starts_with("ok, 0 ")
            })
        };
        broken.extend(
            required
                .iter()
                .filter(|e| !answered(e))
                .map(|e| format!("{e} ({query})")),
        );
        if !any_of.is_empty() && !any_of.iter().any(|e| answered(e)) {
            println!("warn: none of {any_of:?} answered for {query:?} from this network");
        }
    }
    assert!(broken.is_empty(), "engines that did not answer: {broken:?}");
}

#[test]
fn arxiv_terms_drop_stop_words_and_query_syntax() {
    assert_eq!(
        arxiv_terms("attention is all you need"),
        ["attention", "you", "need"]
    );
    assert_eq!(
        arxiv_terms("cat:cs.LG (graph) \"nets\""),
        ["catcsLG", "graph", "nets"]
    );
    assert_eq!(
        arxiv_terms("the of"),
        ["the", "of"],
        "all stop words keeps the query"
    );
}

#[test]
fn arxiv_error_feed_is_not_a_result() {
    let feed = r#"<feed><entry><id>http://arxiv.org/api/errors#incorrect_id_format</id><title>Error</title><summary>bad</summary></entry></feed>"#;
    assert!(parsed(Engine::Arxiv, feed).is_empty());
}

#[test]
fn news_freshness_is_reported_as_partly_unsupported_and_general_is_not() {
    let news = SearchOptions {
        category: Some(Category::News),
        freshness: Some(Freshness::Week),
        ..SearchOptions::default()
    };
    assert!(native_unsupported(&news)[0].contains("Bing News ignores it"));
    let general = SearchOptions {
        freshness: Some(Freshness::Year),
        ..SearchOptions::default()
    };
    assert!(native_unsupported(&general).is_empty());
}

async fn mount_only_wikipedia(server: &MockServer) {
    Mock::given(method("GET"))
        .and(wiremock::matchers::path_regex(
            "^/api/rest_v1/page/summary/",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "type": "standard", "title": "Rust", "extract": "a language",
            "content_urls": {"desktop": {"page": "https://en.wikipedia.org/wiki/Rust"}}
        })))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/html/"))
        .respond_with(ResponseTemplate::new(503))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/search"))
        .respond_with(ResponseTemplate::new(503))
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_pool_with_only_wikipedia_answering_yields_to_the_brave_api() {
    let server = native_server().await;
    mount_only_wikipedia(&server).await;
    let brave = fresh_server_for_brave().await;
    let endpoint = format!("{}/res/v1/web/search", brave.uri());
    let base = server.uri();
    let budgets = Budgets {
        total: Duration::from_secs(5),
        searxng: Duration::from_millis(400),
        native_engine: Duration::from_secs(2),
        brave: Duration::from_secs(2),
    };
    let r = search_chain(
        "degraded pool",
        &SearchOptions::default(),
        None,
        Some((&endpoint, "k")),
        Some(&env(&base)),
        &budgets,
    )
    .await
    .unwrap();
    assert_eq!(r.backend.as_deref(), Some("brave"));
}

#[tokio::test]
async fn a_degraded_pool_is_still_returned_when_nothing_else_is_configured_and_is_not_cached() {
    let server = native_server().await;
    mount_only_wikipedia(&server).await;
    let r = run(&server, "wikipedia only", &SearchOptions::default())
        .await
        .unwrap();
    assert_eq!(r.backend.as_deref(), Some("native"));
    assert_eq!(r.results[0].engines, ["wikipedia"]);
    let key = cache_key(
        "wikipedia only",
        &SearchOptions::default(),
        Some(&server.uri()),
    );
    assert!(
        cached_page(&key).is_none(),
        "a degraded answer must not be cached"
    );
}

#[tokio::test]
async fn an_empty_searxng_answer_falls_through_to_the_pool() {
    let server = native_server().await;
    mount_general(&server, 200).await;
    let sx = native_server().await;
    Mock::given(method("GET"))
        .and(path("/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"results": []})))
        .mount(&sx)
        .await;
    let budgets = Budgets {
        total: Duration::from_secs(5),
        searxng: Duration::from_secs(2),
        native_engine: Duration::from_secs(2),
        brave: Duration::from_millis(400),
    };
    let base = server.uri();
    let r = search_chain(
        "searxng empty",
        &SearchOptions::default(),
        Some(&sx.uri()),
        None,
        Some(&env(&base)),
        &budgets,
    )
    .await
    .unwrap();
    assert_eq!(r.backend.as_deref(), Some("native"));
    assert_eq!(r.attempts[0].provider, "searxng");
}

#[test]
fn the_result_cache_never_exceeds_its_cap() {
    let page = Page {
        results: vec![hit("https://a.com/", "s", "brave")],
        next_page: None,
    };
    for i in 0..(CACHE_MAX_ENTRIES + 50) {
        store_page(format!("cap-test-{i}"), &page, Duration::from_secs(600));
    }
    assert!(RESULT_CACHE.lock().unwrap().len() <= CACHE_MAX_ENTRIES);
}

#[test]
fn commons_results_lead_with_the_direct_image_url_and_carry_license_and_author() {
    let body = json!({"query": {"pages": {
        "2": {"index": 2, "title": "File:Second.jpg", "imageinfo": [{"mime": "image/jpeg", "url": "https://upload.example/2.jpg", "descriptionurl": "https://commons.example/File:Second.jpg", "width": 10, "height": 20, "extmetadata": {}}]},
        "1": {"index": 1, "title": "File:Red Panda.jpg", "imageinfo": [{"mime": "image/jpeg", "url": "https://upload.example/1.jpg", "descriptionurl": "https://commons.example/File:Red_Panda.jpg", "width": 3900, "height": 2583,
              "extmetadata": {"LicenseShortName": {"value": "CC0"}, "Artist": {"value": "<a href=\"x\">Jane Doe</a>"}, "ImageDescription": {"value": "A <b>red panda</b> in a tree"}}}]}
    }}});
    let r = Engine::CommonsImages.parse(&body).unwrap();
    assert_eq!(r[0].title, "Red Panda.jpg");
    assert_eq!(r[0].url, "https://commons.example/File:Red_Panda.jpg");
    assert_eq!(
        r[0].snippet,
        "Image: https://upload.example/1.jpg | 3900x2583 | CC0 | Jane Doe. A red panda in a tree"
    );
    assert_eq!(
        r[1].title, "Second.jpg",
        "ordered by the API's search index"
    );
    assert!(
        Engine::CommonsImages
            .parse(&json!({"batchcomplete": ""}))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn commons_skips_video_and_documents_and_non_web_urls() {
    let page = |index: u64, title: &str, mime: &str, url: &str| json!({"index": index, "title": title, "imageinfo": [{"mime": mime, "url": url, "descriptionurl": "https://commons.example/x", "width": 1, "height": 1, "extmetadata": {}}]});
    let body = json!({"query": {"pages": {
        "1": page(1, "File:clip.webm", "video/webm", "https://upload.example/clip.webm"),
        "2": page(2, "File:doc.pdf", "application/pdf", "https://upload.example/doc.pdf"),
        "3": page(3, "File:evil.jpg", "image/jpeg", "javascript:alert(1)"),
        "4": page(4, "File:ok.jpg", "image/jpeg", "https://upload.example/ok.jpg"),
    }}});
    let r = Engine::CommonsImages.parse(&body).unwrap();
    assert_eq!(
        r.iter().map(|h| h.title.as_str()).collect::<Vec<_>>(),
        ["ok.jpg"]
    );
}

#[test]
fn openverse_formats_licenses_and_falls_back_to_the_image_url() {
    let body = json!({"results": [
        {"title": "Red Panda", "url": "https://img.example/a.jpg", "foreign_landing_url": "https://flickr.example/a", "license": "by-nd", "license_version": "2.0", "creator": "Chester Zoo", "width": 1024, "height": 685},
        {"url": "https://img.example/b.jpg"}
    ]});
    let r = Engine::Openverse.parse(&body).unwrap();
    assert_eq!(
        r[0].snippet,
        "Image: https://img.example/a.jpg | 1024x685 | CC BY-ND 2.0 | Chester Zoo"
    );
    assert_eq!(r[1].url, "https://img.example/b.jpg");
}

#[test]
fn openverse_labels_public_domain_licenses_without_a_cc_prefix_and_drops_non_web_urls() {
    let body = json!({"results": [
        {"title": "A", "url": "https://img.example/a.jpg", "license": "cc0", "license_version": "1.0"},
        {"title": "B", "url": "data:image/png;base64,AAAA"},
        {"title": "C", "url": "ftp://img.example/c.jpg"}
    ]});
    let r = Engine::Openverse.parse(&body).unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].snippet, "Image: https://img.example/a.jpg | CC0");
}

#[test]
fn github_and_stack_overflow_results_summarise_stars_and_votes() {
    let gh = json!({"items": [{"full_name": "tokio-rs/tokio", "html_url": "https://github.com/tokio-rs/tokio", "description": "A runtime", "language": "Rust", "stargazers_count": 33351, "pushed_at": "2026-10-04T14:24:49Z"}]});
    let r = Engine::GitHub.parse(&gh).unwrap();
    assert_eq!(r[0].snippet, "A runtime (Rust, 33351 stars)");
    assert_eq!(r[0].published.as_deref(), Some("2026-10-04T14:24:49Z"));

    let so = json!({"items": [{"title": "Can&#39;t nest runtimes", "link": "https://stackoverflow.com/q/1", "score": 32, "is_answered": true, "answer_count": 2, "tags": ["rust", "rust-tokio"], "creation_date": 1592920926}]});
    let r = Engine::StackOverflow.parse(&so).unwrap();
    assert_eq!(r[0].title, "Can't nest runtimes");
    assert_eq!(
        r[0].snippet,
        "32 votes, 2 answers (answered); tags: rust, rust-tokio"
    );
    assert!(r[0].published.as_deref().unwrap().starts_with("2020-06-23"));
}

#[test]
fn package_registries_name_the_registry_and_rank_below_the_main_code_engines() {
    let crates = json!({"crates": [{"name": "tokio", "description": "An event-driven\n platform", "max_version": "1.53.2", "downloads": 1035898722u64, "updated_at": "2026-10-03T11:18:32Z"}]});
    let r = Engine::Crates.parse(&crates).unwrap();
    assert_eq!(
        (r[0].title.as_str(), r[0].url.as_str()),
        ("tokio (crates.io)", "https://crates.io/crates/tokio")
    );
    assert_eq!(
        r[0].snippet,
        "An event-driven platform (v1.53.2, 1035898722 downloads)"
    );

    let npm = json!({"objects": [{"package": {"name": "tokio", "description": "Scraping", "version": "0.1.2", "date": "2018-05-14T01:00:06Z", "links": {"npm": "https://www.npmjs.com/package/tokio"}}}]});
    assert_eq!(Engine::Npm.parse(&npm).unwrap()[0].title, "tokio (npm)");
    assert!(
        Engine::Crates.weight() < Engine::GitHub.weight()
            && Engine::Npm.weight() < Engine::StackOverflow.weight()
    );
}

#[tokio::test]
async fn code_category_queries_each_code_engine_without_site_operators() {
    let server = native_server().await;
    Mock::given(method("GET")).and(path("/search/repositories")).and(query_param("q", "tokio runtime"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": [{"full_name": "tokio-rs/tokio", "html_url": "https://github.com/tokio-rs/tokio", "description": "rt", "stargazers_count": 1}]})))
        .mount(&server).await;
    Mock::given(method("GET"))
        .and(path("/2.3/search/advanced"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": []})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/crates"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"crates": []})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/-/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"objects": []})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"documents": []})))
        .mount(&server)
        .await;
    let opts = SearchOptions {
        category: Some(Category::Code),
        include_domains: vec!["github.com".into()],
        ..SearchOptions::default()
    };
    let r = run(&server, "tokio runtime", &opts).await.unwrap();
    assert_eq!(r.results[0].url, "https://github.com/tokio-rs/tokio");
    assert_eq!(r.attempts.len(), 7, "{:?}", r.attempts);
    assert!(
        r.attempts.iter().all(|a| a.outcome.starts_with("ok")),
        "{:?}",
        r.attempts
    );
    let sites: std::collections::BTreeSet<String> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/2.3/search/advanced")
        .filter_map(|r| {
            r.url
                .query_pairs()
                .find(|(k, _)| k == "site")
                .map(|(_, v)| v.into_owned())
        })
        .collect();
    assert_eq!(
        sites.into_iter().collect::<Vec<_>>(),
        ["askubuntu", "stackoverflow", "superuser"]
    );
}

#[tokio::test]
async fn code_engines_get_their_paging_and_freshness_parameters() {
    let server = native_server().await;
    Mock::given(wiremock::matchers::any())
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"items": [], "crates": [], "objects": []})),
        )
        .mount(&server)
        .await;
    let opts = SearchOptions {
        category: Some(Category::Code),
        page: 3,
        max_results: 10,
        freshness: Some(Freshness::Week),
        ..SearchOptions::default()
    };
    run(&server, "paging params", &opts).await.unwrap();
    let urls: Vec<String> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| r.url.to_string())
        .collect();
    let find = |needle: &str| {
        urls.iter()
            .find(|u| u.contains(needle))
            .unwrap_or_else(|| panic!("no {needle} request in {urls:?}"))
            .clone()
    };
    let gh = find("/search/repositories");
    assert!(
        gh.contains("page=3") && gh.contains("per_page=10") && gh.contains("pushed%3A%3E"),
        "{gh}"
    );
    // The three Stack Exchange sites are asked at once and arrive in any order, so pick the one
    // this test is about instead of the first to show up.
    let so = urls
        .iter()
        .find(|u| u.contains("/2.3/search/advanced") && u.contains("site=stackoverflow"))
        .unwrap_or_else(|| panic!("no stackoverflow request in {urls:?}"));
    assert!(so.contains("page=3") && so.contains("fromdate="), "{so}");
    assert!(find("/-/v1/search").contains("from=20"));
    assert!(find("/api/v1/crates").contains("page=3"));
}

#[tokio::test]
async fn a_github_quota_403_and_a_stack_exchange_throttle_400_are_rate_limits() {
    let server = native_server().await;
    Mock::given(method("GET"))
        .and(path("/search/repositories"))
        .respond_with(ResponseTemplate::new(403).insert_header("x-ratelimit-remaining", "0"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/2.3/search/advanced"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_json(json!({"error_id": 502, "error_name": "throttle_violation"})),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/crates"))
        .respond_with(ResponseTemplate::new(403))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/-/v1/search"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"objects": []})))
        .mount(&server)
        .await;
    let opts = SearchOptions {
        category: Some(Category::Code),
        ..SearchOptions::default()
    };
    let err = run(&server, "rate limited engines", &opts)
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("github: rate limited"), "{err}");
    assert!(err.contains("stack overflow: rate limited"), "{err}");
    assert!(
        err.contains("crates.io: invalid credentials or access denied"),
        "a plain 403 stays an access error: {err}"
    );
}

#[test]
fn the_new_categories_parse_and_brave_reports_them_unsupported() {
    for (word, cat) in [("images", Category::Images), ("code", Category::Code)] {
        let opts = SearchOptions::from_args(&json!({"category": word})).unwrap();
        assert_eq!(opts.category, Some(cat));
        assert_eq!(
            brave_unsupported(&opts),
            [format!("category={word} (Brave supports general and news)")]
        );
    }
}

/// Quality benchmark against a SearxNG baseline. `HQ_SEARCH_BASELINE` points at
/// a JSON object of `{query: {results: [{url, ...}]}}` captured from a SearxNG
/// `format=json` instance, best-first. It prints per-query and mean overlap
/// with that baseline's top results, and the share of queries that failed or
/// came back empty. `HQ_SEARCH_BENCH_PAUSE_MS` sets the gap between queries
/// (default 1500) and `HQ_SEARCH_BENCH_ALL=1` also runs queries the baseline
/// has no results for, so the failure rate covers every query:
/// `HQ_SEARCH_BASELINE=baseline.json cargo test -p hq-tools benchmark_against_searxng -- --ignored --nocapture`.
#[tokio::test]
#[ignore = "needs the network and HQ_SEARCH_BASELINE"]
async fn benchmark_against_searxng() {
    const TOP: usize = 10;
    const MIN_BASELINE_RESULTS: usize = 8;
    let Ok(file) = std::env::var("HQ_SEARCH_BASELINE") else {
        panic!("set HQ_SEARCH_BASELINE to a SearxNG JSON baseline");
    };
    let pause = Duration::from_millis(
        std::env::var("HQ_SEARCH_BENCH_PAUSE_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1500),
    );
    let run_all = std::env::var("HQ_SEARCH_BENCH_ALL").is_ok_and(|v| v == "1");
    let baseline: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let (mut sum_overlap, mut sum_top3, mut sum_rr, mut scored) = (0.0, 0.0, 0.0, 0usize);
    let (mut asked, mut errored, mut empty) = (0usize, 0usize, 0usize);
    for (query, entry) in baseline.as_object().unwrap() {
        let wanted: Vec<String> = entry["results"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r["url"].as_str().map(normalize_url))
            .collect();
        let comparable = wanted.len() >= MIN_BASELINE_RESULTS;
        if !comparable && !run_all {
            println!("skip  {query:<48} baseline has {} results", wanted.len());
            continue;
        }
        let opts = SearchOptions {
            max_results: TOP,
            ..SearchOptions::default()
        };
        let started = Instant::now();
        let got = web_search(query, &opts, None, None, true).await;
        let took = started.elapsed();
        asked += 1;
        let got = match got {
            Ok(got) => got,
            Err(e) => {
                errored += 1;
                println!("FAIL  {query:<48} {e}");
                tokio::time::sleep(pause).await;
                continue;
            }
        };
        let have: Vec<String> = got.results.iter().map(|r| normalize_url(&r.url)).collect();
        if have.is_empty() {
            empty += 1;
        }
        let engines: std::collections::BTreeSet<&str> = got
            .results
            .iter()
            .flat_map(|r| r.engines.iter().map(String::as_str))
            .collect();
        if comparable {
            let top: Vec<&String> = wanted.iter().take(TOP).collect();
            let overlap = top.iter().filter(|u| have.contains(u)).count() as f64 / top.len() as f64;
            let top3 = wanted.iter().take(3).filter(|u| have.contains(u)).count() as f64 / 3.0;
            let rr = have
                .iter()
                .position(|u| *u == wanted[0])
                .map_or(0.0, |p| 1.0 / (p as f64 + 1.0));
            println!(
                "{overlap:>4.2} {top3:>4.2} {rr:>4.2}  {query:<48} {:>2} results {:>4}ms {engines:?}",
                have.len(),
                took.as_millis()
            );
            sum_overlap += overlap;
            sum_top3 += top3;
            sum_rr += rr;
            scored += 1;
        } else {
            println!(
                "----------  {query:<48} {:>2} results {:>4}ms {engines:?}",
                have.len(),
                took.as_millis()
            );
        }
        tokio::time::sleep(pause).await;
    }
    let n = scored.max(1) as f64;
    let failed = errored + empty;
    println!(
        "\nqueries asked {asked}: answered {} , errored {errored}, empty {empty}, failure rate {:.1}%\nscored against baseline {scored}: mean overlap@{TOP} {:.3}, top3 recall {:.3}, reciprocal rank of baseline #1 {:.3}",
        asked - failed,
        100.0 * failed as f64 / asked.max(1) as f64,
        sum_overlap / n,
        sum_top3 / n,
        sum_rr / n
    );
}

#[test]
fn searxng_scoring_weights_agreement_and_top_positions() {
    // Positions are 1-based per engine. Engine A: x, y, z. Engine B: y, w.
    let a = vec![
        hit("https://x.com/", "", "a"),
        hit("https://y.com/", "", "a"),
        hit("https://z.com/", "", "a"),
    ];
    let b = vec![
        hit("https://y.com/", "", "b"),
        hit("https://w.com/", "", "b"),
    ];
    let merged = merge(vec![(1.0, a), (1.0, b)], "");
    // y: 1.0 * 2 positions * (1/2 + 1/1) = 3.0; x: 1.0; w: 0.5; z: 1/3.
    let urls: Vec<&str> = merged.iter().map(|r| r.url.as_str()).collect();
    assert_eq!(
        urls,
        [
            "https://y.com/",
            "https://x.com/",
            "https://w.com/",
            "https://z.com/"
        ]
    );
}

#[test]
fn engine_weights_multiply_and_count_once_per_engine() {
    let a = vec![hit("https://same.com/", "", "a")];
    let b = vec![
        hit("https://same.com/", "", "b"),
        hit("https://only-b.com/", "", "b"),
    ];
    let merged = merge(vec![(0.5, a), (0.5, b)], "");
    // same: 0.5 * 0.5 * 2 * (1 + 1) = 1.0; only-b: 0.5 * 1 * (1/2) = 0.25.
    assert_eq!(merged[0].url, "https://same.com/");
    assert_eq!(merged[1].url, "https://only-b.com/");
}

#[test]
fn a_duplicate_upgrades_http_and_keeps_the_longer_title() {
    let mut first = hit("http://a.com/p", "s", "a");
    first.title = "Short".into();
    let mut second = hit("https://a.com/p", "s", "b");
    second.title = "A much longer title".into();
    let merged = merge(vec![(1.0, vec![first]), (1.0, vec![second])], "");
    assert_eq!(
        (merged[0].url.as_str(), merged[0].title.as_str()),
        ("https://a.com/p", "A much longer title")
    );
}

#[test]
fn results_are_cleaned_like_searxng_before_merging() {
    use super::engines::result;
    let long_title = "word ".repeat(80);
    let r = result(
        "  Spaced \n title  ".to_string(),
        "https://a.com/".into(),
        "  Spaced \t content ".into(),
    );
    assert_eq!(
        (r.title.as_str(), r.snippet.as_str()),
        ("Spaced title", "Spaced content")
    );
    let r = result(long_title, "https://a.com/".into(), "word ".repeat(400));
    assert!(
        r.title.ends_with(" …") && r.title.chars().count() <= 203,
        "{}",
        r.title
    );
    assert!(r.snippet.ends_with(" …") && r.snippet.chars().count() <= 1203);
    assert_eq!(
        result("Same".into(), "https://a.com/".into(), "Same".into()).snippet,
        "",
        "content that only repeats the title is dropped"
    );
}

#[test]
fn accept_language_follows_the_searxng_format() {
    use super::engines::accept_language;
    let opts = |l: Option<&str>, c: Option<&str>| SearchOptions {
        language: l.map(Into::into),
        country: c.map(Into::into),
        ..SearchOptions::default()
    };
    assert_eq!(accept_language(&opts(None, None)), "en-US,en;q=0.9");
    assert_eq!(
        accept_language(&opts(Some("de"), Some("AT"))),
        "de,de-AT;q=0.7,en;q=0.3"
    );
    assert_eq!(
        accept_language(&opts(Some("fr"), None)),
        "fr,fr-fr;q=0.7,en;q=0.3"
    );
}

#[tokio::test]
async fn google_cse_sends_the_token_cookie_referer_and_paging_it_needs() {
    let server = native_server().await;
    mount_general(&server, 200).await;
    let opts = SearchOptions {
        page: 2,
        freshness: Some(Freshness::Week),
        language: Some("en".into()),
        country: Some("US".into()),
        ..SearchOptions::default()
    };
    run(&server, "tokio runtime", &opts).await.unwrap();
    let reqs = server.received_requests().await.unwrap();
    let script = reqs
        .iter()
        .find(|r| r.url.path() == "/cse/cse.js")
        .expect("token fetched");
    assert!(
        script
            .url
            .query()
            .unwrap()
            .contains("cx=partner-pub-8993703457585266")
    );
    let search = reqs
        .iter()
        .find(|r| r.url.path() == "/cse/element/v1")
        .expect("search sent");
    let q = search.url.query().unwrap();
    for needed in [
        "rsz=filtered_cse",
        "num=20",
        "cse_tok=tok-1%3A1",
        "cselibv=lib1",
        "exp=cc%2Csps",
        "callback=_",
        "searchtype=&",
        "start=20",
        "gl=US",
        "sort=date%3Ar%3A",
    ] {
        assert!(q.contains(needed), "missing {needed} in {q}");
    }
    assert_eq!(
        search.headers.get("referer").unwrap(),
        "https://cse.google.com/"
    );
    assert_eq!(search.headers.get("cookie").unwrap(), "CONSENT=YES+");
    assert_eq!(
        search.headers.get("accept-language").unwrap(),
        "en,en-US;q=0.7,en;q=0.3"
    );
}

#[tokio::test]
async fn the_cse_token_is_fetched_once_and_reused() {
    let server = native_server().await;
    mount_general(&server, 200).await;
    run(&server, "first query", &SearchOptions::default())
        .await
        .unwrap();
    run(&server, "second query", &SearchOptions::default())
        .await
        .unwrap();
    let reqs = server.received_requests().await.unwrap();
    assert_eq!(
        reqs.iter()
            .filter(|r| r.url.path() == "/cse/cse.js")
            .count(),
        1
    );
    assert_eq!(
        reqs.iter()
            .filter(|r| r.url.path() == "/cse/element/v1")
            .count(),
        2
    );
}

#[tokio::test]
async fn a_cse_429_in_the_body_is_a_rate_limit_and_drops_the_token() {
    let server = native_server().await;
    mount_general(&server, 200).await;
    Mock::given(method("GET")).and(path("/cse/element/v1")).respond_with(ResponseTemplate::new(200).set_body_string(
        r#"_({"error":{"code":429,"message":"Our systems have detected unusual traffic from your network."}});"#))
        .with_priority(1).mount(&server).await;
    let r = run(&server, "throttled query", &SearchOptions::default())
        .await
        .unwrap();
    let google = r
        .attempts
        .iter()
        .find(|a| a.provider == "google cse")
        .unwrap();
    assert!(google.outcome.contains("unusual traffic"), "{google:?}");
    assert!(!r.results.is_empty(), "the other engines still answer");
    let again = run(&server, "throttled query two", &SearchOptions::default())
        .await
        .unwrap();
    assert!(
        again
            .attempts
            .iter()
            .find(|a| a.provider == "google cse")
            .unwrap()
            .outcome
            .contains("cooling down")
    );
}

#[test]
fn google_cse_images_carry_the_direct_image_and_its_page() {
    let body = json!({"results": [{"unescapedUrl": "https://img.example/a.jpg", "originalContextUrl": "https://site.example/page", "titleNoFormatting": "A panda", "contentNoFormatting": "red panda", "width": "800", "height": "600", "fileFormat": "image/jpeg"}]});
    let r = Engine::GoogleCseImages.parse(&body).unwrap();
    assert_eq!(r[0].url, "https://site.example/page");
    assert_eq!(
        r[0].snippet,
        "Image: https://img.example/a.jpg | 800x600 | jpeg. red panda"
    );
}

#[test]
fn google_cse_results_skip_non_web_urls() {
    let r = Engine::GoogleCse.parse(&serde_json::from_str(r#"{"results":[{"unescapedUrl":"javascript:x","titleNoFormatting":"x"},{"unescapedUrl":"https://a.com/","titleNoFormatting":"A","contentNoFormatting":"c"}]}"#).unwrap()).unwrap();
    assert_eq!(r.len(), 1);
}

#[test]
fn wikipedia_titles_follow_searxng_casing() {
    use super::engines::wikipedia_title;
    assert_eq!(wikipedia_title("alan turing"), "Alan Turing");
    assert_eq!(
        wikipedia_title("iPhone"),
        "iPhone",
        "a query with capitals is kept as typed"
    );
    assert_eq!(
        wikipedia_title("rust (programming language)"),
        "Rust (Programming Language)"
    );
}

#[tokio::test]
async fn duckduckgo_sends_the_browser_form_headers_and_brave_its_preference_cookies() {
    let server = native_server().await;
    mount_general(&server, 200).await;
    run(&server, "header check", &SearchOptions::default())
        .await
        .unwrap();
    let reqs = server.received_requests().await.unwrap();
    let ddg = reqs.iter().find(|r| r.url.path() == "/html/").unwrap();
    assert_eq!(ddg.headers.get("sec-fetch-mode").unwrap(), "navigate");
    assert_eq!(ddg.headers.get("sec-fetch-site").unwrap(), "same-origin");
    assert_eq!(
        ddg.headers.get("referer").unwrap(),
        "https://html.duckduckgo.com/"
    );
    let brave = reqs.iter().find(|r| r.url.path() == "/search").unwrap();
    assert_eq!(
        brave.headers.get("cookie").unwrap(),
        "safesearch=off; useLocation=0; summarizer=0; country=all; ui_lang=en-us"
    );
}

#[tokio::test]
async fn google_cse_only_serves_five_pages() {
    let server = native_server().await;
    mount_general(&server, 200).await;
    let opts = SearchOptions {
        page: 6,
        ..SearchOptions::default()
    };
    let r = run(&server, "deep page", &opts).await.unwrap();
    let google = r
        .attempts
        .iter()
        .find(|a| a.provider == "google cse")
        .unwrap();
    assert_eq!(google.outcome, "skipped: serves pages up to 5 only");
}

#[test]
fn mdn_and_europe_pmc_results_are_absolute_and_summarised() {
    let mdn = json!({"documents": [{"mdn_url": "/en-US/docs/Web/JavaScript/Reference/Global_Objects/Array/map", "title": "Array.prototype.map()", "summary": "The map() method\ncreates a new array."}, {"mdn_url": "https://evil.example/x", "title": "skip"}]});
    let r = Engine::Mdn.parse(&mdn).unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(
        r[0].url,
        "https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Global_Objects/Array/map"
    );
    assert_eq!(r[0].snippet, "The map() method creates a new array.");

    let epmc = json!({"resultList": {"result": [{"id": "42673464", "source": "MED", "title": "A <i>vaccine</i> study", "journalTitle": "PNAS", "pubYear": "2026", "authorString": "Karadakic R.", "abstractText": "Recent <b>studies</b> proposed", "firstPublicationDate": "2026-05-01"}]}});
    let r = Engine::EuropePmc.parse(&epmc).unwrap();
    assert_eq!(
        (r[0].title.as_str(), r[0].url.as_str()),
        (
            "A vaccine study",
            "https://europepmc.org/article/MED/42673464"
        )
    );
    assert_eq!(
        r[0].snippet,
        "Karadakic R. | PNAS | 2026. Recent studies proposed"
    );
    assert_eq!(r[0].published.as_deref(), Some("2026-05-01"));
}

#[test]
fn a_malformed_search_script_or_response_is_an_error_not_a_panic() {
    use super::google::{parse_token_for_test, unwrap_jsonp_for_test};
    for script in [
        "",
        "});({",
        "({})",
        "({\"cse_token\":\"\"});",
        "no options here",
    ] {
        assert!(parse_token_for_test(script).is_err(), "{script}");
    }
    for body in ["", "}{", "no json", "_({broken});"] {
        assert!(unwrap_jsonp_for_test(body).is_err(), "{body}");
    }
    // `exp` is optional.
    assert!(parse_token_for_test(r#"x({"cse_token":"t","cselibVersion":"v"});"#).is_ok());
}

#[test]
fn a_google_answer_without_results_is_an_empty_list() {
    assert!(Engine::GoogleCse.parse(&json!({})).unwrap().is_empty());
}

#[test]
fn suspensions_are_flat_like_searxng() {
    for class in [
        FailureClass::Generic,
        FailureClass::RateLimited,
        FailureClass::AccessDenied,
        FailureClass::Captcha,
    ] {
        let (base, cap) = class.suspension();
        assert_eq!(base, cap, "{class:?} must not grow");
    }
    assert_eq!(
        FailureClass::Captcha.suspension().0,
        Duration::from_secs(3600)
    );
    assert_eq!(
        FailureClass::RateLimited.suspension().0,
        Duration::from_secs(180)
    );
    assert_eq!(FailureClass::Generic.suspension().0, Duration::from_secs(5));
}

#[tokio::test]
async fn a_wikipedia_title_it_cannot_hold_is_empty_but_other_400s_fail() {
    for (body, expect_failure) in [
        (
            r#"{"title":"Invalid title","type":"https://mediawiki.org/wiki/HyperSwitch/errors/title-invalid-characters"}"#,
            false,
        ),
        (r#"{"title":"nope"}"#, true),
    ] {
        let server = native_server().await;
        mount_general(&server, 200).await;
        server.reset().await;
        mount_general(&server, 200).await;
        // A later, higher priority mock answers the summary lookup with a 400.
        Mock::given(method("GET"))
            .and(wiremock::matchers::path_regex(
                "^/api/rest_v1/page/summary/",
            ))
            .respond_with(ResponseTemplate::new(400).set_body_string(body))
            .with_priority(1)
            .mount(&server)
            .await;
        let r = run(&server, "c# async await", &SearchOptions::default())
            .await
            .unwrap();
        let wiki = r
            .attempts
            .iter()
            .find(|a| a.provider == "wikipedia")
            .unwrap();
        assert_eq!(
            wiki.outcome.contains("HTTP 400"),
            expect_failure,
            "{wiki:?}"
        );
    }
}

#[tokio::test]
async fn a_pool_whose_web_engines_are_all_blocked_and_finds_nothing_is_a_failure() {
    let server = native_server().await;
    mount_wikipedia_missing(&server).await;
    Mock::given(method("GET"))
        .and(path("/cse/cse.js"))
        .respond_with(ResponseTemplate::new(200).set_body_string(CSE_SCRIPT))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/cse/element/v1"))
        .respond_with(ResponseTemplate::new(429))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/html/"))
        .respond_with(ResponseTemplate::new(503))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/search"))
        .respond_with(ResponseTemplate::new(429))
        .mount(&server)
        .await;
    let err = run(&server, "everything blocked", &SearchOptions::default())
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("All web search backends failed"), "{err}");
    assert!(
        err.contains("google cse") && err.contains("rate limited"),
        "{err}"
    );
}

#[tokio::test]
async fn a_refused_google_search_drops_the_token_so_the_next_one_fetches_a_new_one() {
    let server = native_server().await;
    mount_general(&server, 200).await;
    Mock::given(method("GET"))
        .and(path("/cse/element/v1"))
        .respond_with(ResponseTemplate::new(403))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    run(&server, "first refused", &SearchOptions::default())
        .await
        .unwrap();
    // The refusal suspended Google; clear that so the second search reaches the engine.
    HEALTH
        .lock()
        .unwrap()
        .retain(|key, _| !key.starts_with(&server.uri()));
    run(&server, "second works", &SearchOptions::default())
        .await
        .unwrap();
    let reqs = server.received_requests().await.unwrap();
    assert_eq!(
        reqs.iter()
            .filter(|r| r.url.path() == "/cse/cse.js")
            .count(),
        2
    );
}

#[test]
fn package_and_paper_urls_must_be_web_urls() {
    let npm = json!({"objects": [{"package": {"name": "x", "version": "1", "links": {"npm": "javascript:alert(1)"}}}]});
    assert_eq!(
        Engine::Npm.parse(&npm).unwrap()[0].url,
        "https://www.npmjs.com/package/x"
    );
    let work = json!({"results": [{"display_name": "Paper", "doi": "javascript:alert(1)"}]});
    assert!(Engine::OpenAlex.parse(&work).unwrap().is_empty());
}

#[test]
fn single_topic_engines_rank_below_the_general_ones_for_a_query_they_do_not_fit() {
    use super::engines::Engine::*;
    for narrow in [
        Mdn, EuropePmc, AskUbuntu, SuperUser, Crates, Npm, Wikipedia, HackerNews,
    ] {
        assert!(narrow.weight() < GitHub.weight(), "{narrow:?}");
    }
    // A repository ranked first beats a page of MDN or Europe PMC that is only a name match.
    let code = merge(
        vec![
            (
                GitHub.weight(),
                vec![hit("https://github.com/o/r", "repo", "github")],
            ),
            (
                Mdn.weight(),
                vec![
                    hit("https://developer.mozilla.org/x", "mdn", "mdn"),
                    hit("https://developer.mozilla.org/y", "mdn", "mdn"),
                ],
            ),
        ],
        "",
    );
    assert_eq!(code[0].url, "https://github.com/o/r");
    // Agreement still wins: a page found by Stack Overflow and MDN (1.0 x 0.4 x 2 x 1.5) beats
    // an unconfirmed first hit (1.0).
    let agreed = merge(
        vec![
            (
                StackOverflow.weight(),
                vec![
                    hit("https://a.example/", "a", "so"),
                    hit("https://shared.example/", "s", "so"),
                ],
            ),
            (
                Mdn.weight(),
                vec![hit("https://shared.example/", "s", "mdn")],
            ),
        ],
        "",
    );
    assert_eq!(agreed[0].url, "https://shared.example/");
}

#[test]
fn stack_exchange_queries_relax_in_steps_without_repeats() {
    use super::images_code::relaxations;
    assert_eq!(
        relaxations("tokio channel"),
        ["tokio channel"],
        "short queries stay as typed"
    );
    assert_eq!(
        relaxations("how do I use rust tokio mpsc channel backpressure"),
        [
            "rust tokio mpsc channel backpressure",
            "tokio channel backpressure",
            "channel backpressure"
        ],
        "filler words go first, then the three and two longest terms"
    );
    assert_eq!(
        relaxations("rust tokio mpsc channel backpressure"),
        [
            "rust tokio mpsc channel backpressure",
            "tokio channel backpressure",
            "channel backpressure"
        ]
    );
    assert_eq!(
        relaxations("a the of"),
        ["a the of"],
        "a query of only filler words stays as typed"
    );
    assert_eq!(
        relaxations("rust tokio async"),
        ["rust tokio async", "tokio async"]
    );
}

#[tokio::test]
async fn a_stack_exchange_search_that_finds_nothing_retries_with_fewer_terms() {
    let server = native_server().await;
    Mock::given(method("GET"))
        .and(path("/2.3/search/advanced"))
        .and(query_param("site", "stackoverflow"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": []})))
        .mount(&server)
        .await;
    Mock::given(method("GET")).and(path("/2.3/search/advanced")).and(query_param("q", "tokio channel backpressure"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": [{"title": "Bounded channels", "link": "https://stackoverflow.com/q/9", "score": 5, "is_answered": true, "answer_count": 1, "tags": ["rust"]}]})))
        .with_priority(1).mount(&server).await;
    for engine_path in [
        "/search/repositories",
        "/api/v1/crates",
        "/-/v1/search",
        "/api/v1/search",
    ] {
        Mock::given(method("GET"))
            .and(path(engine_path))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(
                    json!({"items": [], "crates": [], "objects": [], "documents": []}),
                ),
            )
            .mount(&server)
            .await;
    }
    let opts = SearchOptions {
        category: Some(Category::Code),
        ..SearchOptions::default()
    };
    let r = run(&server, "rust tokio mpsc channel backpressure", &opts)
        .await
        .unwrap();
    assert_eq!(r.results[0].url, "https://stackoverflow.com/q/9");
    let so_queries: Vec<String> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|q| {
            q.url.path() == "/2.3/search/advanced"
                && q.url
                    .query()
                    .unwrap_or_default()
                    .contains("site=stackoverflow")
        })
        .filter_map(|q| {
            q.url
                .query_pairs()
                .find(|(k, _)| k == "q")
                .map(|(_, v)| v.into_owned())
        })
        .collect();
    assert_eq!(so_queries.len(), 2, "{so_queries:?}");
    assert_eq!(so_queries[1], "tokio channel backpressure");
}

#[test]
fn queries_that_differ_only_in_case_and_spacing_share_a_cache_entry_but_real_option_changes_do_not()
{
    let base = SearchOptions::default();
    let key = |q: &str, o: &SearchOptions| cache_key(q, o, None);
    assert_eq!(
        key("  Tokio   RUNTIME ", &base),
        key("tokio runtime", &base)
    );
    let news = SearchOptions {
        category: Some(Category::News),
        ..SearchOptions::default()
    };
    let page2 = SearchOptions {
        page: 2,
        ..SearchOptions::default()
    };
    assert_ne!(key("tokio", &base), key("tokio", &news));
    assert_ne!(key("tokio", &base), key("tokio", &page2));
    let a = SearchOptions {
        include_domains: vec!["b.com".into(), "a.com".into()],
        ..SearchOptions::default()
    };
    let b = SearchOptions {
        include_domains: vec!["a.com".into(), "b.com".into()],
        ..SearchOptions::default()
    };
    assert_eq!(
        key("tokio", &a),
        key("tokio", &b),
        "domain order does not change the search"
    );
    assert_ne!(
        cache_key("tokio", &base, Some("http://one")),
        cache_key("tokio", &base, Some("http://two"))
    );
}

async fn mount_everything_empty(server: &MockServer) {
    mount_wikipedia_missing(server).await;
    Mock::given(method("GET"))
        .and(path("/cse/cse.js"))
        .respond_with(ResponseTemplate::new(200).set_body_string(CSE_SCRIPT))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/cse/element/v1"))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"_({"results":[]});"#))
        .mount(server)
        .await;
    Mock::given(method("POST"))
        .and(path("/html/"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string("<html><body>nothing</body></html>"),
        )
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path("/search"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string("<html><body>nothing</body></html>"),
        )
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_healthy_pool_that_finds_nothing_is_remembered_briefly() {
    let server = native_server().await;
    mount_everything_empty(&server).await;
    let first = run(&server, "zzqx nonexistent query", &SearchOptions::default())
        .await
        .unwrap();
    assert!(first.results.is_empty());
    let before = server.received_requests().await.unwrap().len();
    let second = run(
        &server,
        "ZZQX   nonexistent query",
        &SearchOptions::default(),
    )
    .await
    .unwrap();
    assert!(second.results.is_empty());
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        before,
        "the repeat hit no engine"
    );
    assert!(
        second.attempts[0].outcome.contains("cached"),
        "{:?}",
        second.attempts
    );
}

#[tokio::test]
async fn identical_concurrent_searches_share_one_run_of_the_pool() {
    let server = native_server().await;
    mount_general(&server, 200).await;
    // A slow Google makes the three searches overlap.
    Mock::given(method("GET"))
        .and(path("/cse/element/v1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(GOOGLE_RESULTS)
                .set_delay(Duration::from_millis(300)),
        )
        .with_priority(1)
        .mount(&server)
        .await;
    let opts = SearchOptions::default();
    let (a, b, c) = tokio::join!(
        run(&server, "shared query", &opts),
        run(&server, "Shared   Query", &opts),
        run(&server, "shared query", &opts),
    );
    let (a, b, c) = (a.unwrap(), b.unwrap(), c.unwrap());
    let reqs = server.received_requests().await.unwrap();
    assert_eq!(
        reqs.iter()
            .filter(|r| r.url.path() == "/cse/element/v1")
            .count(),
        1
    );
    assert_eq!(reqs.iter().filter(|r| r.url.path() == "/html/").count(), 1);
    let urls = |r: &WebSearchResults| r.results.iter().map(|h| h.url.clone()).collect::<Vec<_>>();
    assert!(!urls(&a).is_empty() && urls(&a) == urls(&b) && urls(&b) == urls(&c));
}

/// How long the slow engine takes, so the caller is still waiting when it gives up.
const SLOW_ENGINE_DELAY: Duration = Duration::from_secs(2);

/// How long an abandoned search may take to finish in the background and fill the cache.
const ABANDONED_SEARCH_WAIT: Duration = Duration::from_secs(40);

#[tokio::test]
async fn a_search_whose_caller_gave_up_still_warms_the_cache() {
    let server = native_server().await;
    mount_general(&server, 200).await;
    Mock::given(method("GET"))
        .and(path("/cse/element/v1"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(GOOGLE_RESULTS)
                .set_delay(SLOW_ENGINE_DELAY),
        )
        .with_priority(1)
        .mount(&server)
        .await;
    let opts = SearchOptions::default();
    let key = cache_key("abandoned query", &opts, Some(&server.uri()));
    // The caller gives up once the search runs in its own task, not after a fixed time: on a
    // loaded runner a fixed delay can end before the search was handed off at all.
    let budgets = patient_budgets();
    let gave_up = {
        let search = run_with(&server, "abandoned query", &opts, &budgets);
        tokio::pin!(search);
        let handed_off = async {
            while !INFLIGHT.lock().unwrap().contains_key(&key) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(ABANDONED_SEARCH_WAIT, async {
            tokio::select! {
                finished = &mut search => Some(finished),
                () = handed_off => None,
            }
        })
        .await
        // The caller's future is dropped here, while the search goes on in its own task.
    };
    assert!(
        matches!(gave_up, Ok(None)),
        "the caller gave up while the search was running in the background"
    );
    // Generous because the whole suite runs in parallel; a passing run stops at the first hit.
    let deadline = std::time::Instant::now() + ABANDONED_SEARCH_WAIT;
    while cached_page(&key).is_none() && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        cached_page(&key).is_some(),
        "the abandoned search finished and cached its answer"
    );
    let before = server.received_requests().await.unwrap().len();
    let retry = run(&server, "abandoned query", &opts).await.unwrap();
    assert!(!retry.results.is_empty());
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        before,
        "the retry was served from the cache"
    );
}

async fn mount_code_engines_except_stack_exchange(server: &MockServer) {
    for engine_path in [
        "/search/repositories",
        "/api/v1/crates",
        "/-/v1/search",
        "/api/v1/search",
    ] {
        Mock::given(method("GET"))
            .and(path(engine_path))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(
                    json!({"items": [], "crates": [], "objects": [], "documents": []}),
                ),
            )
            .mount(server)
            .await;
    }
}

fn stack_exchange_requests(reqs: &[wiremock::Request], site: &str) -> usize {
    reqs.iter()
        .filter(|r| r.url.path() == "/2.3/search/advanced")
        .filter(|r| r.url.query_pairs().any(|(k, v)| k == "site" && v == site))
        .count()
}

#[tokio::test]
async fn only_stack_overflow_retries_with_fewer_terms_and_only_on_the_first_page() {
    for (page, expected) in [(1u32, (3usize, 1usize, 1usize)), (2, (1, 1, 1))] {
        let server = native_server().await;
        mount_code_engines_except_stack_exchange(&server).await;
        Mock::given(method("GET"))
            .and(path("/2.3/search/advanced"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": []})))
            .mount(&server)
            .await;
        let opts = SearchOptions {
            category: Some(Category::Code),
            page,
            ..SearchOptions::default()
        };
        let _ = run(&server, "rust tokio mpsc channel backpressure", &opts).await;
        let reqs = server.received_requests().await.unwrap();
        let got = (
            stack_exchange_requests(&reqs, "stackoverflow"),
            stack_exchange_requests(&reqs, "askubuntu"),
            stack_exchange_requests(&reqs, "superuser"),
        );
        assert_eq!(got, expected, "page {page}");
    }
}

#[tokio::test]
async fn a_failing_later_form_keeps_the_earlier_empty_answer_instead_of_failing_the_engine() {
    let server = native_server().await;
    mount_code_engines_except_stack_exchange(&server).await;
    Mock::given(method("GET"))
        .and(path("/2.3/search/advanced"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items": []})))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/2.3/search/advanced"))
        .respond_with(
            ResponseTemplate::new(400).set_body_json(json!({"error_name": "throttle_violation"})),
        )
        .with_priority(2)
        .mount(&server)
        .await;
    let opts = SearchOptions {
        category: Some(Category::Code),
        ..SearchOptions::default()
    };
    let r = run(&server, "rust tokio mpsc channel backpressure", &opts).await;
    let text = format!("{r:?}");
    assert!(!text.contains("stack overflow: rate limited"), "{text}");
    let attempts = match r {
        Ok(r) => r.attempts,
        Err(e) => panic!("{e}"),
    };
    assert!(
        attempts
            .iter()
            .any(|a| a.provider == "stack overflow" && a.outcome.starts_with("ok")),
        "{attempts:?}"
    );
}

/// Records what each engine returns for a query set into
/// `fixtures/ranking/<slug>.json`, for the offline ranking replay. Live and
/// slow (engines are asked one at a time), run it from a network the engines
/// do not block: `HQ_RECORD_RANKING=1 cargo test -p hq-tools record_ranking_fixtures -- --ignored --nocapture`.
/// Existing files are kept unless `HQ_RECORD_RANKING_OVERWRITE=1`.
#[tokio::test]
#[ignore = "needs the network and HQ_RECORD_RANKING=1"]
async fn record_ranking_fixtures() {
    if std::env::var("HQ_RECORD_RANKING").is_err() {
        panic!("set HQ_RECORD_RANKING=1 to record");
    }
    let overwrite = std::env::var("HQ_RECORD_RANKING_OVERWRITE").is_ok_and(|v| v == "1");
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/web/native/fixtures/ranking");
    std::fs::create_dir_all(&dir).unwrap();
    let queries: &[(&str, Option<Category>)] = &[
        ("rust tokio runtime", None),
        ("sqlite wal checkpoint starvation readers", None),
        ("telegram bot api long polling vs webhook", None),
        ("tailscale serve funnel https", None),
        ("openrouter api pricing", None),
        ("discord gateway intents message content", None),
        ("mcp streamable http server rust sdk", None),
        ("how to center a div css", None),
        ("kubernetes pod crashloopbackoff fix", None),
        ("python asyncio gather vs wait", None),
        ("git rebase vs merge", None),
        ("tailwind css dark mode setup", None),
        ("rust tokio mpsc channel backpressure", Some(Category::Code)),
        ("nginx websocket proxy", Some(Category::Code)),
        ("python virtual environment poetry", Some(Category::Code)),
        ("regex lookbehind javascript", Some(Category::Code)),
        (
            "memory consolidation for LLM agents",
            Some(Category::Science),
        ),
        ("mRNA vaccine mechanism", Some(Category::Science)),
        ("attention is all you need", Some(Category::Science)),
        ("AI coding agents", Some(Category::News)),
        ("rust language release", Some(Category::News)),
    ];
    let client = &*NATIVE_CLIENT;
    for (query, category) in queries {
        let slug: String = query
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let file = dir.join(format!("{slug}.json"));
        if file.exists() && !overwrite {
            println!("keep   {query}");
            continue;
        }
        let opts = SearchOptions {
            category: *category,
            max_results: 20,
            ..SearchOptions::default()
        };
        let mut engines = Vec::new();
        for engine in Engine::for_category(opts.category) {
            if let Some(lane) = engine.pace_lane() {
                super::pace::wait(lane).await;
            }
            let base = engine.default_base(&opts);
            let fetched = engine.fetch(client, &base, query, &opts).await;
            let parsed = fetched.and_then(|body| engine.parse(&body));
            match parsed {
                Ok(results) => {
                    println!(
                        "{:<8}{:<18}{:>3} results  {query}",
                        "ok",
                        engine.name(),
                        results.len()
                    );
                    let list: Vec<Value> = results.iter().map(|r| json!({"title": r.title, "url": r.url, "snippet": r.snippet, "published": r.published})).collect();
                    engines.push(json!({"engine": engine.name(), "weight": engine.weight(), "results": list}));
                }
                Err(e) => println!("{:<8}{:<18}{}  {query}", "failed", engine.name(), e.reason),
            }
        }
        let category_name = category.map(|c| format!("{c:?}").to_lowercase());
        let doc =
            json!({"query": query, "category": category_name, "engines": engines, "labels": {}});
        std::fs::write(&file, serde_json::to_string_pretty(&doc).unwrap() + "\n").unwrap();
    }
}

/// Offline ranking quality over recorded engine responses with hand-graded
/// relevance (0 to 2 per URL). Unlabelled fixtures are skipped.
fn ndcg_at(grades: &[u8], ideal: &mut [u8], k: usize) -> f64 {
    let dcg = |g: &[u8]| -> f64 {
        g.iter()
            .take(k)
            .enumerate()
            .map(|(i, &v)| (2f64.powi(i32::from(v)) - 1.0) / ((i + 2) as f64).log2())
            .sum()
    };
    ideal.sort_unstable_by(|a, b| b.cmp(a));
    let best = dcg(ideal);
    if best == 0.0 { 1.0 } else { dcg(grades) / best }
}

fn replay_fixture(path: &std::path::Path) -> Option<(String, f64, f64)> {
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let labels = fixture["labels"].as_object().filter(|l| !l.is_empty())?;
    let lists = fixture["engines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let results = e["results"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| SearchResult {
                    title: r["title"].as_str().unwrap_or_default().into(),
                    ..hit(
                        r["url"].as_str().unwrap(),
                        r["snippet"].as_str().unwrap_or_default(),
                        e["engine"].as_str().unwrap(),
                    )
                })
                .collect::<Vec<_>>();
            (e["weight"].as_f64().unwrap() as f32, results)
        })
        .collect::<Vec<_>>();
    let query = fixture["query"].as_str().unwrap().to_string();
    let merged = merge(lists, &query);
    let grade = |url: &str| labels.get(url).and_then(Value::as_u64).unwrap_or(0) as u8;
    let grades: Vec<u8> = merged.iter().map(|r| grade(&r.url)).collect();
    let mut ideal = grades.clone();
    let precision = grades.iter().take(5).filter(|&&g| g >= 1).count() as f64 / 5.0;
    Some((query, ndcg_at(&grades, &mut ideal, 10), precision))
}

#[test]
fn ranking_replay_holds_the_recorded_baseline() {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/web/native/fixtures/ranking");
    let mut rows: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| replay_fixture(&e.unwrap().path()))
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    for (q, n, p) in &rows {
        eprintln!("{n:.3} ndcg@10  {p:.2} p@5  {q}");
    }
    let mean = rows.iter().map(|r| r.1).sum::<f64>() / rows.len() as f64;
    eprintln!("mean ndcg@10 {mean:.3} over {} queries", rows.len());
    assert!(rows.len() >= 11, "labelled fixtures went missing");
    // Over the 11 graded queries: 0.762 with term coverage alone, 0.856 with title and phrase boosts.
    assert!(mean >= 0.84, "ranking regressed: mean nDCG@10 {mean:.3}");
}

#[test]
fn off_topic_hits_from_narrow_engines_rank_below_on_topic_ones() {
    let on = hit(
        "https://so.example/tokio-mpsc",
        "tokio mpsc channel backpressure",
        "so",
    );
    let off = hit("https://mdn.example/rtc", "RTCDataChannel interface", "mdn");
    let merged = merge(
        vec![
            (0.4, vec![off]),
            (0.4, vec![hit("https://x.example/", "x", "mdn"), on]),
        ],
        "tokio mpsc channel",
    );
    assert_eq!(merged[0].url, "https://so.example/tokio-mpsc");
}

#[tokio::test]
async fn the_pool_stops_waiting_for_slow_engines_once_google_has_answered() {
    let server = native_server().await;
    let slow = Duration::from_millis(1500);
    let base = server.uri();
    let patient = NativeEnv {
        straggler_grace: Some(Duration::from_millis(200)),
        ..env(&base)
    };
    Mock::given(method("POST"))
        .and(path("/html/"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(DDG_HTML)
                .set_delay(slow),
        )
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/search"))
        .and(query_param("source", "web"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string(BRAVE_HTML)
                .set_delay(slow),
        )
        .mount(&server)
        .await;
    mount_wikipedia_missing(&server).await;
    mount_google(&server, GOOGLE_RESULTS).await;
    let started = Instant::now();
    let budgets = Budgets {
        total: Duration::from_secs(5),
        searxng: Duration::from_millis(400),
        native_engine: Duration::from_secs(2),
        brave: Duration::from_millis(400),
    };
    let r = search_chain(
        "straggler grace query",
        &SearchOptions::default(),
        None,
        None,
        Some(&patient),
        &budgets,
    )
    .await
    .unwrap();
    assert!(
        started.elapsed() < Duration::from_millis(1000),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(r.results[0].engines, ["google cse"]);
}

#[tokio::test]
async fn mojeek_solves_its_challenge_once_and_reuses_the_cookie() {
    let server = native_server().await;
    let captcha = r#"<html><body><div class="captcha-wrap"></div><script type="module" src="/js/page_specific/altcha.js"></script></body></html>"#;
    let results = include_str!("fixtures/mojeek-results.html");
    Mock::given(method("GET"))
        .and(path("/search"))
        .and(wiremock::matchers::header("cookie", "chllg=tok"))
        .respond_with(ResponseTemplate::new(200).set_body_string(results))
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/search"))
        .respond_with(ResponseTemplate::new(200).set_body_string(captcha))
        .with_priority(2)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/captcha/challenge"))
        .respond_with(ResponseTemplate::new(200).set_body_json(super::mojeek::test_puzzle(50)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/captcha/verify"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("set-cookie", "chllg=tok; Path=/")
                .set_body_json(json!({"ok": true, "verified": true})),
        )
        .mount(&server)
        .await;
    let opts = SearchOptions::default();
    for _ in 0..2 {
        let body = Engine::Mojeek
            .fetch(test_client(), &server.uri(), "tokio runtime", &opts)
            .await
            .unwrap();
        assert_eq!(Engine::Mojeek.parse(&body).unwrap().len(), 3);
    }
    let reqs = server.received_requests().await.unwrap();
    let count = |p: &str| reqs.iter().filter(|r| r.url.path() == p).count();
    assert_eq!(
        (count("/captcha/verify"), count("/captcha/challenge")),
        (1, 1)
    );
    let verify = reqs
        .iter()
        .find(|r| r.url.path() == "/captcha/verify")
        .unwrap();
    let body = String::from_utf8_lossy(&verify.body);
    assert!(body.contains("name=\"altcha\""), "{body}");
}

#[tokio::test]
async fn mojeek_that_keeps_challenging_is_a_captcha_failure_not_empty_results() {
    let server = native_server().await;
    let captcha = r#"<script src="/js/page_specific/altcha.js"></script>"#;
    Mock::given(method("GET"))
        .and(path("/search"))
        .respond_with(ResponseTemplate::new(200).set_body_string(captcha))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/captcha/challenge"))
        .respond_with(ResponseTemplate::new(200).set_body_json(super::mojeek::test_puzzle(50)))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/captcha/verify"))
        .respond_with(ResponseTemplate::new(200).insert_header("set-cookie", "chllg=tok; Path=/"))
        .mount(&server)
        .await;
    let err = Engine::Mojeek
        .fetch(test_client(), &server.uri(), "q", &SearchOptions::default())
        .await
        .unwrap_err();
    assert_eq!(err.class, FailureClass::Captcha, "{}", err.reason);
}

/// `cargo test -p hq-tools live_mojeek -- --ignored --nocapture`: the proof of work against the real site.
#[tokio::test]
#[ignore = "needs the network and mojeek.com"]
async fn live_mojeek_solves_its_challenge_and_returns_results() {
    let client = &*NATIVE_CLIENT;
    let opts = SearchOptions::default();
    let started = Instant::now();
    let body = Engine::Mojeek
        .fetch(client, "https://www.mojeek.com", "tokio runtime", &opts)
        .await
        .unwrap();
    let results = Engine::Mojeek.parse(&body).unwrap();
    println!("{} results in {:?}", results.len(), started.elapsed());
    assert!(results.len() >= 5);
    assert!(results.iter().any(|r| r.url.contains("tokio.rs")));
}

#[test]
fn crossref_works_become_results_with_plain_abstracts_and_partial_dates() {
    let body = json!({"message": {"items": [
        {"title": ["A paper"], "URL": "https://doi.org/10.1/x",
         "abstract": "<jats:p>The <jats:italic>result</jats:italic>.</jats:p>",
         "issued": {"date-parts": [[2025, 3]]}},
        {"title": ["Year only"], "URL": "https://doi.org/10.1/y", "issued": {"date-parts": [[2019]]}},
        {"title": [], "URL": "https://doi.org/10.1/z"},
        {"title": ["No link"]},
    ]}});
    let hits = Engine::Crossref.parse(&body).unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].snippet, "The result.");
    assert_eq!(hits[0].published.as_deref(), Some("2025-03"));
    assert_eq!(hits[1].published.as_deref(), Some("2019"));
    assert!(Engine::Crossref.parse(&json!({"message": {}})).is_err());
}

#[tokio::test]
async fn crossref_identifies_itself_and_asks_only_for_the_fields_it_reads() {
    let server = native_server().await;
    Mock::given(method("GET"))
        .and(path("/works"))
        .and(query_param("select", "title,URL,abstract,issued"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"message": {"items": []}})))
        .mount(&server)
        .await;
    let body = Engine::Crossref
        .fetch(
            test_client(),
            &server.uri(),
            "protein folding",
            &SearchOptions::default(),
        )
        .await
        .unwrap();
    assert!(Engine::Crossref.parse(&body).unwrap().is_empty());
    let reqs = server.received_requests().await.unwrap();
    let ua = reqs[0]
        .headers
        .get("user-agent")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(ua.starts_with("HQ-Agent/"), "{ua}");
}

#[test]
fn an_exact_title_match_outranks_a_loosely_related_hit_from_an_earlier_list() {
    let loose = hit(
        "https://arxiv.example/1",
        "does attention need you",
        "arxiv",
    );
    let exact = SearchResult {
        title: "Attention Is All You Need".into(),
        ..hit("https://openalex.example/2", "", "openalex")
    };
    let merged = merge(
        vec![(1.0, vec![loose]), (1.0, vec![exact])],
        "attention is all you need",
    );
    assert_eq!(merged[0].url, "https://openalex.example/2");
}
