use crate::fetcher;
use serde_json::{json, Value};

pub type Result<T> = std::result::Result<T, String>;

const MAX_PINTEREST_HTML_BYTES: usize = 3_000_000;

#[derive(Debug, Clone)]
pub struct PinterestMedia {
    pub title: String,
    pub media_kind: String,
    pub media_urls: Vec<String>,
    pub thumbnail: Option<String>,
    pub final_url: String,
    pub is_hls: bool,
    pub width: Option<u64>,
    pub height: Option<u64>,
    pub duration_sec: Option<i64>,
}

pub fn is_pinterest_url(raw_url: &str) -> bool {
    let Ok(url) = fetcher::validate_url_syntax(raw_url) else {
        return false;
    };
    let host = url.host_str().unwrap_or("").to_ascii_lowercase();
    crate::url_resolver::is_platform_host_allowed("pinterest", &host)
}

pub fn extract_pin_id(raw_url: &str) -> Option<String> {
    let marker = "/pin/";
    let pos = raw_url.find(marker)?;
    let digits: String = raw_url[pos + marker.len()..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.len() >= 4 {
        Some(digits)
    } else {
        None
    }
}

pub fn upgrade_pinimg_original(url: &str) -> Option<String> {
    let clean = url.trim();
    if !clean.starts_with("http") || !clean.contains("i.pinimg.com/") {
        return None;
    }
    if clean.contains("/originals/") {
        return Some(clean.to_string());
    }
    let idx = clean.find("i.pinimg.com/")?;
    let prefix = &clean[..idx + "i.pinimg.com/".len()];
    let rest = &clean[idx + "i.pinimg.com/".len()..];
    let (_size_seg, tail) = rest.split_once('/')?;
    if tail.is_empty() {
        return None;
    }
    Some(format!("{prefix}originals/{tail}"))
}

fn is_ignored_pinimg_url(url: &str) -> bool {
    let low = url.to_ascii_lowercase();
    low.contains("/75x75_rs/")
        || low.contains("/30x30_rs/")
        || low.contains("/60x60/")
        || low.contains("/140x140_rs/")
        || low.contains("user_avatar")
        || low.contains("default_profile")
        || low.contains("favicon")
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn ceil_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

fn unescape_json_url(raw: &str) -> String {
    raw.replace("\\u002F", "/")
        .replace("\\u002f", "/")
        .replace("\\u0026", "&")
        .replace("\\/", "/")
        .replace("&amp;", "&")
        .replace("\\\"", "")
        .trim()
        .to_string()
}

pub fn decode_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';').filter(|&i| i <= 10) else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16).ok().and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => {
                entity[1..].parse::<u32>().ok().and_then(char::from_u32)
            }
            _ => None,
        };
        if let Some(ch) = decoded {
            out.push(ch);
            rest = &after[semi + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn extract_meta_content(html: &str, property: &str) -> Option<String> {
    let low = html.to_ascii_lowercase();
    let prop_l = property.to_ascii_lowercase();
    let needles = [
        format!("property=\"{prop_l}\""),
        format!("property='{prop_l}'"),
        format!("name=\"{prop_l}\""),
        format!("name='{prop_l}'"),
    ];
    for pat in &needles {
        let mut from = 0usize;
        while let Some(rel) = low[from..].find(pat.as_str()) {
            let pos = from + rel;
            let tag_start = html[..floor_char_boundary(html, pos)]
                .rfind("<meta")
                .unwrap_or_else(|| floor_char_boundary(html, pos.saturating_sub(200)));
            let tag_end_rel = html[ceil_char_boundary(html, pos)..]
                .find('>')
                .map(|i| ceil_char_boundary(html, pos) + i + 1)
                .unwrap_or_else(|| ceil_char_boundary(html, (pos + 400).min(html.len())));
            let tag = &html[tag_start..tag_end_rel];
            let tag_low = tag.to_ascii_lowercase();
            for quote in ['"', '\''] {
                let marker = format!("content={quote}");
                if let Some(c_pos) = tag_low.find(&marker) {
                    let after = &tag[c_pos + marker.len()..];
                    if let Some(q_end) = after.find(quote) {
                        let val = decode_html_entities(&unescape_json_url(&after[..q_end]));
                        if !val.is_empty() {
                            return Some(val);
                        }
                    }
                }
            }
            from = pos + pat.len();
        }
    }
    None
}

fn extract_urls_matching(haystack: &str, prefix: &str, exts: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    let mut search_from = 0usize;
    while let Some(rel) = haystack[search_from..].find(prefix) {
        let abs = search_from + rel;
        let tail = &haystack[abs..];
        let end = tail
            .find(|c: char| matches!(c, '"' | '\'' | '<' | '>' | ' ' | '\n' | '\r' | ')'))
            .unwrap_or_else(|| floor_char_boundary(tail, tail.len().min(320)));
        let candidate = unescape_json_url(&tail[..end]);
        let path_part = candidate.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
        if exts.iter().any(|ext| path_part.ends_with(ext))
            && !is_ignored_pinimg_url(&candidate)
            && !found.contains(&candidate)
        {
            found.push(candidate);
        }
        search_from = abs + prefix.len();
        if found.len() >= 12 {
            break;
        }
    }
    found
}

fn extract_pinimg_video_urls(haystack: &str) -> (Vec<String>, Vec<String>) {
    let normalized = haystack
        .replace("\\u002F", "/")
        .replace("\\u002f", "/")
        .replace("\\/", "/");
    let mut mp4 = Vec::new();
    let mut m3u8 = Vec::new();
    for prefix in ["https://v1.pinimg.com/videos/", "https://v.pinimg.com/videos/"] {
        for u in extract_urls_matching(&normalized, prefix, &[".mp4"]) {
            if !mp4.contains(&u) {
                mp4.push(u);
            }
        }
        for u in extract_urls_matching(&normalized, prefix, &[".m3u8"]) {
            if !m3u8.contains(&u) {
                m3u8.push(u);
            }
        }
    }
    mp4.sort_by_key(|u| {
        let low = u.to_ascii_lowercase();
        if low.contains("1080") {
            0
        } else if low.contains("720w") || low.contains("720p") || low.contains("expmp4") {
            1
        } else if low.contains("540") || low.contains("480") {
            2
        } else {
            3
        }
    });
    (mp4, m3u8)
}

fn extract_json_u64(haystack: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\":");
    let pos = haystack.find(&needle)?;
    let rest = haystack[pos + needle.len()..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u64>().ok().filter(|&v| v > 0)
}

fn extract_video_meta_from_json(haystack: &str, video_url: &str) -> (Option<u64>, Option<u64>, Option<i64>) {
    let norm = haystack
        .replace("\\u002F", "/")
        .replace("\\u002f", "/")
        .replace("\\/", "/");
    let scope = if let Some(pos) = norm.find(video_url) {
        let start = floor_char_boundary(&norm, pos.saturating_sub(250));
        let end = ceil_char_boundary(&norm, (pos + video_url.len() + 250).min(norm.len()));
        &norm[start..end]
    } else {
        norm.as_str()
    };
    let width = extract_json_u64(scope, "width");
    let height = extract_json_u64(scope, "height");
    let duration_sec = extract_json_u64(scope, "duration")
        .or_else(|| extract_json_u64(&norm, "totalVideoDuration"))
        .map(|d| if d > 600 { ((d as f64) / 1000.0).round() as i64 } else { d as i64 });
    (width, height, duration_sec)
}

fn pick_best_image_url(urls: &[String]) -> Option<String> {
    urls.iter()
        .find(|u| u.contains("/originals/"))
        .or_else(|| urls.iter().find(|u| u.contains("/736x/")))
        .or_else(|| urls.iter().find(|u| u.contains("/564x/")))
        .or_else(|| urls.first())
        .cloned()
}

fn filename_stem_from_url(url: &str) -> Option<String> {
    let clean = url.split(['?', '#']).next()?;
    let last = clean.rsplit('/').next()?;
    if last.len() >= 4 {
        Some(last.to_ascii_lowercase())
    } else {
        None
    }
}

fn extract_relay_pin_scripts<'a>(html: &'a str, pin_id: &str) -> Vec<&'a str> {
    let mut matches = Vec::new();
    let entity_pat = format!("\"entityId\":\"{pin_id}\"");
    let id_pat = format!("\"id\":\"{pin_id}\"");
    let encoded_pat = format!("pinId%22%3A%22{pin_id}");
    let mut from = 0usize;

    while let Some(rel) = html[from..].find("<script") {
        let tag_start = from + rel;
        let Some(open_end_rel) = html[tag_start..].find('>') else {
            break;
        };
        let open_end = tag_start + open_end_rel + 1;
        let open_tag = &html[tag_start..open_end];
        let Some(close_rel) = html[open_end..].find("</script>") else {
            break;
        };
        let body = &html[open_end..open_end + close_rel];
        from = open_end + close_rel + 9;

        let is_relay = open_tag.contains("data-relay-completed-request")
            || body.contains("__PWS_RELAY_REGISTER_COMPLETED_REQUEST__");
        if !is_relay {
            continue;
        }
        let is_pin_query = body.contains("v3GetPinQueryv2") || body.contains("PinResponse");
        let matches_id =
            body.contains(&entity_pat) || body.contains(&id_pat) || body.contains(&encoded_pat);
        if is_pin_query && matches_id {
            matches.push(body);
        }
    }
    matches
}

