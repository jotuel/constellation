use cosmic::iced::widget::image;
use reqwest::Client;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, LazyLock};
use url::{Host, Url};

const MAX_IMAGE_BYTES: usize = 5 * 1024 * 1024;
const MAX_HTML_BYTES: usize = 512 * 1024;

static OG_CLIENT: LazyLock<Option<Client>> = LazyLock::new(build_og_client);

/// Returns `true` if `ip` is a globally routable public IP address.
/// Rejects loopback, private, link-local, CGNAT, multicast, unspecified,
/// broadcast, documentation, and IPv4-mapped non-public addresses.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    let is_cgnat = a == 100 && (b & 0b1100_0000) == 64; // 100.64.0.0/10
    let is_benchmark = a == 198 && (b == 18 || b == 19); // 198.18.0.0/15
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_cgnat
        || is_benchmark
        || a == 0)
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_ipv4(v4);
    }
    let seg0 = ip.segments()[0];
    let is_unique_local = (seg0 & 0xfe00) == 0xfc00; // fc00::/7
    let is_unicast_link_local = (seg0 & 0xffc0) == 0xfe80; // fe80::/10
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_unique_local
        || is_unicast_link_local)
}

/// Validates that a URL is an `http`/`https` URL targeting a public host
/// (rejecting `localhost`, `.local`, `.internal`, and non-public IP literals).
pub fn is_safe_public_url(url: &Url) -> bool {
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    match url.host() {
        Some(Host::Ipv4(ip)) => is_public_ipv4(ip),
        Some(Host::Ipv6(ip)) => is_public_ipv6(ip),
        Some(Host::Domain(domain)) => {
            let lower = domain.trim_end_matches('.').to_ascii_lowercase();
            !lower.is_empty()
                && lower != "localhost"
                && !lower.ends_with(".localhost")
                && !lower.ends_with(".local")
                && !lower.ends_with(".internal")
        }
        None => false,
    }
}

/// Verifies both the URL syntax/host and (in non-test builds) that its
/// resolved DNS addresses are all public IPs.
async fn verify_public_target(url: &Url) -> bool {
    if cfg!(test) {
        return matches!(url.scheme(), "http" | "https") && url.host_str().is_some();
    }
    if !is_safe_public_url(url) {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let port = url.port_or_known_default().unwrap_or(443);
    let Ok(addrs) = tokio::net::lookup_host((host, port)).await else {
        return false;
    };
    let mut saw_any = false;
    for addr in addrs {
        saw_any = true;
        if !is_public_ip(addr.ip()) {
            return false;
        }
    }
    saw_any
}

/// Reads an HTTP response body incrementally up to `max_bytes`.
///
/// When `reject_if_larger` is `true`, returns `None` if `Content-Length` or
/// streamed bytes exceed `max_bytes`. When `false`, stops reading once
/// `max_bytes` have been collected and returns the prefix.
async fn read_bounded_bytes(
    mut response: reqwest::Response,
    max_bytes: usize,
    reject_if_larger: bool,
) -> Option<Vec<u8>> {
    if reject_if_larger
        && let Some(len) = response.content_length()
        && len > max_bytes as u64
    {
        return None;
    }

    let initial_cap = response
        .content_length()
        .map(|l| (l as usize).min(max_bytes))
        .unwrap_or(0)
        .min(64 * 1024);
    let mut buf = Vec::with_capacity(initial_cap);

    while let Some(chunk) = response.chunk().await.ok()? {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            if reject_if_larger {
                return None;
            }
            let remaining = max_bytes - buf.len();
            buf.extend_from_slice(&chunk[..remaining]);
            break;
        }
        buf.extend_from_slice(&chunk);
        if !reject_if_larger && buf.len() >= max_bytes {
            break;
        }
    }
    Some(buf)
}

#[derive(Clone, Debug, PartialEq)]
pub struct OgPreview {
    pub url: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub site_name: Option<String>,
    pub domain: String,
    pub image_url: Option<String>,
    pub image: Option<image::Handle>,
}

