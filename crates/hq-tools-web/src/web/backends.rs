use super::*;

//
// A single hard failure (e.g. SearxNG not running, Brave 429) used to cost
// every subsequent call the same timeout/error again. This remembers the
// last failure per backend endpoint and skips straight to the next backend
// until a cooldown expires, instead of re-probing one already known to be down.

pub(super) const SEARXNG_BACKOFF_BASE: Duration = Duration::from_secs(10);
pub(super) const SEARXNG_BACKOFF_CAP: Duration = Duration::from_secs(5 * 60);
pub(super) const BRAVE_RATE_LIMIT_BACKOFF_BASE: Duration = Duration::from_secs(30);
pub(super) const BRAVE_RATE_LIMIT_BACKOFF_CAP: Duration = Duration::from_secs(30 * 60);
pub(super) const BRAVE_ERROR_BACKOFF_BASE: Duration = Duration::from_secs(15);
pub(super) const BRAVE_ERROR_BACKOFF_CAP: Duration = Duration::from_secs(5 * 60);

/// The longest a server's own "wait this long" is obeyed: a spent monthly quota asks for days, and
/// the owner may have topped it up or moved network well before then.
pub(super) const ASKED_WAIT_CAP: Duration = Duration::from_secs(60 * 60);
/// A wait this short is sat out inside the search rather than reported.
pub(super) const SHORT_WAIT: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct BackendHealth {
    pub(super) unreachable_until: Option<Instant>,
    pub(super) consecutive_failures: u32,
    /// Why it was last suspended, so a skip can say more than "cooling down".
    pub(super) reason: String,
}

impl BackendHealth {
    pub(super) fn is_cooling_down(&self) -> bool {
        self.unreachable_until.is_some_and(|t| Instant::now() < t)
    }

    fn record_success(&mut self) {
        self.consecutive_failures = 0;
        self.unreachable_until = None;
        self.reason.clear();
    }

    /// The suspension still to run.
    pub(super) fn time_left(&self) -> Option<Duration> {
        let left = self
            .unreachable_until?
            .checked_duration_since(Instant::now())?;
        (!left.is_zero()).then_some(left)
    }

    /// "cooling down after recent failures (rate limited (HTTP 429)), ready in 3m".
    pub(super) fn skip_note(&self) -> String {
        let mut note = "cooling down after recent failures".to_string();
        if !self.reason.is_empty() {
            note.push_str(&format!(" ({})", self.reason));
        }
        if let Some(left) = self.time_left() {
            let secs = left.as_secs().max(1);
            match secs {
                0..60 => note.push_str(&format!(", ready in {secs}s")),
                _ => note.push_str(&format!(", ready in {}m", secs.div_ceil(60))),
            }
        }
        note
    }

    /// Backoff of `base` for the first failure, doubling per consecutive one, capped at `cap`.
    fn record_failure(&mut self, base: Duration, cap: Duration) {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        let shift = self.consecutive_failures.saturating_sub(1).min(16);
        let secs = base.as_secs().saturating_mul(1u64 << shift);
        self.unreachable_until = Some(Instant::now() + Duration::from_secs(secs).min(cap));
    }
}

/// Keyed by endpoint, so two SearxNG instances (or a test server) never share a cooldown.
pub(super) static HEALTH: std::sync::LazyLock<Mutex<HashMap<String, BackendHealth>>> =
    std::sync::LazyLock::new(|| {
        // A restart right after a block must not walk straight back into it.
        let resumed = super::state::load_health()
            .into_iter()
            .map(|(key, failures, left, reason)| {
                let health = BackendHealth {
                    unreachable_until: Some(Instant::now() + left),
                    consecutive_failures: failures,
                    reason,
                };
                (key, health)
            })
            .collect();
        Mutex::new(resumed)
    });

pub(super) fn with_health<T>(key: &str, f: impl FnOnce(&mut BackendHealth) -> T) -> Option<T> {
    let mut map = HEALTH.lock().ok()?;
    Some(f(map.entry(key.to_string()).or_default()))
}

/// What kind of failure a backend reported, which sets how long it is
/// suspended. The classes and their flat durations are SearxNG's shipped
/// `suspended_times`: a captcha an hour, a rate limit or an access denial three
/// minutes, anything else five seconds. A success clears the suspension.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum FailureClass {
    #[default]
    Generic,
    RateLimited,
    AccessDenied,
    Captcha,
}