fn extract_json_ld_media(html: &str, fallback_title: &str, og_image: Option<&str>, final_url: &str) -> Option<PinterestMedia> {
    let low = html.to_ascii_lowercase();
    let open = "<script type=\"application/ld+json\">";
    let mut from = 0usize;
    while let Some(rel) = low[from..].find(open) {
        let abs = from + rel + open.len();
        let Some(close_rel) = low[abs..].find("</script>") else {
            break;
        };
        let raw_json = html[abs..abs + close_rel].trim();
        from = abs + close_rel + 9;
        let Ok(val) = serde_json::from_str::<Value>(raw_json) else {
            continue;
        };
        let items: Vec<&Value> = if let Some(arr) = val.as_array() {
            arr.iter().collect()
        } else {
            vec![&val]
        };
        for item in items {
            let kind_str = item["@type"].as_str().unwrap_or("");
            let title = item["name"]
                .as_str()
                .or_else(|| item["headline"].as_str())
                .map(|s| decode_html_entities(s).chars().take(160).collect::<String>())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| fallback_title.to_string());

            if kind_str.eq_ignore_ascii_case("VideoObject") {
                if let Some(content_url) = item["contentUrl"].as_str().map(unescape_json_url) {
                    let low_u = content_url.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
                    if low_u.ends_with(".mp4") || low_u.ends_with(".m3u8") {
                        let thumb = item["thumbnailUrl"]
                            .as_str()
                            .map(unescape_json_url)
                            .or_else(|| og_image.map(str::to_string));
                        return Some(PinterestMedia {
                            title,
                            media_kind: "video".to_string(),
                            media_urls: vec![content_url],
                            thumbnail: thumb,
                            final_url: final_url.to_string(),
                            is_hls: low_u.ends_with(".m3u8"),
                            width: item["width"].as_u64(),
                            height: item["height"].as_u64(),
                            duration_sec: None,
                        });
                    }
                }
            }

            if matches!(kind_str, "ImageObject" | "SocialMediaPosting") {
                let raw_img = item["image"]
                    .as_str()
                    .or_else(|| item["contentUrl"].as_str())
                    .map(unescape_json_url);
                if let Some(img) = raw_img.filter(|u| u.contains("i.pinimg.com/") && !is_ignored_pinimg_url(u)) {
                    let is_gif = img.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase().ends_with(".gif");
                    let mut urls = Vec::new();
                    if let Some(orig) = upgrade_pinimg_original(&img) {
                        urls.push(orig);
                    }
                    if !urls.contains(&img) {
                        urls.push(img.clone());
                    }
                    return Some(PinterestMedia {
                        title,
                        media_kind: if is_gif { "gif" } else { "image" }.to_string(),
                        media_urls: urls,
                        thumbnail: Some(og_image.map(str::to_string).unwrap_or(img)),
                        final_url: final_url.to_string(),
                        is_hls: false,
                        width: item["width"].as_u64(),
                        height: item["height"].as_u64(),
                        duration_sec: None,
                    });
                }
            }
        }
    }
    None
}

