use crate::extractors;
use crate::fetcher;
use reqwest::{header, redirect::Policy, Client, Url};
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

const MAX_RESOLVE_HOPS: usize = 7;
const RESOLVE_HTML_MAX_BYTES: usize = 196 * 1024;
const RESOLVE_TIMEOUT_SEC: u64 = 8;
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone)]
pub struct ResolvedUrl {
    pub raw: String,
    pub canonical: String,
    pub platform: &'static str,
    pub requires_login: bool,
}

fn normalize_host(host: &str) -> String {
    host.trim().trim_end_matches('.').to_ascii_lowercase()
}

pub fn extract_first_http_url(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let low = trimmed.to_ascii_lowercase();
    let start = match (low.find("https://"), low.find("http://")) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    };
    if let Some(start) = start {
        let rest = &trimmed[start..];
        let end = rest
            .find(|c: char| {
                c.is_whitespace() || matches!(c, ')' | ']' | '>' | '"' | '\'' | '<' | '`')
            })
            .unwrap_or(rest.len());
        let candidate = rest[..end].trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | '!' | '?'));
        if candidate.len() > "https://".len() {
            return Some(candidate.to_string());
        }
        return None;
    }
    for token in trimmed.split_whitespace() {
        let cleaned = token
            .trim_matches(|c: char| matches!(c, '(' | '[' | '<' | '"' | '\'' | '`'))
            .trim_end_matches(|c: char| {
                matches!(c, ')' | ']' | '>' | '"' | '\'' | '`' | '.' | ',' | ';' | '!' | '?')
            });
        if !cleaned.contains('/') {
            continue;
        }
        let candidate = format!("https://{cleaned}");
        if Url::parse(&candidate).is_ok() {
            return Some(candidate);
        }
    }
    None
}

pub fn is_platform_host_allowed(platform: &str, host: &str) -> bool {
    let h = normalize_host(host);
    if h.is_empty() {
        return false;
    }
    match platform {
        "youtube" => {
            h == "youtube.com"
                || h.ends_with(".youtube.com")
                || h == "youtu.be"
                || h == "youtube-nocookie.com"
        }
        "tiktok" => {
            h == "tiktok.com"
                || h.ends_with(".tiktok.com")
                || h == "tiktokv.com"
                || h.ends_with(".tiktokv.com")
        }
        "instagram" => {
            h == "instagram.com"
                || h.ends_with(".instagram.com")
                || h == "instagr.am"
                || h == "www.instagr.am"
        }
        "facebook" => {
            h == "facebook.com"
                || h.ends_with(".facebook.com")
                || h == "fb.watch"
                || h == "fb.com"
                || h.ends_with(".fb.com")
                || h == "fb.me"
        }
        "x" => {
            h == "x.com"
                || h.ends_with(".x.com")
                || h == "twitter.com"
                || h.ends_with(".twitter.com")
                || h == "t.co"
                || h == "fxtwitter.com"
                || h == "vxtwitter.com"
        }
        "reddit" => {
            h == "reddit.com"
                || h.ends_with(".reddit.com")
                || h == "redd.it"
                || h == "v.redd.it"
                || h == "i.redd.it"
        }
        "pinterest" => is_pinterest_host(&h),
        "spotify" => {
            h == "spotify.com"
                || h.ends_with(".spotify.com")
                || h == "spotify.link"
                || h == "spoti.fi"
        }
        "soundcloud" => h == "soundcloud.com" || h.ends_with(".soundcloud.com"),
        "pixiv" => {
            h == "pixiv.net"
                || h.ends_with(".pixiv.net")
                || h == "pximg.net"
                || h.ends_with(".pximg.net")
        }
        "threads" => {
            h == "threads.net"
                || h.ends_with(".threads.net")
                || h == "threads.com"
                || h.ends_with(".threads.com")
        }
        _ => false,
    }
}