#[derive(Clone, Debug)]
pub enum OgState {
    Pending,
    Loaded(Arc<OgPreview>),
    Failed,
}
#[derive(Clone, Debug, PartialEq)]
pub struct HomeserverPreviewMeta {
    pub url: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub site_name: Option<String>,
    pub domain: String,
    pub image_url: Option<String>,
}

/// Parses the JSON response returned by a Matrix homeserver URL preview endpoint
/// (`/_matrix/client/v1/media/preview_url` or `/_matrix/media/v3/preview_url`).
///
/// Extracts `og:title`, `og:description`, `og:site_name`, and `og:image` from the
/// OpenGraph-like JSON dictionary returned by the homeserver.
///
/// Returns `None` if the input is not valid JSON, if the URL is not http/https,
/// or if all OpenGraph fields (`og:title`, `og:description`, `og:image`) are missing.
pub fn parse_homeserver_preview_meta(
    url_str: &str,
    json_str: &str,
) -> Option<HomeserverPreviewMeta> {
    let parsed_url = Url::parse(url_str).ok()?;
    if !matches!(parsed_url.scheme(), "http" | "https") {
        return None;
    }
    let domain = parsed_url.host_str()?.to_string();

    let json: serde_json::Value = serde_json::from_str(json_str).ok()?;
    if !json.is_object() {
        return None;
    }

    let title = json
        .get("og:title")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let description = json
        .get("og:description")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let site_name = json
        .get("og:site_name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let image_url = json
        .get("og:image")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if title.is_none() && description.is_none() && image_url.is_none() {
        return None;
    }

    Some(HomeserverPreviewMeta {
        url: url_str.to_string(),
        title,
        description,
        site_name,
        domain,
        image_url,
    })
}

/// Fetches a rich URL preview, attempting to use the Matrix homeserver endpoint
/// first when a [`crate::matrix::MatrixEngine`] is available, and falling back to
/// direct client-side OpenGraph fetching if the homeserver does not return a
/// preview or encounters an error.
pub async fn fetch_preview(
    url: String,
    matrix: Option<crate::matrix::MatrixEngine>,
) -> Option<OgPreview> {
    if let Some(matrix) = matrix {
        match matrix.get_media_preview(&url).await {
            Ok(Some(preview)) => return Some(preview),
            Ok(None) => {
                tracing::debug!(
                    "Homeserver returned empty preview for {url}, falling back to direct fetch"
                );
            }
            Err(err) => {
                tracing::debug!(
                    "Homeserver preview failed for {url}: {err}, falling back to direct fetch"
                );
            }
        }
    }
    fetch_og_preview(url).await
}

pub async fn fetch_image_handle_url(img_url: &str) -> Option<image::Handle> {
    let client = OG_CLIENT.as_ref()?;
    fetch_image_handle(client, img_url).await
}

/// Extracted metadata from OpenGraph tags or HTML fallback elements.
#[derive(Debug, PartialEq, Clone)]
pub struct ParsedOgMeta {
    pub title: Option<String>,
    pub description: Option<String>,
    pub site_name: Option<String>,
    pub image_url: Option<String>,
}

/// Constructs and configures the shared HTTP client with standard browser headers,
/// redirect validation, and timeout settings.
fn build_og_client() -> Option<Client> {
    let mut default_headers = reqwest::header::HeaderMap::new();
    default_headers.insert(
        reqwest::header::ACCEPT,
        reqwest::header::HeaderValue::from_static(
            "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8",
        ),
    );
    default_headers.insert(
        reqwest::header::ACCEPT_LANGUAGE,
        reqwest::header::HeaderValue::from_static("en-US,en;q=0.9"),
    );

    let redirect_policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            attempt.stop()
        } else if !cfg!(test) && !is_safe_public_url(attempt.url()) {
            attempt.error("redirect to non-public URL blocked")
        } else {
            attempt.follow()
        }
    });

    Client::builder()
        .timeout(std::time::Duration::from_secs(8))
        .user_agent("Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0")
        .default_headers(default_headers)
        .redirect(redirect_policy)
        .https_only(!cfg!(test))
        .build()
        .ok()
}