fn find_pin_data_window<'a>(html: &'a str, pin_id: &str) -> Option<&'a str> {
    let patterns = [format!("\"entityId\":\"{pin_id}\""), format!("\"id\":\"{pin_id}\"")];
    let pos = patterns.iter().find_map(|pat| html.find(pat.as_str()))?;
    let start = floor_char_boundary(html, pos.saturating_sub(4_000));
    let mut end = ceil_char_boundary(html, (pos + 32_000).min(html.len()));
    let after = &html[pos..end];
    for stop in ["\"relatedPins\"", "\"recommendations\""] {
        if let Some(rel) = after.find(stop) {
            end = end.min(floor_char_boundary(html, pos + rel));
        }
    }
    Some(&html[start..end])
}

fn build_ordered_image_urls(primary: &str, candidates: &[String]) -> Vec<String> {
    let stem = filename_stem_from_url(primary);
    let mut ordered = Vec::new();
    if let Some(orig) = upgrade_pinimg_original(primary) {
        ordered.push(orig);
    }
    if !ordered.contains(&primary.to_string()) {
        ordered.push(primary.to_string());
    }
    for u in candidates {
        if is_ignored_pinimg_url(u) {
            continue;
        }
        if let Some(ref s) = stem {
            if filename_stem_from_url(u).as_deref() != Some(s.as_str()) {
                continue;
            }
        }
        if !ordered.contains(u) {
            ordered.push(u.clone());
        }
    }
    ordered
}