pub(super) const CAPTCHA_SUSPENSION: Duration = Duration::from_secs(3600);
pub(super) const REFUSAL_SUSPENSION: Duration = Duration::from_secs(180);
pub(super) const REFUSAL_SUSPENSION_CAP: Duration = Duration::from_secs(180);
pub(super) const GENERIC_SUSPENSION: Duration = Duration::from_secs(5);
pub(super) const GENERIC_SUSPENSION_CAP: Duration = Duration::from_secs(5);

impl FailureClass {
    /// (base, cap) of the suspension. Base and cap are equal, so repeated failures
    /// do not lengthen it, as in SearxNG.
    pub(super) fn suspension(self) -> (Duration, Duration) {
        match self {
            FailureClass::Captcha => (CAPTCHA_SUSPENSION, CAPTCHA_SUSPENSION),
            FailureClass::RateLimited | FailureClass::AccessDenied => {
                (REFUSAL_SUSPENSION, REFUSAL_SUSPENSION_CAP)
            }
            FailureClass::Generic => (GENERIC_SUSPENSION, GENERIC_SUSPENSION_CAP),
        }
    }
}

/// Why a backend call failed, and how to suspend it.
#[derive(Debug)]
pub(super) struct ProviderError {
    pub(super) reason: String,
    pub(super) class: FailureClass,
    /// How long the server itself said to wait, which beats any guess of ours.
    pub(super) retry_after: Option<Duration>,
}

impl ProviderError {
    pub(super) fn new(reason: impl Into<String>) -> Self {
        Self::of(FailureClass::Generic, reason)
    }

    pub(super) fn of(class: FailureClass, reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            class,
            retry_after: None,
        }
    }
}

impl From<String> for ProviderError {
    fn from(reason: String) -> Self {
        Self::new(reason)
    }
}

impl From<&str> for ProviderError {
    fn from(reason: &str) -> Self {
        Self::new(reason)
    }
}

/// One page as a backend returned it, before domain filtering.
#[derive(Clone)]
pub(super) struct Page {
    pub(super) results: Vec<SearchResult>,
    pub(super) next_page: Option<u32>,
}

/// Send a backend request and decode JSON, classifying every failure.
/// Credentials live in headers, never in the reason text.
pub(super) async fn get_json(request: RequestBuilder) -> Result<Value, ProviderError> {
    let body = get_body(request).await?;
    serde_json::from_str(&body).map_err(|e| ProviderError::new(format!("malformed JSON: {e}")))
}

/// Like [`get_json`] for HTML and XML engines: the body travels as a string
/// value so it can run through the same `try_backend` runner.
pub(super) async fn get_text(request: RequestBuilder) -> Result<Value, ProviderError> {
    get_body(request).await.map(Value::String)
}

pub(super) async fn get_body(request: RequestBuilder) -> Result<String, ProviderError> {
    let resp = request.send().await.map_err(|e| {
        let kind = if e.is_timeout() {
            "request timed out"
        } else if e.is_connect() {
            "connection failed"
        } else {
            "request failed"
        };
        ProviderError::new(format!("{kind}: {}", e.without_url()))
    })?;
    read_body(resp).await
}

/// Classify a backend response that did arrive: status first, then the body.
pub(super) async fn read_body(resp: reqwest::Response) -> Result<String, ProviderError> {
    let status = resp.status();
    // GitHub answers an exhausted quota with 403 and these headers.
    let quota_exhausted = resp.headers().contains_key("retry-after")
        || resp
            .headers()
            .get("x-ratelimit-remaining")
            .is_some_and(|v| v == "0");
    if status.as_u16() == 429 || (status.as_u16() == 403 && quota_exhausted) {
        let retry_after = asked_wait(resp.headers(), chrono::Utc::now().timestamp());
        let code = error_code(&resp.text().await.unwrap_or_default());
        let mut error = ProviderError::of(
            FailureClass::RateLimited,
            format!("rate limited (HTTP {}{code})", status.as_u16()),
        );
        error.retry_after = retry_after;
        return Err(error);
    }
    if status.as_u16() == 402 {
        return Err(ProviderError::of(
            FailureClass::AccessDenied,
            "out of credit (HTTP 402)",
        ));
    }
    // Stack Exchange reports throttling as a 400 with an error name in the body.
    if status.as_u16() == 400 {
        let body = resp.text().await.unwrap_or_default();
        if body.contains("throttle_violation") || body.contains("too_many_requests") {
            return Err(ProviderError::of(
                FailureClass::RateLimited,
                "rate limited (throttled)",
            ));
        }
        return Err(ProviderError::new("HTTP 400 Bad Request"));
    }
    // Cloudflare and reCAPTCHA challenge pages arrive as 403 or 503.
    if matches!(status.as_u16(), 403 | 503) {
        let body = resp.text().await.unwrap_or_default();
        if CHALLENGE_BODY_MARKERS.iter().any(|m| body.contains(m)) {
            return Err(ProviderError::of(
                FailureClass::Captcha,
                format!("challenge page (HTTP {status})"),
            ));
        }
        if status.as_u16() == 403 {
            return Err(ProviderError::of(
                FailureClass::AccessDenied,
                format!("invalid credentials or access denied (HTTP {status})"),
            ));
        }
        return Err(ProviderError::new(format!("HTTP {status}")));
    }
    if status.as_u16() == 401 {
        return Err(ProviderError::of(
            FailureClass::AccessDenied,
            format!("invalid credentials or access denied (HTTP {status})"),
        ));
    }
    if !status.is_success() {
        let code = error_code(&resp.text().await.unwrap_or_default());
        return Err(ProviderError::new(format!("HTTP {status}{code}")));
    }
    resp.text()
        .await
        .map_err(|e| ProviderError::new(format!("failed reading body: {}", e.without_url())))
}