/// Checks whether the HTTP response represents a direct image payload based on
/// `Content-Type` header or file extension in the URL path.
fn is_direct_image_response(content_type: &str, path: &str) -> bool {
    let path_lower = path.to_lowercase();
    content_type.starts_with("image/")
        || path_lower.ends_with(".png")
        || path_lower.ends_with(".jpg")
        || path_lower.ends_with(".jpeg")
        || path_lower.ends_with(".gif")
        || path_lower.ends_with(".webp")
        || path_lower.ends_with(".svg")
        || path_lower.ends_with(".avif")
}

/// Generates an [`OgPreview`] directly from an image HTTP response.
async fn fetch_direct_image_preview(
    url_str: String,
    domain: String,
    parsed_url: &Url,
    response: reqwest::Response,
) -> Option<OgPreview> {
    let bytes = read_bounded_bytes(response, MAX_IMAGE_BYTES, true).await?;
    let filename = parsed_url
        .path_segments()
        .and_then(|mut s| s.next_back())
        .filter(|s| !s.is_empty())
        .unwrap_or(&domain)
        .to_string();

    let image = Some(image::Handle::from_bytes(bytes));
    Some(OgPreview {
        url: url_str.clone(),
        title: Some(filename),
        description: None,
        site_name: Some(domain.clone()),
        domain,
        image_url: Some(url_str),
        image,
    })
}

/// Extracts metadata (title, description, site_name, image_url) from an HTML string,
/// using `<meta property="og:*">` tags first, falling back to `<title>` and `<meta name="description">`,
/// and resolving relative image URLs against the base `parsed_url`.
pub fn extract_og_preview_meta(html: &str, parsed_url: &Url) -> Option<ParsedOgMeta> {
    let (mut title, description, site_name, raw_image_url) = parse_og_meta(html);

    if title.is_none() {
        title = parse_title_tag(html);
    }

    let description = description.or_else(|| parse_meta_description(html));

    if title.is_none() && description.is_none() && raw_image_url.is_none() {
        return None;
    }

    let image_url =
        raw_image_url.and_then(|img_rel| parsed_url.join(&img_rel).ok().map(|u| u.to_string()));

    Some(ParsedOgMeta {
        title,
        description,
        site_name,
        image_url,
    })
}

pub async fn fetch_og_preview(url_str: String) -> Option<OgPreview> {
    let parsed_url = Url::parse(&url_str).ok()?;
    if !verify_public_target(&parsed_url).await {
        return None;
    }
    let domain = parsed_url.host_str()?.to_string();

    let client = OG_CLIENT.as_ref()?;

    let response = client.get(&url_str).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }

    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();

    if is_direct_image_response(&content_type, parsed_url.path()) {
        return fetch_direct_image_preview(url_str, domain, &parsed_url, response).await;
    }

    let bytes = read_bounded_bytes(response, MAX_HTML_BYTES, false).await?;
    let html_str = String::from_utf8_lossy(&bytes);

    let meta = extract_og_preview_meta(&html_str, &parsed_url)?;

    let image = if let Some(img_url) = &meta.image_url {
        fetch_image_handle(client, img_url).await
    } else {
        None
    };

    Some(OgPreview {
        url: url_str,
        title: meta.title,
        description: meta.description,
        site_name: meta.site_name,
        domain,
        image_url: meta.image_url,
        image,
    })
}