fn extract_video_from_block(block: &str, title: &str, og_image: Option<&str>, final_url: &str) -> Option<PinterestMedia> {
    let (mp4, m3u8) = extract_pinimg_video_urls(block);
    if mp4.is_empty() && m3u8.is_empty() {
        return None;
    }
    let is_hls = mp4.is_empty();
    let urls = if is_hls { m3u8 } else { mp4 };
    let (width, height, duration_sec) = extract_video_meta_from_json(block, &urls[0]);
    Some(PinterestMedia {
        title: title.to_string(),
        media_kind: "video".to_string(),
        media_urls: urls,
        thumbnail: og_image.map(str::to_string),
        final_url: final_url.to_string(),
        is_hls,
        width,
        height,
        duration_sec,
    })
}

pub fn parse_pinterest_html(html: &str, final_url: &str) -> Option<PinterestMedia> {
    let title = extract_meta_content(html, "og:title")
        .unwrap_or_else(|| "Pinterest Pin".to_string())
        .chars()
        .take(160)
        .collect::<String>();
    let og_image = extract_meta_content(html, "og:image").filter(|u| !is_ignored_pinimg_url(u));
    let og_video = extract_meta_content(html, "og:video")
        .or_else(|| extract_meta_content(html, "og:video:url"))
        .or_else(|| extract_meta_content(html, "og:video:secure_url"))
        .or_else(|| extract_meta_content(html, "twitter:player:stream"));

    if let Some(ld) = extract_json_ld_media(html, &title, og_image.as_deref(), final_url) {
        return Some(ld);
    }

    if let Some(pin_id) = extract_pin_id(final_url) {
        for script in extract_relay_pin_scripts(html, &pin_id) {
            if let Some(vid) = extract_video_from_block(script, &title, og_image.as_deref(), final_url) {
                return Some(vid);
            }
            let gifs = extract_urls_matching(script, "https://i.pinimg.com/", &[".gif"]);
            if let Some(best_gif) = pick_best_image_url(&gifs) {
                return Some(PinterestMedia {
                    title,
                    media_kind: "gif".to_string(),
                    media_urls: build_ordered_image_urls(&best_gif, &gifs),
                    thumbnail: Some(og_image.unwrap_or(best_gif)),
                    final_url: final_url.to_string(),
                    is_hls: false,
                    width: None,
                    height: None,
                    duration_sec: None,
                });
            }
        }

        if let Some(win) = find_pin_data_window(html, &pin_id) {
            if let Some(vid) = extract_video_from_block(win, &title, og_image.as_deref(), final_url) {
                return Some(vid);
            }
            let gifs = extract_urls_matching(win, "https://i.pinimg.com/", &[".gif"]);
            if let Some(best_gif) = pick_best_image_url(&gifs) {
                return Some(PinterestMedia {
                    title,
                    media_kind: "gif".to_string(),
                    media_urls: build_ordered_image_urls(&best_gif, &gifs),
                    thumbnail: Some(og_image.unwrap_or(best_gif)),
                    final_url: final_url.to_string(),
                    is_hls: false,
                    width: None,
                    height: None,
                    duration_sec: None,
                });
            }
        }
    }

    if let Some(v) = og_video {
        let low_v = v.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
        if low_v.ends_with(".mp4") || low_v.ends_with(".m3u8") {
            return Some(PinterestMedia {
                title,
                media_kind: "video".to_string(),
                media_urls: vec![v],
                thumbnail: og_image,
                final_url: final_url.to_string(),
                is_hls: low_v.ends_with(".m3u8"),
                width: None,
                height: None,
                duration_sec: None,
            });
        }
    }

    if let Some(og) = og_image {
        let path_part = og.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
        let is_gif = path_part.ends_with(".gif");
        let matching = if is_gif {
            extract_urls_matching(html, "https://i.pinimg.com/", &[".gif"])
        } else {
            extract_urls_matching(html, "https://i.pinimg.com/", &[".jpg", ".jpeg", ".png", ".webp"])
        };
        return Some(PinterestMedia {
            title,
            media_kind: if is_gif { "gif" } else { "image" }.to_string(),
            media_urls: build_ordered_image_urls(&og, &matching),
            thumbnail: Some(og),
            final_url: final_url.to_string(),
            is_hls: false,
            width: None,
            height: None,
            duration_sec: None,
        });
    }

    if let Some(vid) = extract_video_from_block(html, &title, None, final_url) {
        return Some(vid);
    }
    let img_urls = extract_urls_matching(html, "https://i.pinimg.com/", &[".jpg", ".jpeg", ".png", ".webp", ".gif"]);
    let best = pick_best_image_url(&img_urls)?;
    let is_gif = best.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase().ends_with(".gif");
    Some(PinterestMedia {
        title,
        media_kind: if is_gif { "gif" } else { "image" }.to_string(),
        media_urls: build_ordered_image_urls(&best, &img_urls),
        thumbnail: Some(best),
        final_url: final_url.to_string(),
        is_hls: false,
        width: None,
        height: None,
        duration_sec: None,
    })
}