fn is_pinterest_host(host: &str) -> bool {
    if host == "pin.it" {
        return true;
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return false;
    }
    let Some(pos) = labels.iter().rposition(|l| *l == "pinterest") else {
        return false;
    };
    let tail = labels.len() - pos - 1;
    if tail == 0 || tail > 2 {
        return false;
    }
    labels[pos + 1..]
        .iter()
        .all(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

pub fn is_facebook_login_url(url: &Url) -> bool {
    let host = normalize_host(url.host_str().unwrap_or(""));
    if !(host == "facebook.com" || host.ends_with(".facebook.com") || host == "fb.com") {
        return false;
    }
    let path = url.path().to_ascii_lowercase();
    path == "/login"
        || path.starts_with("/login/")
        || path.starts_with("/login.php")
        || path.starts_with("/checkpoint")
        || path.starts_with("/recover/")
        || (path.contains("login") && url.query().unwrap_or("").contains("_fb_noscript=1"))
}

fn extract_facebook_login_next(login_url: &Url) -> Option<Url> {
    let next_raw = login_url
        .query_pairs()
        .find(|(k, _)| k.eq_ignore_ascii_case("next"))
        .map(|(_, v)| v.into_owned())?;
    let next = Url::parse(next_raw.trim()).ok()?;
    if !matches!(next.scheme(), "http" | "https") {
        return None;
    }
    let host = next.host_str().unwrap_or("");
    if is_platform_host_allowed("facebook", host) && !is_facebook_login_url(&next) {
        Some(next)
    } else {
        None
    }
}

pub fn needs_redirect_resolution(url: &Url, platform: &str) -> bool {
    let host = normalize_host(url.host_str().unwrap_or(""));
    let path = url.path();
    let low_path = path.to_ascii_lowercase();
    match platform {
        "tiktok" => {
            matches!(host.as_str(), "vt.tiktok.com" | "vm.tiktok.com" | "m.tiktok.com")
                || path.starts_with("/t/")
                || path.starts_with("/Z")
        }
        "facebook" => {
            matches!(
                host.as_str(),
                "fb.watch" | "fb.me" | "l.facebook.com" | "m.facebook.com" | "mbasic.facebook.com"
            ) || low_path.contains("/share/")
        }
        "instagram" => host == "instagr.am" || low_path.contains("/share/"),
        "x" => host == "t.co",
        "reddit" => {
            matches!(host.as_str(), "redd.it" | "v.redd.it") || is_reddit_share_path(path)
        }
        "pinterest" => host == "pin.it",
        "spotify" => matches!(host.as_str(), "spotify.link" | "spoti.fi"),
        "soundcloud" => matches!(host.as_str(), "on.soundcloud.com" | "m.soundcloud.com"),
        "threads" => {
            matches!(host.as_str(), "threads.com" | "www.threads.com" | "threads.net" | "m.threads.net")
                || low_path.starts_with("/t/")
        }
        _ => false,
    }
}

fn is_reddit_share_path(path: &str) -> bool {
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    segs.len() >= 4
        && segs[0].eq_ignore_ascii_case("r")
        && segs[2].eq_ignore_ascii_case("s")
        && !segs[3].is_empty()
}

fn collect_tags<'a>(html: &'a str, name: &str) -> Vec<&'a str> {
    let low = html.to_ascii_lowercase();
    let needle = format!("<{name}");
    let mut tags = Vec::new();
    let mut from = 0usize;
    while let Some(rel) = low[from..].find(&needle) {
        let start = from + rel;
        let after = start + needle.len();
        let next = low.as_bytes().get(after).copied();
        if !matches!(
            next,
            Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r') | Some(b'/') | Some(b'>')
        ) {
            from = after;
            continue;
        }
        let Some(end_rel) = low[after..].find('>') else {
            break;
        };
        let end = after + end_rel + 1;
        tags.push(&html[start..end]);
        from = end;
    }
    tags
}

fn parse_attrs(tag: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let bytes = tag.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' && bytes[i] != b'/' {
        i += 1;
    }
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'>' {
            break;
        }
        let key_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'>'
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let key = tag[key_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            if !key.is_empty() {
                attrs.push((key, String::new()));
            }
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let value = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let quote = bytes[i];
            i += 1;
            let value_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            let raw = &tag[value_start..i];
            if i < bytes.len() {
                i += 1;
            }
            extractors::decode_html_entities(raw)
        } else {
            let value_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                i += 1;
            }
            extractors::decode_html_entities(&tag[value_start..i])
        };
        if !key.is_empty() {
            attrs.push((key, value.trim().to_string()));
        }
    }
    attrs
}

fn same_page(a: &Url, b: &Url) -> bool {
    let a_host = normalize_host(a.host_str().unwrap_or(""));
    let b_host = normalize_host(b.host_str().unwrap_or(""));
    a_host == b_host && a.path().trim_end_matches('/') == b.path().trim_end_matches('/')
}

fn is_trivial_redirect_path(path: &str) -> bool {
    let p = path.trim_end_matches('/');
    p.is_empty() || matches!(p, "/login" | "/accounts/login" | "/checkpoint")
}