/// A header such as `1, 15000`: one number for each of the server's rate windows.
fn numbers(headers: &reqwest::header::HeaderMap, name: &str) -> Vec<u64> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect())
        .unwrap_or_default()
}

/// How long the server says to wait. The reset of the window that ran out wins (Brave counts
/// seconds, GitHub names a time), then `Retry-After`. `None` when it does not say.
pub(super) fn asked_wait(headers: &reqwest::header::HeaderMap, now: i64) -> Option<Duration> {
    let spent = numbers(headers, "x-ratelimit-remaining")
        .into_iter()
        .zip(numbers(headers, "x-ratelimit-reset"))
        .filter(|(remaining, _)| *remaining == 0)
        .map(|(_, reset)| match reset {
            // Past any real window: it is a Unix time.
            r if r > 1_000_000_000 => r.saturating_sub(now.max(0) as u64),
            r => r,
        })
        .max();
    let secs = spent.or_else(|| numbers(headers, "retry-after").first().copied())?;
    Some(Duration::from_secs(secs).clamp(Duration::from_secs(1), ASKED_WAIT_CAP))
}

/// `, QUOTA_LIMITED` when an error body names its own code, else nothing.
fn error_code(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["code"].as_str().map(str::to_string))
        .filter(|c| c.len() <= 40 && c.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .map(|c| format!(", {c}"))
        .unwrap_or_default()
}

const CHALLENGE_BODY_MARKERS: &[&str] = &[
    "__cf_chl_",
    "/cdn-cgi/challenge-platform/",
    "cf-error-code\">1020",
    "https://www.google.com/recaptcha/",
];

pub(super) async fn decode_json(resp: reqwest::Response) -> Result<Value, ProviderError> {
    let body = read_body(resp).await?;
    serde_json::from_str(&body).map_err(|e| ProviderError::new(format!("malformed JSON: {e}")))
}

pub(super) fn searxng_params(query: &str, opts: &SearchOptions) -> Vec<(&'static str, String)> {
    let mut params = vec![
        ("q", effective_query(query, opts)),
        ("format", "json".to_string()),
        ("pageno", opts.page.to_string()),
    ];
    if let Some(f) = opts.freshness {
        let range = match f {
            Freshness::Day => "day",
            Freshness::Week => "week",
            Freshness::Month => "month",
            Freshness::Year => "year",
        };
        params.push(("time_range", range.to_string()));
    }
    match (&opts.language, &opts.country) {
        (Some(l), Some(c)) => params.push(("language", format!("{l}-{c}"))),
        (Some(l), None) => params.push(("language", l.clone())),
        _ => {}
    }
    if let Some(c) = opts.category {
        let name = match c {
            Category::General => "general",
            Category::News => "news",
            Category::Science => "science",
            Category::Images => "images",
            Category::Code => "it",
        };
        params.push(("categories", name.to_string()));
    }
    params
}

pub(super) fn searxng_unsupported(opts: &SearchOptions) -> Vec<String> {
    if opts.country.is_some() && opts.language.is_none() {
        return vec!["country (SearxNG only takes a locale: pass language too, e.g. language=en with country=US)".into()];
    }
    Vec::new()
}

