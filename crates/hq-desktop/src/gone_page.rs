//! The page the HQ window shows when HQ cannot be reached at the moment it loads. Without it a
//! failed first load is a blank white window: the web app is not there yet to say anything. The
//! page is one self-contained file (no script or style from outside), says what is wrong in plain
//! words, and asks again by itself until HQ answers, then loads it.

use axum::http::{HeaderMap, header};

/// Why there is nothing to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The HQ behind the window does not answer.
    Gone,
    /// The person stopped HQ from AgentHQ on purpose.
    Stopped,
    /// AgentHQ will not send the window's sign-in to what answers: the line says why.
    Held(&'static str),
}

/// Whether a request is the window loading a page, not the page asking for data: a browser
/// navigation puts `text/html` first in `Accept`; scripts, styles and `fetch` do not.
pub fn is_page_load(headers: &HeaderMap) -> bool {
    headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.trim_start().starts_with("text/html"))
}

struct Words {
    title: &'static str,
    body: &'static str,
    next: &'static str,
}

const HELD_NEXT: &str = "Fix that, and this page opens HQ by itself.";

fn words(why: Why, phone: bool) -> Words {
    match (why, phone) {
        (Why::Stopped, _) => Words {
            title: "HQ is stopped",
            body: "You stopped HQ from the Building page.",
            next: "Choose Building in the sidebar, then This computer, and press Start HQ.",
        },
        (Why::Held(line), _) => Words {
            title: "AgentHQ is not opening HQ yet",
            body: line,
            next: HELD_NEXT,
        },
        (Why::Gone, true) => Words {
            title: "Your phone's HQ is not answering",
            body: "This window shows the HQ on your phone, and it cannot be reached right now.",
            next: "Check that the phone is on, HQ is open on it, and it is on the same network as this Mac. This page tries again by itself.",
        },
        (Why::Gone, false) => Words {
            title: "HQ is not answering",
            body: "HQ on this Mac is not running, or is still starting.",
            next: "Give it a moment. If it stays like this, choose Building in the sidebar, then This computer, and press Start HQ.",
        },
    }
}

/// The page, as HTML. Every word in it is fixed text above, never anything a request supplied.
pub fn page(why: Why, phone: bool) -> String {
    let w = words(why, phone);
    format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="color-scheme" content="light dark"><title>HQ</title>
<style>
html,body{{height:100%;margin:0}}
body{{display:flex;align-items:center;justify-content:center;font:15px/1.5 -apple-system,system-ui,sans-serif;background:#fff;color:#1c1c1e}}
@media (prefers-color-scheme:dark){{body{{background:#161618;color:#ececec}}}}
main{{max-width:30rem;padding:2rem;text-align:center}}
h1{{font-size:1.2rem;font-weight:600;margin:0 0 .5rem}}
p{{margin:.4rem 0;opacity:.85}}
.dot{{display:inline-block;width:.6rem;height:.6rem;border-radius:50%;background:#e8a317;margin-bottom:1rem;animation:p 2s ease-in-out infinite}}
@keyframes p{{50%{{opacity:.35}}}}
button{{margin-top:1rem;font:inherit;padding:.4rem 1.1rem;border-radius:.5rem;border:1px solid currentColor;background:none;color:inherit;cursor:pointer}}
#again{{font-size:.85rem;opacity:.6}}
</style></head><body><main>
<div class="dot"></div>
<h1>{title}</h1><p>{body}</p><p>{next}</p>
<button id="try" type="button">Try again now</button>
<p id="again" aria-live="polite"></p>
</main>
<script>
(function () {{
  var wait = [3, 5, 10, 20], n = 0, timer = null, left = 0;
  var note = document.getElementById('again');
  function ask() {{
    note.textContent = 'Asking HQ…';
    fetch('/api/hello', {{ cache: 'no-store' }}).then(function (r) {{
      if (r.ok && !r.headers.get('x-hq-proxy')) location.reload(); else schedule();
    }}).catch(schedule);
  }}
  function schedule() {{
    left = wait[Math.min(n++, wait.length - 1)];
    clearInterval(timer);
    timer = setInterval(function () {{
      note.textContent = 'Trying again in ' + left + ' s';
      if (left-- <= 0) {{ clearInterval(timer); ask(); }}
    }}, 1000);
  }}
  document.getElementById('try').addEventListener('click', function () {{ clearInterval(timer); n = 0; ask(); }});
  schedule();
}})();
</script></body></html>
"#,
        title = w.title,
        body = w.body,
        next = w.next
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn a_page_load_is_told_from_a_data_request() {
        let mut h = HeaderMap::new();
        h.insert(
            header::ACCEPT,
            HeaderValue::from_static("text/html,application/xhtml+xml,*/*;q=0.8"),
        );
        assert!(is_page_load(&h));
        h.insert(header::ACCEPT, HeaderValue::from_static("*/*"));
        assert!(!is_page_load(&h));
        h.insert(header::ACCEPT, HeaderValue::from_static("application/json"));
        assert!(!is_page_load(&h));
        assert!(!is_page_load(&HeaderMap::new()));
    }

    #[test]
    fn each_case_says_what_is_wrong_and_what_to_do() {
        for (why, phone) in [(Why::Gone, false), (Why::Gone, true), (Why::Stopped, false)] {
            let p = page(why, phone);
            assert!(p.contains("<h1>"), "{p}");
            assert!(p.contains("Try again now"));
            assert!(!p.contains("os error"));
        }
        assert!(page(Why::Gone, true).contains("phone"));
        assert!(page(Why::Stopped, false).contains("Start"));
    }

    #[test]
    fn a_held_port_page_carries_the_line() {
        let p = page(Why::Held("Another program holds this port."), false);
        assert!(p.contains("Another program holds this port."), "{p}");
    }

    #[test]
    fn the_page_loads_nothing_from_outside() {
        let p = page(Why::Gone, false);
        assert!(!p.contains("http://") && !p.contains("https://"));
        assert!(!p.contains("src="));
    }
}