pub fn extract_html_soft_redirect(html: &str, base: &Url) -> Option<Url> {
    let metas = collect_tags(html, "meta");
    let links = collect_tags(html, "link");
    let mut candidates: Vec<String> = Vec::new();

    for tag in &metas {
        let attrs = parse_attrs(tag);
        let is_refresh = attrs
            .iter()
            .any(|(k, v)| k == "http-equiv" && v.eq_ignore_ascii_case("refresh"));
        if !is_refresh {
            continue;
        }
        if let Some(content) = attrs.iter().find(|(k, _)| k == "content").map(|(_, v)| v) {
            let low = content.to_ascii_lowercase();
            if let Some(pos) = low.find("url=") {
                let val = content[pos + 4..]
                    .trim()
                    .trim_matches(|c| c == '"' || c == '\'')
                    .trim();
                if !val.is_empty() {
                    candidates.push(val.to_string());
                    break;
                }
            }
        }
    }

    for tag in &links {
        let attrs = parse_attrs(tag);
        let is_canonical = attrs.iter().any(|(k, v)| {
            k == "rel"
                && v.split_whitespace()
                    .any(|r| r.eq_ignore_ascii_case("canonical"))
        });
        if is_canonical {
            if let Some(href) = attrs
                .iter()
                .find(|(k, _)| k == "href")
                .map(|(_, v)| v.trim().to_string())
            {
                if !href.is_empty() {
                    candidates.push(href);
                    break;
                }
            }
        }
    }

    for tag in &metas {
        let attrs = parse_attrs(tag);
        let is_og = attrs
            .iter()
            .any(|(k, v)| k == "property" && v.eq_ignore_ascii_case("og:url"));
        if !is_og {
            continue;
        }
        if let Some(content) = attrs
            .iter()
            .find(|(k, _)| k == "content")
            .map(|(_, v)| v.trim().to_string())
        {
            if !content.is_empty() {
                candidates.push(content);
                break;
            }
        }
    }

    for candidate in candidates {
        let Ok(mut next) = base.join(&candidate) else {
            continue;
        };
        if !matches!(next.scheme(), "http" | "https") {
            continue;
        }
        if same_page(&next, base) || is_trivial_redirect_path(next.path()) {
            continue;
        }
        next.set_fragment(None);
        return Some(next);
    }
    None
}

fn is_utm_key(key: &str) -> bool {
    key.to_ascii_lowercase().starts_with("utm_")
}

fn rebuild_query<F: Fn(&str) -> bool>(url: &mut Url, keep: F, prepend: Option<(&str, &str)>) {
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some((k, v)) = prepend {
        pairs.push((k.to_string(), v.to_string()));
    }
    for (k, v) in url.query_pairs() {
        if let Some((pk, _)) = prepend {
            if k == pk {
                continue;
            }
        }
        if keep(k.as_ref()) {
            pairs.push((k.into_owned(), v.into_owned()));
        }
    }
    url.set_query(None);
    if !pairs.is_empty() {
        let mut qp = url.query_pairs_mut();
        for (k, v) in pairs {
            qp.append_pair(&k, &v);
        }
    }
}

fn canonicalize_youtube(url: &mut Url) {
    let host = normalize_host(url.host_str().unwrap_or(""));
    if host == "youtu.be" {
        let id = url
            .path()
            .trim_start_matches('/')
            .split('/')
            .next()
            .unwrap_or("")
            .to_string();
        let _ = url.set_host(Some("www.youtube.com"));
        let _ = url.set_port(None);
        url.set_path("/watch");
        if !id.is_empty() {
            rebuild_query(
                url,
                |k| {
                    let low = k.to_ascii_lowercase();
                    k != "v" && !matches!(low.as_str(), "si" | "feature" | "pp") && !is_utm_key(k)
                },
                Some(("v", &id)),
            );
        } else {
            rebuild_query(
                url,
                |k| !matches!(k.to_ascii_lowercase().as_str(), "si" | "feature" | "pp") && !is_utm_key(k),
                None,
            );
        }
        return;
    }
    if host == "music.youtube.com" {
        let _ = url.set_host(Some("www.youtube.com"));
        let _ = url.set_port(None);
        if url.query_pairs().any(|(k, _)| k == "v") {
            url.set_path("/watch");
        }
    } else if matches!(host.as_str(), "youtube.com" | "m.youtube.com") {
        let _ = url.set_host(Some("www.youtube.com"));
        let _ = url.set_port(None);
    }
    rebuild_query(
        url,
        |k| !matches!(k.to_ascii_lowercase().as_str(), "si" | "feature" | "pp") && !is_utm_key(k),
        None,
    );
}

fn canonicalize_facebook_story_path(url: &mut Url) -> bool {
    let path = url.path().trim_end_matches('/').to_string();
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if segs.len() < 3 || !segs[0].eq_ignore_ascii_case("stories") {
        return false;
    }
    let bucket = segs[1];
    let mut story_id = segs[2].to_string();
    loop {
        if story_id.ends_with('=') {
            story_id.pop();
        } else if story_id.ends_with("%3D") || story_id.ends_with("%3d") {
            story_id.truncate(story_id.len() - 3);
        } else {
            break;
        }
    }
    if bucket.is_empty() || story_id.is_empty() {
        return false;
    }
    url.set_path(&format!("/stories/{bucket}/{story_id}"));
    url.set_query(None);
    url.set_fragment(None);
    true
}