/// Search a self-hosted SearxNG instance's JSON API. This is an
/// operator-configured local backend, not a model-supplied URL, so it
/// deliberately bypasses `validate_url`/`upgrade_url` (SSRF policing for
/// fetch targets a model chooses — a different trust boundary — and
/// `upgrade_url` would break plain-http localhost instances anyway).
/// Requires `search.formats: [html, json]` in the instance's settings.yml
/// (see `scripts/searxng/settings.yml`), since SearxNG 403s the JSON format
/// by default.
pub(super) async fn searxng_request(
    base_url: &str,
    query: &str,
    opts: &SearchOptions,
) -> Result<Value, ProviderError> {
    let url = format!("{}/search", base_url.trim_end_matches('/'));
    get_json(get_client().get(url).query(&searxng_params(query, opts))).await
}

/// Parse a SearxNG `/search?format=json` body. A body without a `results`
/// array is a broken backend, not an empty result set.
pub(super) fn parse_searxng_results(json: &Value, page: u32) -> Result<Page, String> {
    let items = json
        .get("results")
        .and_then(Value::as_array)
        .ok_or("response has no `results` array")?;
    let results: Vec<SearchResult> = items
        .iter()
        .filter(|r| r["url"].as_str().is_some_and(|u| !u.is_empty()))
        .enumerate()
        .map(|(i, r)| {
            let url = r["url"].as_str().unwrap_or_default().to_string();
            let engines = match r["engines"].as_array() {
                Some(list) => list
                    .iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect(),
                None => r["engine"].as_str().map(String::from).into_iter().collect(),
            };
            SearchResult {
                title: r["title"].as_str().unwrap_or_default().to_string(),
                snippet: r["content"].as_str().unwrap_or_default().to_string(),
                position: i + 1,
                provider: "searxng".into(),
                domain: domain_of(&url),
                published: non_empty_str(&r["publishedDate"]),
                engines,
                flagged: false,
                excerpt: None,
                unread: None,
                url,
            }
        })
        .collect();
    // SearxNG has no "more results" flag; an empty page is the end.
    let next_page = (!results.is_empty()).then_some(page + 1);
    Ok(Page { results, next_page })
}

pub(super) fn non_empty_str(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(String::from)
}

pub(super) fn brave_section(opts: &SearchOptions) -> &'static str {
    if opts.category == Some(Category::News) {
        "news"
    } else {
        "web"
    }
}

pub(super) fn brave_params(query: &str, opts: &SearchOptions) -> Vec<(&'static str, String)> {
    let mut params = vec![
        ("q", effective_query(query, opts)),
        ("count", opts.max_results.to_string()),
        ("offset", opts.page.saturating_sub(1).to_string()),
        ("result_filter", brave_section(opts).to_string()),
    ];
    if let Some(f) = opts.freshness {
        let code = match f {
            Freshness::Day => "pd",
            Freshness::Week => "pw",
            Freshness::Month => "pm",
            Freshness::Year => "py",
        };
        params.push(("freshness", code.to_string()));
    }
    if let Some(c) = &opts.country {
        params.push(("country", c.clone()));
    }
    if let Some(l) = &opts.language {
        params.push(("search_lang", l.clone()));
    }
    params
}

pub(super) fn brave_unsupported(opts: &SearchOptions) -> Vec<String> {
    let name = match opts.category {
        Some(Category::Science) => "science",
        Some(Category::Images) => "images",
        Some(Category::Code) => "code",
        _ => return Vec::new(),
    };
    vec![format!("category={name} (Brave supports general and news)")]
}

pub(super) async fn brave_request(
    endpoint: &str,
    api_key: &str,
    query: &str,
    opts: &SearchOptions,
) -> Result<Value, ProviderError> {
    let request = get_client()
        .get(endpoint)
        .header("Accept", "application/json")
        .header("X-Subscription-Token", api_key)
        .query(&brave_params(query, opts));
    get_json(request).await
}