pub async fn resolve_pinterest_media(url: &str) -> Result<PinterestMedia> {
    let (html, final_url) = fetcher::fetch_text_with_url(url, MAX_PINTEREST_HTML_BYTES).await?;
    parse_pinterest_html(&html, final_url.as_str())
        .ok_or_else(|| "Could not extract media from this Pinterest pin.".to_string())
}

pub async fn fetch_pinterest_preview(url: &str) -> Result<Value> {
    let media = resolve_pinterest_media(url).await?;
    Ok(json!({
        "title": media.title,
        "thumbnail": media.thumbnail,
        "uploader": "Pinterest",
        "duration": media.duration_sec,
        "width": media.width,
        "height": media.height,
        "fps": Value::Null,
        "media_kind": media.media_kind,
        "platform": "Pinterest",
        "items": []
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_pinterest_url() {
        assert!(is_pinterest_url("https://www.pinterest.com/pin/123456789/"));
        assert!(is_pinterest_url("https://pin.it/abcXYZ"));
        assert!(is_pinterest_url("https://jp.pinterest.com/pin/999/"));
        assert!(!is_pinterest_url("https://evilpinterest.com/pin/1"));
        assert!(!is_pinterest_url("https://youtu.be/_xwOiIMM2a4"));
    }

    #[test]
    fn test_upgrade_pinimg_original() {
        assert_eq!(
            upgrade_pinimg_original("https://i.pinimg.com/736x/ab/cd/ef.jpg"),
            Some("https://i.pinimg.com/originals/ab/cd/ef.jpg".to_string())
        );
        assert_eq!(
            upgrade_pinimg_original("https://i.pinimg.com/originals/ab/cd/ef.png"),
            Some("https://i.pinimg.com/originals/ab/cd/ef.png".to_string())
        );
    }

    #[test]
    fn test_extract_meta_utf8_vietnamese_and_emoji_no_panic() {
        let pad = "Ảnh đẹp 🍁".repeat(12);
        let html = format!(
            r#"<html><head>{pad}<meta property="og:title" content="Ảnh đẹp &#x27;Mùa thu&#x27; &amp; &quot;Hà Nội&quot; 🍁" />{pad}<meta property="og:image" content="https://i.pinimg.com/736x/11/22/33.jpg" /></head></html>"#
        );
        let parsed = parse_pinterest_html(&html, "https://www.pinterest.com/pin/123456/").unwrap();
        assert_eq!(parsed.title, "Ảnh đẹp 'Mùa thu' & \"Hà Nội\" 🍁");
        assert_eq!(parsed.media_kind, "image");
    }

    #[test]
    fn test_pin_image_not_hijacked_by_related_video_or_avatar() {
        let html = r#"
            <img src="https://i.pinimg.com/75x75_RS/avatar.jpg" />
            <meta property="og:title" content="Art Piece" />
            <meta property="og:image" content="https://i.pinimg.com/736x/11/22/33.jpg" />
            <script>{"related":[{"url":"https://v1.pinimg.com/videos/mc/720p/other.mp4"},{"gif":"https://i.pinimg.com/originals/other.gif"}]}</script>
        "#;
        let img = parse_pinterest_html(html, "https://www.pinterest.com/pin/987654/").unwrap();
        assert_eq!(img.media_kind, "image");
        assert_eq!(img.media_urls[0], "https://i.pinimg.com/originals/11/22/33.jpg");
        assert_eq!(img.media_urls[1], "https://i.pinimg.com/736x/11/22/33.jpg");
    }

    #[test]
    fn test_pin_json_ld_video_object() {
        let html = r#"
            <script type="application/ld+json">{"@type":"VideoObject","contentUrl":"https://v1.pinimg.com/videos/mc/720p/aa/bb/cc.mp4","thumbnailUrl":"https://i.pinimg.com/736x/aa/bb/cc.jpg","name":"Demo &amp; Clip"}</script>
        "#;
        let vid = parse_pinterest_html(html, "https://www.pinterest.com/pin/3/").unwrap();
        assert_eq!(vid.media_kind, "video");
        assert!(!vid.is_hls);
        assert_eq!(vid.title, "Demo & Clip");
        assert_eq!(vid.media_urls[0], "https://v1.pinimg.com/videos/mc/720p/aa/bb/cc.mp4");
    }

    #[test]
    fn test_pin_relay_story_video_1106900414712298888() {
        let html = r#"
            <meta property="og:title" content="Pin Video" />
            <meta property="og:image" content="https://i.pinimg.com/736x/17/53/ac/1753acbf32b26fdddf4b8f3a0fc5e714.jpg" />
            <script data-relay-completed-request="true" type="text/javascript">window.__PWS_RELAY_REGISTER_COMPLETED_REQUEST__("%7B%22variables%22%3A%7B%22pinId%22%3A%221106900414712298888%22%7D%7D", {"data":{"v3GetPinQueryv2":{"__typename":"PinResponse","data":{"entityId":"1106900414712298888","videos":null,"storyPinData":{"pages":[{"blocks":[{"__typename":"StoryPinVideoBlock","videoDataV2":{"videoListMobile":{"vHLSV3MOBILE":{"url":"https://v1.pinimg.com/videos/iht/hls/0c/a3/cb/0ca3cb97af3bd215ee5f2e7452513570.m3u8","width":576,"height":918,"duration":9507}},"videoList720P":{"v720P":{"url":"https://v1.pinimg.com/videos/iht/expMp4/0c/a3/cb/0ca3cb97af3bd215ee5f2e7452513570_720w.mp4","width":576,"height":918,"duration":9507}}}}]}]}}}}})</script>
            <script data-relay-completed-request="true" type="text/javascript">window.__PWS_RELAY_REGISTER_COMPLETED_REQUEST__("%7B%22variables%22%3A%7B%22pinId%22%3A%22999999999%22%7D%7D", {"data":{"v3GetPinQueryv2":{"__typename":"PinResponse","data":{"entityId":"999999999","videos":{"url":"https://v1.pinimg.com/videos/mc/1080p/wrong.mp4"}}}}})</script>
        "#;
        let vid = parse_pinterest_html(html, "https://www.pinterest.com/pin/1106900414712298888/").unwrap();
        assert_eq!(vid.media_kind, "video");
        assert!(!vid.is_hls);
        assert_eq!(
            vid.media_urls[0],
            "https://v1.pinimg.com/videos/iht/expMp4/0c/a3/cb/0ca3cb97af3bd215ee5f2e7452513570_720w.mp4"
        );
        assert_eq!(vid.width, Some(576));
        assert_eq!(vid.height, Some(918));
        assert_eq!(vid.duration_sec, Some(10));
    }

    #[test]
    fn test_pin_escaped_v_pinimg_and_twitter_player_stream() {
        let html_meta = r#"
            <meta property="og:title" content="Twitter Stream" />
            <meta name="twitter:player:stream" content="https://v.pinimg.com/videos/mc/720p/stream.mp4" />
        "#;
        let v1 = parse_pinterest_html(html_meta, "https://www.pinterest.com/pin/5555/").unwrap();
        assert_eq!(v1.media_kind, "video");
        assert_eq!(v1.media_urls[0], "https://v.pinimg.com/videos/mc/720p/stream.mp4");

        let html_escaped = r#"
            <script>{"entityId":"77777","url":"https:\/\/v.pinimg.com\/videos\/mc\/720p\/escaped.mp4"}</script>
        "#;
        let v2 = parse_pinterest_html(html_escaped, "https://www.pinterest.com/pin/77777/").unwrap();
        assert_eq!(v2.media_kind, "video");
        assert_eq!(v2.media_urls[0], "https://v.pinimg.com/videos/mc/720p/escaped.mp4");
    }
}
