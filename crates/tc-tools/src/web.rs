//! Fetching a web page as readable text.
//!
//! The tool reaches the network, so every call is confirmed by a human before it
//! runs (`Effect::Fetch`). That is also why it can stay small: the user has seen
//! the exact URL before any bytes are transferred.
//!
//! The HTML is reduced to text — scripts, styles and tags removed, common
//! entities decoded — because raw markup costs tokens and teaches the model
//! nothing. Addresses on the local machine and the cloud metadata range are
//! refused outright so a fetched page cannot talk the agent into probing the
//! host's own network.

use std::time::Duration;

use crate::{Effect, Tool, ToolContext, ToolError, required_str};

/// Cap on the response body that is read, in bytes.
const MAX_BYTES: usize = 2_000_000;

/// Default cap on the text returned to the model, in characters.
const DEFAULT_MAX_CHARS: usize = 20_000;

/// Long enough for a slow page, short enough not to feel hung.
const TIMEOUT: Duration = Duration::from_secs(20);

/// Fetches a URL and returns its readable text.
#[derive(Debug)]
pub struct WebFetch;

#[async_trait::async_trait]
impl Tool for WebFetch {
    fn name(&self) -> &'static str {
        "webfetch"
    }

    fn description(&self) -> &'static str {
        "Fetch a public http(s) URL and return its readable text. HTML is stripped \
         to plain text. Every call is confirmed by the user before the request is made."
    }

    fn input_schema(&self) -> serde_json::Value {
        serde_json::json!({
            "type": "object",
            "properties": {
                "url": {
                    "type": "string",
                    "description": "Absolute http:// or https:// URL to fetch",
                },
                "max_chars": {
                    "type": "integer",
                    "minimum": 500,
                    "description": "Maximum characters of text to return (default 20000)",
                },
            },
            "required": ["url"],
        })
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn preview(
        &self,
        input: serde_json::Value,
        _ctx: &ToolContext,
    ) -> Result<Effect, ToolError> {
        let url = required_str(&input, self.name(), "url")?;
        let parsed = validate_url(&url, self.name())?;
        Ok(Effect::Fetch { url: parsed.to_string() })
    }

    async fn run(&self, input: serde_json::Value, ctx: &ToolContext) -> Result<String, ToolError> {
        let requested = required_str(&input, self.name(), "url")?;
        let url = validate_url(&requested, self.name())?;
        let max_chars = input
            .get("max_chars")
            .and_then(serde_json::Value::as_u64)
            .and_then(|value| usize::try_from(value).ok())
            .unwrap_or(DEFAULT_MAX_CHARS)
            .clamp(500, 200_000);

        let client = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .user_agent(concat!("truecode/", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()
            .map_err(|err| invalid(&requested, format!("could not build an HTTP client: {err}")))?;

        let response = client.get(url.clone()).send().await.map_err(|err| {
            // Timeouts and DNS failures are the common cases; say which one.
            let reason =
                if err.is_timeout() { "the request timed out".to_owned() } else { err.to_string() };
            invalid(&requested, format!("fetch failed: {reason}"))
        })?;

        let status = response.status();
        if !status.is_success() {
            return Err(invalid(
                &requested,
                format!("the server answered {} — only 2xx responses are read", status.as_u16()),
            ));
        }

        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_lowercase();

        let bytes = response.bytes().await.map_err(|err| {
            invalid(&requested, format!("could not read the response body: {err}"))
        })?;
        if bytes.len() > MAX_BYTES {
            return Err(invalid(
                &requested,
                format!("the response is larger than {MAX_BYTES} bytes — fetch something smaller"),
            ));
        }

        if crate::labs::enabled(ctx.root(), "net-ledger") {
            crate::labs::record_network(ctx.root(), "fetch", url.as_str(), bytes.len());
        }
        let raw = String::from_utf8_lossy(&bytes);
        let is_html = content_type.contains("html") || looks_like_html(&raw);
        let text = if is_html { html_to_text(&raw) } else { raw.into_owned() };

        let text = clip_chars(text.trim(), max_chars);
        let header = format!("URL: {url}\n\n");
        Ok(ctx.truncate(format!("{header}{text}")))
    }
}

/// Checks that a URL is an absolute public http(s) address.
fn validate_url(raw: &str, tool: &str) -> Result<reqwest::Url, ToolError> {
    let url = reqwest::Url::parse(raw.trim())
        .map_err(|err| invalid(raw, format!("not a valid URL: {err}")))?;

    if !matches!(url.scheme(), "http" | "https") {
        return Err(invalid(
            raw,
            format!(
                "`{}` is not allowed — only http:// and https:// URLs can be fetched",
                url.scheme()
            ),
        ));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid(raw, "URLs with credentials are not fetched".to_owned()));
    }
    let Some(host) = url.host_str() else {
        return Err(invalid(raw, "the URL has no host".to_owned()));
    };
    let host = host.trim_matches(['[', ']']).to_lowercase();

    let last_label = host.rsplit('.').next().unwrap_or("");
    let private = last_label == "localhost"
        || last_label == "local"
        || last_label == "internal"
        || host == "metadata.google.internal"
        || host.starts_with("127.")
        || host.starts_with("10.")
        || host.starts_with("192.168.")
        || host == "0.0.0.0"
        || host == "::1"
        || host.starts_with("169.254.")
        || is_private_172(&host);

    if private {
        return Err(invalid(
            raw,
            format!("`{host}` is a local or private address; webfetch only reads public pages"),
        ));
    }

    let _ = tool;
    Ok(url)
}

/// `172.16.0.0/12`.
fn is_private_172(host: &str) -> bool {
    host.strip_prefix("172.")
        .and_then(|rest| rest.split('.').next())
        .and_then(|octet| octet.parse::<u8>().ok())
        .is_some_and(|octet| (16..=31).contains(&octet))
}

/// Whether a body without a useful content type is still HTML.
fn looks_like_html(raw: &str) -> bool {
    let start = raw.trim_start().to_lowercase();
    start.starts_with("<!doctype html") || start.starts_with("<html")
}

/// Reduces HTML to plain text.
///
/// Not a parser: a parser would be a dependency and a security surface for a
/// job that is allowed to be approximate. What it must get right is that script
/// and style bodies never reach the model and that block elements become line
/// breaks instead of running together.
#[must_use]
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let lower = html.to_lowercase();
    let bytes = html.as_bytes();
    let mut i = 0usize;
    let mut skip_until: Option<&str> = None;

    while i < bytes.len() {
        if let Some(tag) = skip_until {
            if let Some(end) = lower[i..].find(tag) {
                i += end + tag.len();
                skip_until = None;
            } else {
                break;
            }
            continue;
        }

        if bytes[i] == b'<' {
            for (open, close) in
                [("<script", "</script>"), ("<style", "</style>"), ("<noscript", "</noscript>")]
            {
                if lower[i..].starts_with(open) {
                    skip_until = Some(close);
                    break;
                }
            }
            if skip_until.is_some() {
                continue;
            }
            if let Some(end) = html[i..].find('>') {
                let tag = &lower[i..=i + end];
                if tag.starts_with("</p")
                    || tag.starts_with("</div")
                    || tag.starts_with("</li")
                    || tag.starts_with("</h")
                    || tag.starts_with("</tr")
                    || tag.starts_with("</section")
                    || tag.starts_with("</article")
                    || tag.starts_with("<br")
                    || tag.starts_with("<hr")
                {
                    out.push('\n');
                }
                i += end + 1;
                continue;
            }
        }

        let ch = html[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }

    let decoded = decode_entities(&out);
    collapse_whitespace(&decoded)
}

/// Decodes the handful of entities that actually appear in page text.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        let Some(end) = rest.find(';').filter(|end| *end <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..end];
        let replacement = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" => Some('\''),
            "nbsp" => Some(' '),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16).ok().and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => {
                entity[1..].parse::<u32>().ok().and_then(char::from_u32)
            }
            _ => None,
        };
        if let Some(ch) = replacement {
            out.push(ch);
            rest = &rest[end + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Collapses runs of blank lines and trailing spaces.
fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = 0usize;
    for line in text.lines() {
        let trimmed = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if trimmed.is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(&trimmed);
        out.push('\n');
    }
    out
}

/// Keeps at most `max` characters and marks the cut.
fn clip_chars(text: &str, max: usize) -> String {
    let mut iter = text.char_indices();
    if let Some((index, _)) = iter.nth(max) {
        format!("{}\n\n[truncated at {max} characters]", &text[..index])
    } else {
        text.to_owned()
    }
}

/// Builds an invalid-argument error for this tool.
fn invalid(raw: &str, detail: String) -> ToolError {
    let _ = raw;
    ToolError::InvalidInput { tool: "webfetch".to_owned(), detail }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_and_styles_never_reach_the_model() {
        let html = "<html><head><style>body{color:red}</style></head>\
                    <body><p>Hello</p><script>alert('x')</script><p>World</p></body></html>";
        let text = html_to_text(html);
        assert!(text.contains("Hello"));
        assert!(text.contains("World"));
        assert!(!text.contains("alert"));
        assert!(!text.contains("color:red"));
    }

    #[test]
    fn block_elements_become_line_breaks_and_entities_are_decoded() {
        let text = html_to_text("<p>Tom &amp; Jerry</p><p>1 &lt; 2&nbsp;&nbsp;ok</p>");
        let lines: Vec<&str> = text.lines().filter(|line| !line.is_empty()).collect();
        assert_eq!(lines, vec!["Tom & Jerry", "1 < 2 ok"]);
    }

    #[test]
    fn numeric_entities_are_decoded() {
        assert_eq!(decode_entities("&#65;&#x42;"), "AB");
    }

    #[test]
    fn local_and_private_addresses_are_refused() {
        for url in [
            "http://localhost:8080/x",
            "http://127.0.0.1/",
            "http://10.0.0.5/admin",
            "http://192.168.1.1/",
            "http://172.20.10.1/",
            "http://169.254.169.254/latest/meta-data/",
            "http://[::1]/",
        ] {
            assert!(validate_url(url, "webfetch").is_err(), "{url} must be refused");
        }
    }

    #[test]
    fn file_urls_and_credentials_are_refused() {
        assert!(validate_url("file:///etc/passwd", "webfetch").is_err());
        assert!(validate_url("https://user:pass@example.com/", "webfetch").is_err());
    }

    #[test]
    fn a_public_url_is_accepted() {
        assert!(validate_url("https://example.com/docs?q=1", "webfetch").is_ok());
    }

    #[test]
    fn clipping_respects_character_boundaries() {
        let clipped = clip_chars("äöüäöü", 4);
        assert!(clipped.starts_with("äöüä"));
        assert!(clipped.contains("truncated"));
    }
}