/// Parse a Brave web-search body. Brave omits the section entirely when it
/// has no hits, so a well-formed `"type": "search"` body without it is empty.
pub(super) fn parse_brave_results(json: &Value, opts: &SearchOptions) -> Result<Page, String> {
    let section = brave_section(opts);
    let items = match json
        .get(section)
        .and_then(|s| s.get("results"))
        .and_then(Value::as_array)
    {
        Some(items) => items.as_slice(),
        None if json.get("type").and_then(Value::as_str) == Some("search") => &[],
        None => return Err(format!("response has no `{section}.results` array")),
    };
    let results: Vec<SearchResult> = items
        .iter()
        .filter(|r| r["url"].as_str().is_some_and(|u| !u.is_empty()))
        .enumerate()
        .map(|(i, r)| {
            let url = r["url"].as_str().unwrap_or_default().to_string();
            SearchResult {
                title: r["title"].as_str().unwrap_or_default().to_string(),
                snippet: r["description"].as_str().unwrap_or_default().to_string(),
                position: i + 1,
                provider: "brave".into(),
                domain: domain_of(&url),
                published: non_empty_str(&r["page_age"]).or_else(|| non_empty_str(&r["age"])),
                engines: Vec::new(),
                flagged: false,
                excerpt: None,
                unread: None,
                url,
            }
        })
        .collect();
    let more = json["query"]["more_results_available"]
        .as_bool()
        .unwrap_or(false);
    let next_page =
        (more && !results.is_empty() && opts.page < BRAVE_MAX_PAGE).then_some(opts.page + 1);
    Ok(Page { results, next_page })
}

/// Per-backend identity, time budget and cooldown policy.
pub(super) struct Backend<'a> {
    pub(super) key: &'a str,
    pub(super) label: &'static str,
    pub(super) budget: Duration,
    /// Backoff (base, cap) for a failure of the given class.
    pub(super) backoff: fn(FailureClass) -> (Duration, Duration),
}

pub(super) fn searxng_backoff(class: FailureClass) -> (Duration, Duration) {
    match class {
        FailureClass::Generic => (SEARXNG_BACKOFF_BASE, SEARXNG_BACKOFF_CAP),
        other => other.suspension(),
    }
}

pub(super) fn brave_backoff(class: FailureClass) -> (Duration, Duration) {
    match class {
        FailureClass::RateLimited => (BRAVE_RATE_LIMIT_BACKOFF_BASE, BRAVE_RATE_LIMIT_BACKOFF_CAP),
        FailureClass::Generic => (BRAVE_ERROR_BACKOFF_BASE, BRAVE_ERROR_BACKOFF_CAP),
        other => other.suspension(),
    }
}

/// Run one backend under its budget (capped by the overall deadline), record
/// the outcome in its health entry and in `attempts`, and return its page.
pub(super) async fn try_backend<Fut>(
    backend: &Backend<'_>,
    deadline: Instant,
    attempts: &mut Vec<ProviderAttempt>,
    request: impl FnOnce() -> Fut,
    parse: impl FnOnce(&Value) -> Result<Page, ProviderError>,
) -> Option<Page>
where
    Fut: Future<Output = Result<Value, ProviderError>>,
{
    let mut note = |outcome: String| {
        attempts.push(ProviderAttempt {
            provider: backend.label.into(),
            outcome: sanitize_note(&outcome),
        })
    };
    let cooling =
        with_health(backend.key, |h| h.is_cooling_down().then(|| h.skip_note())).flatten();
    if let Some(why) = cooling {
        note(format!("skipped: {why}"));
        return None;
    }
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        note("skipped: overall search deadline reached".into());
        return None;
    }
    let budget = backend.budget.min(remaining);
    let failure = match tokio::time::timeout(budget, request()).await {
        Err(_) => ProviderError::new(format!("timed out after {:.1}s", budget.as_secs_f32())),
        Ok(Err(e)) => e,
        Ok(Ok(json)) => match parse(&json) {
            Ok(page) => {
                with_health(backend.key, BackendHealth::record_success);
                super::state::save_health(backend.key, 0, None, "");
                note(format!("ok, {} results", page.results.len()));
                return Some(page);
            }
            Err(e) => ProviderError::of(e.class, format!("invalid response: {}", e.reason)),
        },
    };
    let (base, cap) = (backend.backoff)(failure.class);
    let reason = sanitize_note(&failure.reason);
    let suspension = with_health(backend.key, |h| {
        h.record_failure(base, cap);
        if let Some(asked) = failure.retry_after {
            h.unreachable_until = Some(Instant::now() + asked);
        }
        h.reason = reason.clone();
        (h.consecutive_failures, h.time_left())
    });
    if let Some((failures, left)) = suspension {
        super::state::save_health(backend.key, failures, left, &reason);
    }
    debug!(backend = backend.label, reason = %failure.reason, "web search backend failed");
    note(failure.reason);
    None
}
