use super::*;
use hq_convert::ingest::page::{Page, parse_page};

pub(super) const JINA_READER_BASE: &str = "https://r.jina.ai/";
// A genuinely empty extraction (nav labels only, no real copy) vs. a real
// page that just happens to be short, like example.com's ~150-char body —
// verified against example.com live: 150ish chars extracted from 559 bytes
// of HTML, which must NOT trip this on length alone.
pub(super) const SPA_NEAR_EMPTY_TEXT_CHARS: usize = 40;
pub(super) const SPA_TEXT_TO_HTML_RATIO: f64 = 0.03;
pub(super) const SPA_MIN_HTML_BYTES_FOR_RATIO_CHECK: usize = 500;

pub(super) const METHOD_HTML: &str = "html-to-text";
pub(super) const METHOD_ARTICLE: &str = "article-extract";
pub(super) const METHOD_EMBEDDED: &str = "embedded-data";
pub(super) const METHOD_TEXT: &str = "plain-text";
pub(super) const METHOD_PDF_TEXT: &str = "pdf-text-layer";
pub(super) const METHOD_PDF_OCR: &str = "pdf-ocr";
pub(super) const METHOD_PICTURE: &str = "saved-picture";
pub(super) const METHOD_SAVED: &str = "saved-file";
pub(super) const METHOD_JINA: &str = "jina-reader";

/// A fetched page with its provenance. `content` may be truncated; the cache
/// keeps the full text.
#[derive(Debug, Clone, Serialize)]
pub struct FetchedPage {
    /// The requested URL after the https upgrade.
    pub url: String,
    /// Where the content actually came from after redirects.
    pub final_url: String,
    pub content_type: String,
    /// `article-extract`, `html-to-text`, `embedded-data`, `plain-text`, `pdf-text-layer`,
    /// `pdf-ocr`, `saved-picture`, `saved-file` or `jina-reader`.
    pub method: &'static str,
    pub content: String,
    pub total_chars: usize,
    pub truncated: bool,
    /// Partial or degraded extraction, e.g. OCR limits or a third-party render.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// The file kept in the vault, when the caller asked for one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved: Option<SavedFile>,
}

impl FetchedPage {
    pub(super) fn truncate_to(mut self, max_chars: usize) -> Self {
        if self.content.len() > max_chars {
            let boundary = self.content.floor_char_boundary(max_chars);
            self.content.truncate(boundary);
            self.truncated = true;
        }
        self
    }

    /// Keeps only the parts that hold the words looked for, up to `max` bytes, so one detail deep
    /// in a long page or PDF does not cost the whole of it. Call it on the uncut page.
    pub fn keep_matching(&mut self, find: &str, max: usize) {
        let found = super::read::matching(find, &self.content, max);
        let looked = self.content.len();
        let note = if found.matched == 0 {
            format!("none of the words in \"{find}\" are in the {looked} characters read")
        } else {
            format!(
                "showing {} of {} parts holding words from \"{find}\", out of {looked} characters",
                found.shown, found.matched
            )
        };
        self.content = if found.matched == 0 {
            String::new()
        } else {
            found.text
        };
        // Cutting is what `find` was asked to do, so no line says to fetch the rest.
        self.truncated = false;
        self.notes.push(sanitize_note(&note));
    }

    /// What to do about a page that was cut short; the full text is kept for a while, so asking
    /// again is quick.
    pub(super) fn how_to_read_the_rest(&self) -> Option<String> {
        if self.truncated && self.saved.is_some() {
            return Some(format!(
                "text cut at {} of {} characters; the whole file is at the saved path",
                self.content.len(),
                self.total_chars
            ));
        }
        self.truncated.then(|| {
            format!(
                "cut at {} of {} characters; call again with find (the words you need) or with max_chars {}",
                self.content.len(),
                self.total_chars,
                self.total_chars
            )
        })
    }