pub fn canonicalize_url(url: &Url, platform: &str) -> String {
    let mut out = url.clone();
    match platform {
        "youtube" => canonicalize_youtube(&mut out),
        "tiktok" => {
            let host = normalize_host(out.host_str().unwrap_or(""));
            if host == "m.tiktok.com" {
                let _ = out.set_host(Some("www.tiktok.com"));
                let _ = out.set_port(None);
            }
            rebuild_query(
                &mut out,
                |k| {
                    let low = k.to_ascii_lowercase();
                    !matches!(
                        low.as_str(),
                        "_t"
                            | "_r"
                            | "is_from_webapp"
                            | "sender_device"
                            | "checksum"
                            | "sec_uid"
                            | "tt_from"
                            | "u_code"
                    ) && !low.starts_with("share_")
                },
                None,
            );
        }
        "facebook" => {
            let host = normalize_host(out.host_str().unwrap_or(""));
            if matches!(
                host.as_str(),
                "m.facebook.com" | "mbasic.facebook.com" | "web.facebook.com"
            ) {
                let _ = out.set_host(Some("www.facebook.com"));
                let _ = out.set_port(None);
            }
            if !canonicalize_facebook_story_path(&mut out) {
                rebuild_query(
                    &mut out,
                    |k| {
                        let low = k.to_ascii_lowercase();
                        !matches!(
                            low.as_str(),
                            "mibextid"
                                | "rdid"
                                | "share_url"
                                | "fbclid"
                                | "__tn__"
                                | "ref"
                                | "sfnsn"
                                | "wtsid"
                                | "paipv"
                                | "eav"
                                | "view_single"
                        ) && !low.starts_with("__cft__")
                    },
                    None,
                );
            }
        }
        "instagram" => {
            let host = normalize_host(out.host_str().unwrap_or(""));
            if matches!(host.as_str(), "instagr.am" | "www.instagr.am") {
                let _ = out.set_host(Some("www.instagram.com"));
                let _ = out.set_port(None);
            }
            if out.path().contains("/reels/") {
                let path = out.path().replacen("/reels/", "/reel/", 1);
                out.set_path(&path);
            }
            rebuild_query(
                &mut out,
                |k| {
                    let low = k.to_ascii_lowercase();
                    !matches!(low.as_str(), "igsh" | "igshid") && !is_utm_key(k)
                },
                None,
            );
        }
        "x" => {
            let host = normalize_host(out.host_str().unwrap_or(""));
            if host == "twitter.com" || host.ends_with(".twitter.com") {
                let _ = out.set_host(Some("x.com"));
                let _ = out.set_port(None);
            }
            rebuild_query(
                &mut out,
                |k| {
                    let low = k.to_ascii_lowercase();
                    !matches!(low.as_str(), "s" | "t" | "ref_src" | "ref_url")
                },
                None,
            );
        }
        "reddit" => {
            let host = normalize_host(out.host_str().unwrap_or(""));
            if matches!(
                host.as_str(),
                "m.reddit.com" | "old.reddit.com" | "np.reddit.com"
            ) {
                let _ = out.set_host(Some("www.reddit.com"));
                let _ = out.set_port(None);
            }
            rebuild_query(
                &mut out,
                |k| {
                    let low = k.to_ascii_lowercase();
                    !matches!(low.as_str(), "share_id" | "rdt") && !is_utm_key(k)
                },
                None,
            );
        }
        "pinterest" => {
            let host = normalize_host(out.host_str().unwrap_or(""));
            if out.path().contains("/pin/") {
                let labels: Vec<&str> = host.split('.').collect();
                let has_region_prefix = labels
                    .iter()
                    .position(|l| *l == "pinterest")
                    .is_some_and(|p| p > 0);
                if has_region_prefix {
                    let _ = out.set_host(Some("www.pinterest.com"));
                    let _ = out.set_port(None);
                }
            }
            rebuild_query(
                &mut out,
                |k| !matches!(k.to_ascii_lowercase().as_str(), "invite_code" | "sender" | "sfo"),
                None,
            );
        }
        "spotify" => {
            let host = normalize_host(out.host_str().unwrap_or(""));
            if host == "open.spotify.com" {
                let path = out.path().to_string();
                if let Some(rest) = path.strip_prefix("/intl-") {
                    if let Some(idx) = rest.find('/') {
                        out.set_path(&rest[idx..]);
                    }
                }
            }
            rebuild_query(
                &mut out,
                |k| {
                    let low = k.to_ascii_lowercase();
                    !matches!(low.as_str(), "si" | "pt" | "pi") && !is_utm_key(k)
                },
                None,
            );
        }
        "soundcloud" => {
            let host = normalize_host(out.host_str().unwrap_or(""));
            if host == "m.soundcloud.com" {
                let _ = out.set_host(Some("soundcloud.com"));
                let _ = out.set_port(None);
            }
            rebuild_query(
                &mut out,
                |k| {
                    let low = k.to_ascii_lowercase();
                    !matches!(low.as_str(), "si" | "ref") && !is_utm_key(k)
                },
                None,
            );
        }
        "pixiv" => {
            let id = out
                .query_pairs()
                .find(|(k, _)| k == "illust_id")
                .map(|(_, v)| v.into_owned())
                .or_else(|| {
                    let segs: Vec<&str> = out.path_segments()?.collect();
                    let pos = segs.iter().position(|s| *s == "artworks")?;
                    segs.get(pos + 1)
                        .map(|s| s.to_string())
                        .filter(|s| !s.is_empty())
                });
            if let Some(id) = id {
                let _ = out.set_scheme("https");
                let _ = out.set_host(Some("www.pixiv.net"));
                let _ = out.set_port(None);
                out.set_path(&format!("/artworks/{id}"));
                out.set_query(None);
            } else {
                out.set_query(None);
            }
        }
        "threads" => {
            let host = normalize_host(out.host_str().unwrap_or(""));
            if matches!(
                host.as_str(),
                "threads.com" | "www.threads.com" | "m.threads.com" | "threads.net" | "m.threads.net"
            ) {
                let _ = out.set_host(Some("www.threads.net"));
                let _ = out.set_port(None);
            }
            rebuild_query(
                &mut out,
                |k| {
                    let low = k.to_ascii_lowercase();
                    !matches!(low.as_str(), "xmt" | "slof" | "igsh")
                },
                None,
            );
        }
        _ => {}
    }
    out.to_string()
}