async fn fetch_image_handle(client: &Client, img_url: &str) -> Option<image::Handle> {
    let parsed = Url::parse(img_url).ok()?;
    if !verify_public_target(&parsed).await {
        return None;
    }
    let resp = client.get(img_url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = read_bounded_bytes(resp, MAX_IMAGE_BYTES, true).await?;
    Some(image::Handle::from_bytes(bytes))
}

pub fn parse_og_meta(
    html: &str,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    let mut title = None;
    let mut description = None;
    let mut site_name = None;
    let mut image = None;

    let mut cursor = html;
    while let Some(start_idx) = find_insensitive(cursor, "<meta") {
        let tag_slice = &cursor[start_idx..];
        let end_idx = match tag_slice.find('>') {
            Some(i) => i,
            None => break,
        };
        let meta_tag = &tag_slice[..end_idx];

        let prop = get_attribute_value(meta_tag, "property")
            .or_else(|| get_attribute_value(meta_tag, "name"));
        let content = get_attribute_value(meta_tag, "content");

        if let (Some(p), Some(c)) = (prop, content) {
            let p_lower = p.to_lowercase();
            let decoded_content = decode_html_entities(&c);
            if !decoded_content.trim().is_empty() {
                match p_lower.as_str() {
                    "og:title" if title.is_none() => title = Some(decoded_content),
                    "og:description" if description.is_none() => {
                        description = Some(decoded_content)
                    }
                    "og:site_name" if site_name.is_none() => site_name = Some(decoded_content),
                    "og:image" | "og:image:src" if image.is_none() => {
                        image = Some(decoded_content);
                    }
                    _ => {}
                }
            }
        }

        cursor = &tag_slice[end_idx + 1..];
    }

    (title, description, site_name, image)
}

pub fn parse_meta_description(html: &str) -> Option<String> {
    let mut cursor = html;
    while let Some(start_idx) = find_insensitive(cursor, "<meta") {
        let tag_slice = &cursor[start_idx..];
        let end_idx = match tag_slice.find('>') {
            Some(i) => i,
            None => break,
        };
        let meta_tag = &tag_slice[..end_idx];

        let name = get_attribute_value(meta_tag, "name")
            .or_else(|| get_attribute_value(meta_tag, "property"));
        let content = get_attribute_value(meta_tag, "content");

        if let (Some(n), Some(c)) = (name, content)
            && n.eq_ignore_ascii_case("description")
        {
            let decoded = decode_html_entities(&c);
            if !decoded.trim().is_empty() {
                return Some(decoded);
            }
        }
        cursor = &tag_slice[end_idx + 1..];
    }
    None
}

pub fn parse_title_tag(html: &str) -> Option<String> {
    let start_idx = find_insensitive(html, "<title")?;
    let tag_slice = &html[start_idx..];
    let open_end = tag_slice.find('>')?;
    let content_start = open_end + 1;
    let close_idx = find_insensitive(&tag_slice[content_start..], "</title")?;
    let raw_title = &tag_slice[content_start..content_start + close_idx];
    let decoded = decode_html_entities(raw_title.trim());
    if decoded.is_empty() {
        None
    } else {
        Some(decoded)
    }
}

fn find_insensitive(haystack: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    if needle.is_ascii() {
        let needle_len = needle.len();
        let needle_lower = needle.to_ascii_lowercase();
        haystack.char_indices().find_map(|(i, _)| {
            let end = i + needle_len;
            if end <= haystack.len()
                && haystack.is_char_boundary(end)
                && haystack[i..end].eq_ignore_ascii_case(&needle_lower)
            {
                Some(i)
            } else {
                None
            }
        })
    } else {
        let needle_lower = needle.to_lowercase();
        haystack.to_lowercase().find(&needle_lower)
    }
}

fn get_attribute_value(tag: &str, attr_name: &str) -> Option<String> {
    let mut cursor = tag;
    while let Some(pos) = find_insensitive(cursor, attr_name) {
        let attr_slice = &cursor[pos..];
        let before_char = if pos == 0 {
            ' '
        } else {
            cursor[..pos].chars().last().unwrap_or(' ')
        };
        let after_name = &attr_slice[attr_name.len()..];
        let after_char = after_name.chars().next().unwrap_or(' ');

        if (before_char.is_whitespace() || before_char == '<' || before_char == '/')
            && (after_char.is_whitespace() || after_char == '=')
            && let Some(eq_pos) = after_name.find('=')
        {
            let rest = after_name[eq_pos + 1..].trim_start();
            if let Some(inner) = rest.strip_prefix('"') {
                if let Some(end_q) = inner.find('"') {
                    return Some(inner[..end_q].to_string());
                }
            } else if let Some(inner) = rest.strip_prefix('\'') {
                if let Some(end_q) = inner.find('\'') {
                    return Some(inner[..end_q].to_string());
                }
            } else {
                let end = rest
                    .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
                    .unwrap_or(rest.len());
                return Some(rest[..end].to_string());
            }
        }
        cursor = &attr_slice[attr_name.len()..];
    }
    None
}

pub fn decode_html_entities(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_og_meta() {
        let html = r#"
            <!DOCTYPE html>
            <html>
            <head>
                <meta property="og:title" content="Test Page Title" />
                <meta property="og:description" content="Test description for &amp; testing" />
                <meta property="og:site_name" content="Test Site" />
                <meta property="og:image" content="https://example.com/image.png" />
            </head>
            <body></body>
            </html>
        "#;

        let (title, description, site_name, image) = parse_og_meta(html);
        assert_eq!(title.as_deref(), Some("Test Page Title"));
        assert_eq!(
            description.as_deref(),
            Some("Test description for & testing")
        );
        assert_eq!(site_name.as_deref(), Some("Test Site"));
        assert_eq!(image.as_deref(), Some("https://example.com/image.png"));
    }

    #[test]
    fn test_parse_title_tag_and_meta_desc_fallback() {
        let html = r#"
            <html>
            <head>
                <title>Fallback Title</title>
                <meta name="description" content="Fallback Description" />
            </head>
            </html>
        "#;

        let title = parse_title_tag(html);
        let desc = parse_meta_description(html);

        assert_eq!(title.as_deref(), Some("Fallback Title"));
        assert_eq!(desc.as_deref(), Some("Fallback Description"));
    }

    #[test]
    fn test_decode_html_entities() {
        assert_eq!(
            decode_html_entities("Hello &amp; World &#39;test&#39;"),
            "Hello & World 'test'"
        );
    }

    #[test]
    fn test_find_insensitive_multibyte_utf8() {
        let html = "Hello … world <meta property=\"og:title\" content=\"Test\">";
        let pos = find_insensitive(html, "content");
        assert!(pos.is_some());
        let (title, _, _, _) = parse_og_meta(html);
        assert_eq!(title.as_deref(), Some("Test"));
    }
    #[tokio::test]
    async fn test_direct_image_url_detection() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let webp_bytes: Vec<u8> = vec![
            0x52, 0x49, 0x46, 0x46, 0x1a, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50,
            0x38, 0x20, 0x0e, 0x00, 0x00, 0x00, 0xb0, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x01, 0x00,
            0x01, 0x00, 0x02, 0x00, 0x34, 0x25,
        ];

        Mock::given(method("GET"))
            .and(path("/image.webp"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-type", "image/webp")
                    .set_body_bytes(webp_bytes),
            )
            .mount(&server)
            .await;

        let url = format!("{}/image.webp", server.uri());
        let preview = fetch_og_preview(url.clone()).await;
        assert!(preview.is_some());
        let og = preview.expect("OgPreview should be populated from test server response");
        assert_eq!(og.title.as_deref(), Some("image.webp"));
        assert!(og.image.is_some());
    }

    #[tokio::test]
    async fn test_og_preview_with_mock_server() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let html = r#"
            <!DOCTYPE html>
            <html>
            <head>
                <meta property="og:title" content="Codeberg Release" />
                <meta property="og:site_name" content="Codeberg.org" />
            </head>
            <body></body>
            </html>
        "#;

        Mock::given(method("GET"))
            .and(path("/releases"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("content-type", "text/html; charset=utf-8")
                    .set_body_string(html),
            )
            .mount(&server)
            .await;

        let url = format!("{}/releases", server.uri());
        let preview = fetch_og_preview(url.clone()).await;
        assert!(preview.is_some());
        let og = preview.expect("OgPreview should be populated from test server response");
        assert_eq!(og.title.as_deref(), Some("Codeberg Release"));
        assert_eq!(og.site_name.as_deref(), Some("Codeberg.org"));
    }

    #[test]
    fn test_parse_homeserver_preview_meta_full() {
        let json = r#"{
            "og:title": "Matrix Blog Post",
            "og:description": "This is a really cool blog post from matrix.org",
            "og:site_name": "Matrix.org",
            "og:image": "mxc://example.com/ascERGshawAWawugaAcauga",
            "og:image:type": "image/png",
            "og:image:height": 48,
            "og:image:width": 48,
            "matrix:image:size": 102400
        }"#;
        let url = "https://matrix.org/blog/2026/09/post";
        let meta = parse_homeserver_preview_meta(url, json).expect("should parse successfully");
        assert_eq!(meta.url, url);
        assert_eq!(meta.title.as_deref(), Some("Matrix Blog Post"));
        assert_eq!(
            meta.description.as_deref(),
            Some("This is a really cool blog post from matrix.org")
        );
        assert_eq!(meta.site_name.as_deref(), Some("Matrix.org"));
        assert_eq!(meta.domain, "matrix.org");
        assert_eq!(
            meta.image_url.as_deref(),
            Some("mxc://example.com/ascERGshawAWawugaAcauga")
        );
    }

    #[test]
    fn test_parse_homeserver_preview_meta_empty_and_invalid() {
        // Empty object returned by homeserver when no metadata found
        assert!(parse_homeserver_preview_meta("https://example.com", "{}").is_none());

        // Invalid JSON
        assert!(parse_homeserver_preview_meta("https://example.com", "not json").is_none());

        // JSON array instead of object
        assert!(parse_homeserver_preview_meta("https://example.com", "[]").is_none());

        // Invalid URL scheme
        assert!(
            parse_homeserver_preview_meta("ftp://example.com", r#"{"og:title":"Test"}"#).is_none()
        );
        assert!(
            parse_homeserver_preview_meta("file:///tmp/test", r#"{"og:title":"Test"}"#).is_none()
        );

        // Whitespace-only fields treated as empty
        assert!(
            parse_homeserver_preview_meta("https://example.com", r#"{"og:title":"   "}"#).is_none()
        );
    }

    #[test]
    fn test_parse_homeserver_preview_meta_partial() {
        let json = r#"{"og:title": "Only Title"}"#;
        let meta =
            parse_homeserver_preview_meta("https://crates.io/crates/matrix-sdk", json).unwrap();
        assert_eq!(meta.title.as_deref(), Some("Only Title"));
        assert_eq!(meta.domain, "crates.io");
        assert!(meta.description.is_none());
        assert!(meta.site_name.is_none());
        assert!(meta.image_url.is_none());
    }

    #[hegel::test(test_cases = 100)]
    fn test_parse_homeserver_preview_meta_robustness(tc: hegel::TestCase) {
        use hegel::generators;
        let url = tc.draw(generators::urls());
        let json = tc.draw(generators::text());

        // Must never panic on arbitrary input
        if let Some(meta) = parse_homeserver_preview_meta(&url, &json) {
            assert_eq!(meta.url, url);
            assert!(!meta.domain.is_empty());
            assert!(meta.title.is_some() || meta.description.is_some() || meta.image_url.is_some());
        }
    }

    #[test]
    fn test_extract_og_preview_meta_full() {
        let url = Url::parse("https://example.com/blog/article").unwrap();
        let html = r#"
            <html>
            <head>
                <meta property="og:title" content="Full OG Title" />
                <meta property="og:description" content="Full OG Description" />
                <meta property="og:site_name" content="Example Site" />
                <meta property="og:image" content="https://example.com/images/og.png" />
            </head>
            </html>
        "#;

        let meta = extract_og_preview_meta(html, &url).expect("meta should be extracted");
        assert_eq!(meta.title.as_deref(), Some("Full OG Title"));
        assert_eq!(meta.description.as_deref(), Some("Full OG Description"));
        assert_eq!(meta.site_name.as_deref(), Some("Example Site"));
        assert_eq!(
            meta.image_url.as_deref(),
            Some("https://example.com/images/og.png")
        );
    }

    #[test]
    fn test_extract_og_preview_meta_fallbacks() {
        let url = Url::parse("https://example.com/page").unwrap();
        let html = r#"
            <html>
            <head>
                <title>Fallback Tag Title</title>
                <meta name="description" content="Fallback Meta Description" />
            </head>
            </html>
        "#;

        let meta = extract_og_preview_meta(html, &url).expect("meta should be extracted");
        assert_eq!(meta.title.as_deref(), Some("Fallback Tag Title"));
        assert_eq!(
            meta.description.as_deref(),
            Some("Fallback Meta Description")
        );
        assert!(meta.site_name.is_none());
        assert!(meta.image_url.is_none());
    }

    #[test]
    fn test_extract_og_preview_meta_relative_image() {
        let url = Url::parse("https://example.com/blog/posts/1").unwrap();
        let html = r#"
            <html>
            <head>
                <meta property="og:title" content="Relative Image Test" />
                <meta property="og:image" content="../images/cover.jpg" />
            </head>
            </html>
        "#;

        let meta = extract_og_preview_meta(html, &url).expect("meta should be extracted");
        assert_eq!(meta.title.as_deref(), Some("Relative Image Test"));
        assert_eq!(
            meta.image_url.as_deref(),
            Some("https://example.com/blog/images/cover.jpg")
        );
    }

    #[test]
    fn test_extract_og_preview_meta_empty() {
        let url = Url::parse("https://example.com").unwrap();
        assert!(extract_og_preview_meta("", &url).is_none());
        assert!(extract_og_preview_meta("<html><body>No meta here</body></html>", &url).is_none());
    }

    #[test]
    fn test_is_safe_public_url_blocks_private_and_local_targets() {
        let blocked = [
            "http://localhost/secret",
            "https://sub.localhost/test",
            "https://printer.local/status",
            "https://metadata.internal/latest",
            "http://127.0.0.1:8080/admin",
            "http://10.0.0.1/",
            "http://172.16.0.1/",
            "http://192.168.1.1/",
            "http://169.254.169.254/latest/meta-data/",
            "http://100.64.0.1/",
            "http://0.0.0.0/",
            "http://[::1]/",
            "http://[fc00::1]/",
            "http://[fe80::1]/",
            "http://[::ffff:127.0.0.1]/",
            "file:///etc/passwd",
            "ftp://example.com/file",
        ];
        for raw in blocked {
            let url = Url::parse(raw).unwrap();
            assert!(!is_safe_public_url(&url), "expected {raw} to be blocked");
        }

        let allowed = [
            "https://example.com/page",
            "https://93.184.216.34/page",
            "https://[2606:2800:220:1:248:1893:25c8:1946]/",
        ];
        for raw in allowed {
            let url = Url::parse(raw).unwrap();
            assert!(is_safe_public_url(&url), "expected {raw} to be allowed");
        }
    }

    #[tokio::test]
    async fn test_read_bounded_bytes_enforces_limits() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let payload = vec![b'a'; 1024];

        Mock::given(method("GET"))
            .and(path("/large"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(payload))
            .mount(&server)
            .await;

        let client = Client::new();

        // Reject mode returns None when body exceeds cap.
        let resp = client
            .get(format!("{}/large", server.uri()))
            .send()
            .await
            .unwrap();
        assert!(read_bounded_bytes(resp, 512, true).await.is_none());

        // Truncate mode returns at most max_bytes.
        let resp = client
            .get(format!("{}/large", server.uri()))
            .send()
            .await
            .unwrap();
        let truncated = read_bounded_bytes(resp, 512, false).await.unwrap();
        assert_eq!(truncated.len(), 512);
    }
}