    /// The answer for a call that saved a file: `files` draws the card the owner opens it from.
    pub fn saved_reply(&self) -> Option<serde_json::Value> {
        let saved = self.saved.as_ref()?;
        let mut notes = self.notes.clone();
        notes.extend(self.how_to_read_the_rest());
        Some(serde_json::json!({
            "files": [{ "path": saved.path }],
            "saved_path": saved.path,
            "bytes": saved.bytes,
            "url": self.url,
            "final_url": self.final_url,
            "content_type": self.content_type,
            "method": self.method,
            "notes": notes,
            "content": self.content,
        }))
    }

    /// Text for agent consumption: a provenance line, the content, and a truncation marker. A saved
    /// file answers as JSON, which the chat reads to draw its card.
    pub fn to_text(&self) -> String {
        if let Some(reply) = self.saved_reply() {
            return reply.to_string();
        }
        let mut out = format!(
            "[Fetched {} | {} | extracted via {}]\n",
            self.final_url,
            if self.content_type.is_empty() {
                "unknown type"
            } else {
                &self.content_type
            },
            self.method
        );
        for note in &self.notes {
            out.push_str(&format!("[Note: {note}]\n"));
        }
        out.push('\n');
        out.push_str(&self.content);
        if let Some(rest) = self.how_to_read_the_rest() {
            out.push_str(&format!("\n\n[Content truncated: {rest}]"));
        }
        out
    }
}

/// Heuristic for "this HTML page's extracted text looks like an empty
/// client-rendered shell rather than real content" — e.g. a Next.js/React
/// SPA that only fills its DOM after JS runs, which a plain GET + HTML-to-text
/// pass never executes. Two independent signals: near-zero text regardless of
/// page size, or (only once the page is big enough for the ratio to be
/// meaningful) too little text relative to a large raw HTML payload — the
/// signature of a big JS bundle with almost no server-rendered copy. A short
/// but real page (small HTML, modest text, healthy ratio) must trip neither.
pub(super) fn looks_like_empty_spa_shell(extracted_text: &str, raw_html_len: usize) -> bool {
    let trimmed_len = extracted_text.trim().chars().count();
    if trimmed_len < SPA_NEAR_EMPTY_TEXT_CHARS {
        return true;
    }
    if raw_html_len > SPA_MIN_HTML_BYTES_FOR_RATIO_CHECK {
        let ratio = extracted_text.trim().len() as f64 / raw_html_len as f64;
        if ratio < SPA_TEXT_TO_HTML_RATIO {
            return true;
        }
    }
    false
}

/// Longest a page may take to read. Reading runs off the async workers and is abandoned past this.
const READ_TIMEOUT: Duration = Duration::from_secs(20);

/// What one HTML page held.
pub(super) struct ReadPage {
    pub(super) content: String,
    pub(super) method: &'static str,
    /// The page nests too deeply, and only what comes before that was read.
    pub(super) cut: bool,
    /// Nothing but a client-rendered shell; `content` is what little text it has.
    pub(super) shell: bool,
}

/// Main-content extraction first. A page that comes back as an empty client-rendered shell is
/// recovered from its embedded JSON-LD or framework data. The plain conversion is kept if neither
/// has anything.
pub(super) fn read_page(html: &str, base: &str) -> ReadPage {
    let Page { doc, cut } = parse_page(html);
    // The converter calls itself once for each level, so it never sees a page that was cut.
    let text = if cut {
        all_text(&doc)
    } else {
        html_to_text(html, HTML_TEXT_WIDTH)
    };
    let found = |content, method| ReadPage {
        content,
        method,
        cut,
        shell: false,
    };
    if cut || !looks_like_empty_spa_shell(&text, html.len()) {
        return match extract_article(&doc, base, text.len()) {
            Some(article) => found(article.render(), METHOD_ARTICLE),
            None => found(text, METHOD_HTML),
        };
    }
    match embedded_text(&doc) {
        Some(embedded) => found(embedded, METHOD_EMBEDDED),
        None => ReadPage {
            shell: true,
            ..found(text, METHOD_HTML)
        },
    }
}