fn resolve_redirect_next(
    current: &Url,
    location: &str,
    platform: &str,
    visited: &mut HashSet<String>,
) -> Result<Option<Url>, String> {
    let next = current
        .join(location)
        .map_err(|_| "Invalid redirect URL.".to_string())?;
    if !matches!(next.scheme(), "http" | "https") {
        return Err("Only http:// and https:// URLs are supported.".to_string());
    }
    if platform == "threads" && !is_platform_host_allowed("threads", next.host_str().unwrap_or("")) {
        return Err("Resolved URL points to an unsupported host.".to_string());
    }
    if !visited.insert(next.as_str().to_string()) {
        return Ok(None);
    }
    Ok(Some(next))
}

async fn resolve_hops(
    current: &mut Url,
    platform: &str,
    cookies_file: Option<&Path>,
) -> Result<bool, String> {
    let mut visited: HashSet<String> = HashSet::new();
    visited.insert(current.as_str().to_string());
    for _ in 0..MAX_RESOLVE_HOPS {
        if platform == "threads"
            && !is_platform_host_allowed("threads", current.host_str().unwrap_or(""))
        {
            return Err("Resolved URL points to an unsupported host.".to_string());
        }
        let (url, pin) = fetcher::validate_url_target(current.as_str()).await?;
        let mut builder = Client::builder()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(RESOLVE_TIMEOUT_SEC))
            .timeout(Duration::from_secs(RESOLVE_TIMEOUT_SEC))
            .user_agent(BROWSER_UA);
        if let Some((host, addrs)) = &pin {
            builder = builder.resolve_to_addrs(host, addrs);
        }
        let client = builder.build().map_err(|e| format!("http client: {e}"))?;
        let mut req = client.get(url.clone());
        if let Some(ck) = cookies_file {
            if let Some(cookie) = fetcher::load_cookie_header_for_url(ck, &url) {
                req = req.header(header::COOKIE, cookie);
            }
        }
        if platform == "facebook" {
            req = req
                .header(
                    header::ACCEPT,
                    "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8",
                )
                .header(header::ACCEPT_LANGUAGE, "en-US,en;q=0.9")
                .header("sec-fetch-dest", "document")
                .header("sec-fetch-mode", "navigate")
                .header("sec-fetch-site", "none");
        }
        let mut resp = req
            .send()
            .await
            .map_err(|_| "Could not connect to the URL.".to_string())?;
        let status = resp.status();
        if matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
            let loc = resp
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| "Invalid redirect URL.".to_string())?
                .to_string();
            let Some(next) = resolve_redirect_next(&url, &loc, platform, &mut visited)? else {
                tracing::warn!(
                    "Redirect loop detected while resolving URL (platform={platform}, host={})",
                    url.host_str().unwrap_or("")
                );
                break;
            };
            if platform == "facebook" && is_facebook_login_url(&next) {
                if let Some(target) = extract_facebook_login_next(&next) {
                    *current = target;
                }
                return Ok(true);
            }
            *current = next;
            continue;
        }
        if !status.is_success() {
            tracing::warn!(
                "URL resolve stopped at HTTP {} (platform={}, host={})",
                status.as_u16(),
                platform,
                url.host_str().unwrap_or("")
            );
            break;
        }
        let is_html = resp
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/html"));
        if !is_html {
            break;
        }
        let mut buf = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|_| "Timed out while reading resolved page.".to_string())?
        {
            let remaining = RESOLVE_HTML_MAX_BYTES.saturating_sub(buf.len());
            if remaining == 0 {
                break;
            }
            let take = chunk.len().min(remaining);
            buf.extend_from_slice(&chunk[..take]);
            if buf.len() >= RESOLVE_HTML_MAX_BYTES {
                break;
            }
        }
        let html = String::from_utf8_lossy(&buf);
        let Some(next_url) = extract_html_soft_redirect(&html, &url) else {
            break;
        };
        let target_plat = if platform == "x"
            && url
                .host_str()
                .is_some_and(|h| h.eq_ignore_ascii_case("t.co"))
        {
            extractors::detect_platform_key(next_url.as_str())
        } else {
            platform
        };
        if is_platform_host_allowed(target_plat, next_url.host_str().unwrap_or("")) {
            if !visited.insert(next_url.as_str().to_string()) {
                tracing::warn!(
                    "Soft redirect loop detected while resolving URL (platform={platform}, host={})",
                    next_url.host_str().unwrap_or("")
                );
                break;
            }
            *current = next_url.clone();
            if needs_redirect_resolution(&next_url, target_plat) {
                continue;
            }
        }
        break;
    }
    Ok(false)
}

pub async fn resolve_and_normalize_url(
    raw_input: &str,
    cookies_file: Option<&Path>,
) -> Result<ResolvedUrl, String> {
    let extracted = extract_first_http_url(raw_input).ok_or_else(|| "Invalid URL.".to_string())?;
    let input_url = fetcher::validate_url_syntax(&extracted)?;
    let initial_plat = extractors::detect_platform_key(input_url.as_str());
    let mut current = input_url.clone();
    let mut requires_login = false;

    if is_facebook_login_url(&current) {
        if let Some(target) = extract_facebook_login_next(&current) {
            current = target;
        }
        requires_login = true;
    } else if needs_redirect_resolution(&current, initial_plat) {
        match resolve_hops(&mut current, initial_plat, cookies_file).await {
            Ok(login) => requires_login = login,
            Err(e) => {
                tracing::warn!(
                    "URL resolve fallback (platform={}, host={}): {}",
                    initial_plat,
                    current.host_str().unwrap_or(""),
                    e
                );
            }
        }
    }

    let final_plat = if initial_plat == "x" {
        if extractors::detect_platform_key(current.as_str()) == "x" {
            "x"
        } else {
            "direct"
        }
    } else {
        initial_plat
    };
    let final_host = current.host_str().unwrap_or("");
    if final_plat != "direct" {
        if !is_platform_host_allowed(final_plat, final_host) {
            return Err("Resolved URL points to an unsupported host.".to_string());
        }
    } else if initial_plat != "direct" {
        return Err("Resolved URL points to an unsupported host.".to_string());
    }

    let canonical = canonicalize_url(&current, final_plat);
    fetcher::validate_url_syntax(&canonical)?;
    Ok(ResolvedUrl {
        raw: extracted,
        canonical,
        platform: final_plat,
        requires_login,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_first_http_url() {
        assert_eq!(
            extract_first_http_url("Xem ngay https://vt.tiktok.com/ZSGEqYRt7/ nhé!"),
            Some("https://vt.tiktok.com/ZSGEqYRt7/".to_string())
        );
        assert_eq!(
            extract_first_http_url("(https://example.com/a?b=1)."),
            Some("https://example.com/a?b=1".to_string())
        );
        assert_eq!(
            extract_first_http_url("youtu.be/vjEykMM-8eQ?t=1"),
            Some("https://youtu.be/vjEykMM-8eQ?t=1".to_string())
        );
        assert_eq!(extract_first_http_url("no link here"), None);
    }

    #[test]
    fn test_canonicalize_url_variants() {
        let cases = [
            (
                "https://youtu.be/vjEykMM-8eQ?si=abc&feature=share",
                "youtube",
                "https://www.youtube.com/watch?v=vjEykMM-8eQ",
            ),
            (
                "https://m.youtube.com/shorts/abcDEF12345?si=1",
                "youtube",
                "https://www.youtube.com/shorts/abcDEF12345",
            ),
            (
                "https://instagr.am/reels/Cx123/?igsh=xyz",
                "instagram",
                "https://www.instagram.com/reel/Cx123/",
            ),
            (
                "https://mobile.twitter.com/u/status/123?s=20&t=abc",
                "x",
                "https://x.com/u/status/123",
            ),
            (
                "https://open.spotify.com/intl-vi/track/4uLU6hMCjMI75M1A2tKUQC?si=123",
                "spotify",
                "https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC",
            ),
            (
                "https://m.facebook.com/share/1Fz4FuMTph/?mibextid=wwXIfr",
                "facebook",
                "https://www.facebook.com/share/1Fz4FuMTph/",
            ),
            (
                "https://www.pixiv.net/artworks/12345678?utm_source=app",
                "pixiv",
                "https://www.pixiv.net/artworks/12345678",
            ),
        ];
        for (input, platform, expected) in cases {
            let url = Url::parse(input).unwrap();
            assert_eq!(canonicalize_url(&url, platform), expected, "input={input}");
        }
    }

    #[test]
    fn test_extract_html_soft_redirect() {
        let base = Url::parse("https://vt.tiktok.com/ZSGEqYRt7/").unwrap();
        let meta = r#"<meta http-equiv="refresh" content="0;url=https://www.tiktok.com/@u/video/1">"#;
        assert_eq!(
            extract_html_soft_redirect(meta, &base).map(|u| u.to_string()),
            Some("https://www.tiktok.com/@u/video/1".to_string())
        );
        let canonical = r#"<link rel="canonical" href="https://x.com/u/status/1">"#;
        assert_eq!(
            extract_html_soft_redirect(canonical, &base).map(|u| u.to_string()),
            Some("https://x.com/u/status/1".to_string())
        );
        let og = r#"<meta property="og:url" content="https://www.facebook.com/share/abc/">"#;
        assert_eq!(
            extract_html_soft_redirect(og, &base).map(|u| u.to_string()),
            Some("https://www.facebook.com/share/abc/".to_string())
        );
        let login = r#"<meta http-equiv="refresh" content="0;url=/login">"#;
        assert_eq!(extract_html_soft_redirect(login, &base), None);
        let same = r#"<link rel="canonical" href="https://vt.tiktok.com/ZSGEqYRt7">"#;
        assert_eq!(extract_html_soft_redirect(same, &base), None);
    }

    #[test]
    fn test_is_platform_host_allowed() {
        let allowed = [
            ("youtube", "www.youtube.com"),
            ("youtube", "m.youtube.com"),
            ("youtube", "music.youtube.com"),
            ("youtube", "youtu.be"),
            ("tiktok", "vt.tiktok.com"),
            ("tiktok", "vm.tiktok.com"),
            ("tiktok", "www.tiktok.com"),
            ("facebook", "fb.watch"),
            ("facebook", "mbasic.facebook.com"),
            ("facebook", "fb.me"),
            ("instagram", "instagr.am"),
            ("instagram", "www.instagram.com"),
            ("x", "t.co"),
            ("x", "x.com"),
            ("reddit", "redd.it"),
            ("reddit", "v.redd.it"),
            ("pinterest", "pin.it"),
            ("pinterest", "vn.pinterest.com"),
            ("spotify", "spoti.fi"),
            ("soundcloud", "on.soundcloud.com"),
            ("pixiv", "www.pixiv.net"),
            ("threads", "www.threads.net"),
            ("threads", "threads.com"),
            ("threads", "threads.net"),
        ];
        for (platform, host) in allowed {
            assert!(
                is_platform_host_allowed(platform, host),
                "expected {platform} to allow {host}"
            );
        }
        let blocked = [
            "127.0.0.1",
            "169.254.169.254",
            "evil.com",
            "tiktok.com.evil.com",
            "evilpinterest.com",
            "evil-threads.net",
        ];
        for host in blocked {
            for platform in [
                "youtube",
                "tiktok",
                "instagram",
                "facebook",
                "x",
                "reddit",
                "pinterest",
                "spotify",
                "soundcloud",
                "pixiv",
                "threads",
            ] {
                assert!(
                    !is_platform_host_allowed(platform, host),
                    "expected {platform} to block {host}"
                );
            }
        }
    }

    #[test]
    fn test_needs_redirect_resolution() {
        let tiktok = Url::parse("https://vt.tiktok.com/ZSGEqYRt7/").unwrap();
        assert!(needs_redirect_resolution(&tiktok, "tiktok"));
        let tiktok_photo = Url::parse("https://www.tiktok.com/t/ZTabc/").unwrap();
        assert!(needs_redirect_resolution(&tiktok_photo, "tiktok"));
        let fb = Url::parse("https://www.facebook.com/share/1Fz4FuMTph/").unwrap();
        assert!(needs_redirect_resolution(&fb, "facebook"));
        let reddit = Url::parse("https://www.reddit.com/r/rust/s/abc123/").unwrap();
        assert!(needs_redirect_resolution(&reddit, "reddit"));
        let youtube = Url::parse("https://www.youtube.com/watch?v=vjEykMM-8eQ").unwrap();
        assert!(!needs_redirect_resolution(&youtube, "youtube"));
        let threads_short = Url::parse("https://www.threads.net/t/C8abcXYZ123").unwrap();
        assert!(needs_redirect_resolution(&threads_short, "threads"));
        let threads_post = Url::parse("https://www.threads.net/@user/post/C8abcXYZ123").unwrap();
        assert!(!needs_redirect_resolution(&threads_post, "threads"));
        let threads_com = Url::parse("https://threads.com/@user/post/C8abcXYZ123").unwrap();
        assert!(needs_redirect_resolution(&threads_com, "threads"));
    }

    #[test]
    fn test_threads_canonicalize_and_redirect_loop_guard() {
        let threads_com =
            Url::parse("https://threads.com/@user/post/C8abcXYZ123?xmt=1&slof=2&igsh=3").unwrap();
        assert_eq!(
            canonicalize_url(&threads_com, "threads"),
            "https://www.threads.net/@user/post/C8abcXYZ123"
        );
        let mobile = Url::parse("https://m.threads.net/@user/post/C8abcXYZ123?xmt=1").unwrap();
        assert_eq!(
            canonicalize_url(&mobile, "threads"),
            "https://www.threads.net/@user/post/C8abcXYZ123"
        );
        assert!(is_platform_host_allowed("threads", "www.threads.net"));
        assert!(is_platform_host_allowed("threads", "threads.com"));
        assert!(!is_platform_host_allowed("threads", "evil-threads.net"));
        assert!(!is_platform_host_allowed("threads", "127.0.0.1"));

        let a = Url::parse("https://www.threads.net/@user/post/C8abcXYZ123").unwrap();
        let mut visited = HashSet::new();
        visited.insert(a.as_str().to_string());
        let next = resolve_redirect_next(
            &a,
            "https://www.threads.com/@user/post/C8abcXYZ123",
            "threads",
            &mut visited,
        )
        .unwrap()
        .unwrap();
        assert_eq!(next.host_str(), Some("www.threads.com"));
        assert!(resolve_redirect_next(
            &next,
            "https://www.threads.net/@user/post/C8abcXYZ123",
            "threads",
            &mut visited,
        )
        .unwrap()
        .is_none());
        assert!(resolve_redirect_next(
            &next,
            "https://127.0.0.1/evil",
            "threads",
            &mut visited,
        )
        .is_err());
    }

    #[test]
    fn test_detect_platform_key_aliases() {
        assert_eq!(
            extractors::detect_platform_key("https://instagr.am/p/abc"),
            "instagram"
        );
        assert_eq!(
            extractors::detect_platform_key("https://fb.me/abc"),
            "facebook"
        );
        assert_eq!(extractors::detect_platform_key("https://t.co/abc"), "x");
        assert_eq!(
            extractors::detect_platform_key("https://v.redd.it/abc"),
            "reddit"
        );
        assert_eq!(
            extractors::detect_platform_key("https://spoti.fi/abc"),
            "spotify"
        );
        assert_eq!(
            extractors::detect_platform_key("https://vn.pinterest.com/pin/1/"),
            "pinterest"
        );
        assert_eq!(
            extractors::detect_platform_key("https://evilpinterest.com/pin/1"),
            "direct"
        );
        assert_eq!(
            extractors::detect_platform_key("https://mbasic.facebook.com/share/x/"),
            "facebook"
        );
    }

    #[test]
    fn test_facebook_login_url_and_next_extraction() {
        let login = Url::parse(
            "https://www.facebook.com/login.php?next=https%3A%2F%2Fwww.facebook.com%2Fstories%2F122093354955003265%2FUzpfSVNDOjExNDQyNjU2Nzg0Mzk2OTc%3D%2F&_fb_noscript=1",
        )
        .unwrap();
        assert!(is_facebook_login_url(&login));
        let next = extract_facebook_login_next(&login).unwrap();
        assert_eq!(
            next.as_str(),
            "https://www.facebook.com/stories/122093354955003265/UzpfSVNDOjExNDQyNjU2Nzg0Mzk2OTc=/"
        );
        assert_eq!(
            canonicalize_url(&next, "facebook"),
            "https://www.facebook.com/stories/122093354955003265/UzpfSVNDOjExNDQyNjU2Nzg0Mzk2OTc"
        );
        let evil = Url::parse(
            "https://www.facebook.com/login.php?next=https%3A%2F%2Fevil.com%2Fp",
        )
        .unwrap();
        assert!(extract_facebook_login_next(&evil).is_none());
    }
}