/// Environment switch for the third-party Jina Reader fallback: it is off unless this is set to
/// `1`, `true`, `on` or `yes`, because it sends the page URL to a third party.
pub(super) const JINA_ENV: &str = "HQ_WEB_FETCH_JINA";

/// What to do about a page that only its own scripts can fill: HQ's test browser runs them. Said
/// with the two notes below, so a caller is not left to report an empty page.
const READ_WITH_SCRIPTS: &str = "To read it, run its scripts in HQ's test browser: `e2e` (or `test_browser`), `start` on its origin, `open`, then `look`. Put other addresses its files come from in `allow`.";

pub(super) fn jina_base_from_env() -> &'static str {
    jina_base(std::env::var(JINA_ENV).ok().as_deref())
}

fn jina_base(setting: Option<&str>) -> &'static str {
    let on = setting.is_some_and(|v| {
        matches!(
            v.trim().to_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        )
    });
    if on { JINA_READER_BASE } else { "" }
}

#[cfg(test)]
mod jina_tests {
    use super::*;

    #[test]
    fn jina_is_off_unless_asked_for() {
        assert_eq!(jina_base(None), "");
        assert_eq!(jina_base(Some("")), "");
        assert_eq!(jina_base(Some("0")), "");
        assert_eq!(jina_base(Some("maybe")), "");
        assert_eq!(jina_base(Some("1")), JINA_READER_BASE);
        assert_eq!(jina_base(Some(" On ")), JINA_READER_BASE);
    }
}

/// Render a URL through Jina Reader, which executes JS server-side and
/// returns markdown. No API key; only the URL is sent.
pub(super) async fn fetch_via_jina(jina_base: &str, url: &str) -> Result<String> {
    let resp = get_client()
        .get(format!("{jina_base}{url}"))
        .timeout(JINA_TIMEOUT)
        .send()
        .await?;
    if !resp.status().is_success() {
        bail!("Jina Reader returned HTTP {}", resp.status());
    }
    let bytes = read_limited(resp, MAX_BODY_BYTES).await?;
    Ok(String::from_utf8_lossy(&bytes).to_string())
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum BodyKind {
    Html,
    Pdf,
    Text,
    Binary,
}

/// What to do about a file that has no text to show.
const KEEP_HINT: &str = "To keep the file, call web_fetch again with save: true.";

/// Media types rejected from headers alone, before downloading the body.
pub(super) fn is_binary_media_type(content_type: &str) -> bool {
    ["image/", "audio/", "video/", "application/zip", "font/"]
        .iter()
        .any(|t| content_type.contains(t))
}

/// PDFs are recognised by magic bytes as well as by type, since many servers
/// label them `application/octet-stream`.
pub(super) fn classify_body(content_type: &str, body: &[u8]) -> BodyKind {
    if body.starts_with(b"%PDF-") || content_type.contains("application/pdf") {
        return BodyKind::Pdf;
    }
    if content_type.contains("text/html") || content_type.contains("application/xhtml") {
        return BodyKind::Html;
    }
    const SNIFF_BYTES: usize = 1024;
    let looks_binary = body.iter().take(SNIFF_BYTES).any(|b| *b == 0);
    if is_binary_media_type(content_type)
        || content_type.contains("application/octet-stream")
        || looks_binary
    {
        return BodyKind::Binary;
    }
    BodyKind::Text
}

/// The body as text in the character set the server or the page names. Text that names none and is
/// not UTF-8 is read as Windows-1252, as a browser does, so an old page keeps its quotes and accents.
pub(super) fn decode_text(content_type: &str, body: &[u8]) -> String {
    use encoding_rs::{Encoding, WINDOWS_1252};
    /// A page names its character set this early or not at all.
    const META_BYTES: usize = 1024;
    let named = |text: &str| {
        let at = text.find("charset=")? + "charset=".len();
        let label: String = text[at..]
            .trim_start_matches(['"', '\'', ' '])
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || "-_:.".contains(*c))
            .collect();
        Encoding::for_label(label.as_bytes())
    };
    let valid = std::str::from_utf8(body);
    if let (Ok(text), None) = (valid, named(content_type)) {
        return text.trim_start_matches('\u{feff}').to_string();
    }
    let head = String::from_utf8_lossy(&body[..body.len().min(META_BYTES)]).to_ascii_lowercase();
    let encoding = named(content_type)
        .or_else(|| named(&head))
        .unwrap_or(WINDOWS_1252);
    // `decode` lets a byte order mark overrule the label.
    encoding.decode(body).0.into_owned()
}

/// Read a body without ever buffering more than `limit` bytes.
pub(crate) async fn read_limited(mut resp: reqwest::Response, limit: usize) -> Result<Vec<u8>> {
    if let Some(len) = resp.content_length()
        && len as usize > limit
    {
        bail!("Response body too large: {len} bytes (limit: {limit} bytes)");
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if buf.len() + chunk.len() > limit {
            bail!("Response body too large: over {limit} bytes");
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

/// Extract text from PDF bytes via `hq-convert`: the text layer first, OCR
/// when that comes back empty (a scanned PDF).
pub(super) async fn extract_pdf(bytes: &[u8]) -> Result<(String, &'static str)> {
    let path = std::env::temp_dir().join(format!("hq-web-fetch-{}.pdf", uuid::Uuid::new_v4()));
    tokio::fs::write(&path, bytes).await?;
    let result = extract_pdf_file(&path).await;
    let _ = tokio::fs::remove_file(&path).await;
    result
}

pub(super) async fn extract_pdf_file(path: &Path) -> Result<(String, &'static str)> {
    use hq_convert::{InboundConverter, OcrEngine};

    let text_layer = match InboundConverter::new() {
        Ok(converter) => tokio::time::timeout(PDF_TEXT_TIMEOUT, converter.convert(path))
            .await
            .ok()
            .and_then(Result::ok),
        Err(_) => None,
    };
    if let Some(text) = text_layer.filter(|t| t.trim().chars().count() >= MIN_PDF_TEXT_CHARS) {
        return Ok((text, METHOD_PDF_TEXT));
    }
    match tokio::time::timeout(PDF_OCR_TIMEOUT, OcrEngine::extract_pdf(path)).await {
        Err(_) => bail!(
            "PDF has no text layer and OCR timed out after {}s",
            PDF_OCR_TIMEOUT.as_secs()
        ),
        Ok(Ok(text)) if !text.trim().is_empty() => Ok((text, METHOD_PDF_OCR)),
        Ok(Ok(_)) => bail!("PDF has no extractable text, even after OCR"),
        Ok(Err(e)) => bail!("PDF has no text layer and OCR is unavailable on this host: {e}"),
    }
}

/// Fetch a URL and return its text with provenance.
/// Caches results for 15 minutes. Auto-upgrades HTTP to HTTPS. A picture is kept by `keeper`.
pub async fn web_fetch(
    url: &str,
    max_chars: usize,
    keeper: Option<&Keeper>,
) -> Result<FetchedPage> {
    let url = upgrade_url(url);
    validate_url(&url)?;

    if let Some(cached) = cache_get(&url) {
        debug!(url = %url, "web_fetch cache hit");
        return Ok(cached.truncate_to(max_chars));
    }

    let fetcher = Fetcher {
        client: &FETCH_CLIENT,
        timeout: FETCH_TIMEOUT,
        jina_base: jina_base_from_env(),
        keeper: keeper.cloned(),
    };
    let page = fetcher.fetch(&url).await?;
    cache_put(&url, &page);
    Ok(page.truncate_to(max_chars))
}

/// Keeps the file at a URL in the vault, whatever its type, and returns what can be read of it.
/// Never cached: asking again fetches again.
pub async fn web_save(url: &str, max_chars: usize, keeper: &Keeper) -> Result<FetchedPage> {
    let url = upgrade_url(url);
    validate_url(&url)?;
    let fetcher = Fetcher {
        client: &DOWNLOAD_CLIENT,
        timeout: DOWNLOAD_TIMEOUT,
        jina_base: jina_base_from_env(),
        keeper: Some(keeper.clone()),
    };
    Ok(fetcher.keep(&url).await?.truncate_to(max_chars))
}

/// Like [`web_fetch`], but never through the third-party render fallback: a link the owner shared
/// from another app can be private, and it should go nowhere but the site it names.
pub async fn web_fetch_direct(url: &str, max_chars: usize) -> Result<FetchedPage> {
    let url = upgrade_url(url);
    validate_url(&url)?;
    let fetcher = Fetcher {
        client: &FETCH_CLIENT,
        timeout: FETCH_TIMEOUT,
        jina_base: "",
        keeper: None,
    };
    Ok(fetcher.fetch(&url).await?.truncate_to(max_chars))
}

/// Where an uncached fetch goes. Tests point it at local servers.
pub(super) struct Fetcher<'a> {
    pub(super) client: &'a Client,
    /// Must match the timeout `client` was built with; only used in error text.
    pub(super) timeout: Duration,
    /// Empty disables the Jina fallback.
    pub(super) jina_base: &'a str,
    /// Where files are saved; `None` saves nothing and refuses pictures.
    pub(super) keeper: Option<Keeper>,
}

/// A successful answer, its body not yet read.
pub(super) struct Answer {
    pub(super) response: reqwest::Response,
    pub(super) final_url: String,
    pub(super) content_type: String,
}

/// reqwest's `Display` for a redirect error drops the policy's reason
/// ("redirect blocked: ..."), which only survives in the source chain.
pub(super) fn error_chain(e: &reqwest::Error) -> String {
    let mut text = e.to_string();
    let mut source = std::error::Error::source(e);
    while let Some(cause) = source {
        text.push_str(&format!(": {cause}"));
        source = cause.source();
    }
    text
}

impl Fetcher<'_> {
    pub(super) async fn get(&self, url: &str) -> Result<Answer> {
        debug!(url = %url, "fetching web page");
        let response = self.client.get(url).send().await.map_err(|e| {
            if e.is_timeout() {
                anyhow::anyhow!(
                    "Timed out after {}s fetching {url}",
                    self.timeout.as_secs_f32()
                )
            } else {
                let hint = if e.is_connect() && url.starts_with("https://") {
                    " (web_fetch always uses https, and this site may not offer it)"
                } else {
                    ""
                };
                anyhow::anyhow!("Fetch failed for {url}: {}{hint}", error_chain(&e))
            }
        })?;
        let status = response.status();
        if !status.is_success() {
            bail!("HTTP {} for {}", status, url);
        }
        let final_url = response.url().to_string();
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_lowercase();
        Ok(Answer {
            response,
            final_url,
            content_type,
        })
    }

    pub(super) async fn fetch(&self, url: &str) -> Result<FetchedPage> {
        let Answer {
            response,
            final_url,
            content_type,
        } = self.get(url).await?;
        let picture = content_type.starts_with("image/");
        if is_binary_media_type(&content_type) && !(picture && self.keeper.is_some()) {
            bail!("Cannot extract text from binary content type: {content_type}. {KEEP_HINT}");
        }

        let bytes = read_limited(response, MAX_BODY_BYTES).await?;
        if picture && let Some(keeper) = &self.keeper {
            let saved = keeper.picture(&final_url, &bytes).await?;
            let content = format!(
                "A picture ({} bytes), saved in the vault as {saved}. look_at_image shows it; brand_assets_add with from files it as a brand's logo.",
                bytes.len()
            );
            return Ok(FetchedPage {
                url: url.to_string(),
                final_url,
                content_type,
                method: METHOD_PICTURE,
                total_chars: content.len(),
                content,
                truncated: false,
                notes: Vec::new(),
                saved: None,
            });
        }
        self.page(url, final_url, content_type, &bytes).await
    }

    /// The page in `bytes`, read and cleaned.
    pub(super) async fn page(
        &self,
        url: &str,
        final_url: String,
        content_type: String,
        bytes: &[u8],
    ) -> Result<FetchedPage> {
        let mut notes = Vec::new();
        let (text, method) = self
            .extract(url, &final_url, &content_type, bytes, &mut notes)
            .await?;
        // Hidden characters in page text are a known way to smuggle instructions
        // past a human reader; the visible text is unchanged.
        let text = strip_invisible(&text);
        if text.trim().is_empty() {
            notes.push("extraction produced no text".into());
        }
        Ok(FetchedPage {
            url: url.to_string(),
            final_url,
            content_type,
            method,
            total_chars: text.len(),
            content: text,
            truncated: false,
            notes,
            saved: None,
        })
    }

    pub(super) async fn extract(
        &self,
        url: &str,
        final_url: &str,
        content_type: &str,
        bytes: &[u8],
        notes: &mut Vec<String>,
    ) -> Result<(String, &'static str)> {
        match classify_body(content_type, bytes) {
            BodyKind::Binary => bail!(
                "Cannot extract text from binary content ({}). {KEEP_HINT}",
                if content_type.is_empty() {
                    "no content type"
                } else {
                    content_type
                }
            ),
            BodyKind::Pdf => {
                let (text, method) = extract_pdf(bytes).await?;
                if method == METHOD_PDF_OCR {
                    notes.push("scanned PDF read with OCR; only the first pages are covered and text may contain recognition errors".into());
                }
                Ok((text, method))
            }
            BodyKind::Text => Ok((decode_text(content_type, bytes), METHOD_TEXT)),
            BodyKind::Html => {
                let html = decode_text(content_type, bytes);
                Ok(self.extract_html(url, final_url, html, notes).await)
            }
        }
    }

    /// Reads the page itself, then through Jina Reader if it is only a client-rendered shell and
    /// that is enabled; the original text is kept if neither has anything.
    async fn extract_html(
        &self,
        url: &str,
        final_url: &str,
        html: String,
        notes: &mut Vec<String>,
    ) -> (String, &'static str) {
        let base = final_url.to_string();
        // A page that trips the parser is not read; it does not end HQ.
        let reading = tokio::task::spawn_blocking(move || {
            hq_panics::guarded(move || read_page(&html, &base))
        });
        let Ok(Ok(page)) = tokio::time::timeout(READ_TIMEOUT, reading).await else {
            notes.push("this page could not be read: its HTML is too large or too tangled".into());
            return (String::new(), METHOD_HTML);
        };
        if page.cut {
            notes.push("the page nests thousands of elements inside each other and was read only up to there, so text may be missing".into());
        }
        if page.method == METHOD_EMBEDDED {
            notes.push("page is client-rendered; text recovered from the data embedded in its HTML, so it may be a summary rather than the full page".into());
        }
        let text = page.content;
        if !page.shell {
            return (text, page.method);
        }
        if self.jina_base.is_empty() {
            notes.push("page looks client-rendered and the Jina Reader fallback is disabled; text may be incomplete".into());
            notes.push(READ_WITH_SCRIPTS.into());
            return (text, METHOD_HTML);
        }
        debug!(url = %url, "web_fetch looks like an empty SPA shell, trying Jina Reader");
        match fetch_via_jina(self.jina_base, final_url).await {
            Ok(jina) if !jina.trim().is_empty() => {
                notes.push("page rendered by the third-party Jina Reader (r.jina.ai), which received only the URL".into());
                (jina, METHOD_JINA)
            }
            Ok(_) | Err(_) => {
                notes.push("page looks client-rendered and Jina Reader could not render it; text may be incomplete".into());
                notes.push(READ_WITH_SCRIPTS.into());
                (text, METHOD_HTML)
            }
        }
    }
}

/// Auto-upgrade http:// to https:// for safety.
pub(super) fn upgrade_url(url: &str) -> String {
    if let Some(stripped) = url.strip_prefix("http://") {
        format!("https://{}", stripped)
    } else {
        url.to_string()
    }
}

/// Convert HTML to readable plain text.
pub fn html_to_text(html: &str, width: usize) -> String {
    html2text::from_read(html.as_bytes(), width).unwrap_or_else(|_| html.to_string())
}
