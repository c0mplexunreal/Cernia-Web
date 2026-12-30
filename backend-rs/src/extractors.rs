use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use reqwest::Url;

pub const MAX_ALBUM_ITEMS: usize = 25;
const CACHE_TTL: Duration = Duration::from_secs(600);
const CACHE_MAX_ENTRIES: usize = 64;

#[derive(Debug, Clone, Serialize)]
pub struct ExtractedItem {
    pub index: usize,
    pub kind: String,
    pub url: String,
    pub thumbnail: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub label: String,
}

#[derive(Debug, Clone)]
pub struct ExtractedPost {
    pub title: String,
    pub platform: String,
    pub media_kind: String,
    pub items: Vec<ExtractedItem>,
    pub thumbnail: Option<String>,
    pub uploader: Option<String>,
    pub duration: Option<i64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub referer: Option<String>,
    pub embedded_video_url: Option<String>,
}

impl ExtractedPost {
    pub fn to_preview_json(&self) -> Value {
        let items: Vec<Value> = self
            .items
            .iter()
            .take(MAX_ALBUM_ITEMS)
            .map(|it| {
                json!({
                    "index": it.index,
                    "kind": it.kind,
                    "thumbnail": it.thumbnail.as_deref().or(if it.kind == "image" { Some(it.url.as_str()) } else { None }),
                    "width": it.width,
                    "height": it.height,
                    "label": it.label,
                })
            })
            .collect();
        json!({
            "title": truncate_chars(&self.title, 160),
            "thumbnail": self.thumbnail,
            "uploader": self.uploader,
            "duration": self.duration,
            "width": self.width,
            "height": self.height,
            "fps": Value::Null,
            "page_count": if self.items.len() > 1 { json!(self.items.len()) } else { Value::Null },
            "media_kind": self.media_kind,
            "platform": self.platform,
            "items": items,
        })
    }
}

fn cache() -> &'static Mutex<HashMap<String, (Instant, ExtractedPost)>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, ExtractedPost)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn cache_post(url: &str, post: &ExtractedPost) {
    let key = url.trim().to_string();
    let Ok(mut map) = cache().lock() else {
        return;
    };
    let now = Instant::now();
    map.retain(|_, (ts, _)| now.duration_since(*ts) < CACHE_TTL);
    if map.len() >= CACHE_MAX_ENTRIES {
        if let Some(oldest) = map.iter().min_by_key(|(_, (ts, _))| *ts).map(|(k, _)| k.clone()) {
            map.remove(&oldest);
        }
    }
    map.insert(key, (now, post.clone()));
}

pub fn get_cached_post(url: &str) -> Option<ExtractedPost> {
    let key = url.trim();
    let Ok(mut map) = cache().lock() else {
        return None;
    };
    let (ts, post) = map.get(key)?;
    if Instant::now().duration_since(*ts) < CACHE_TTL {
        Some(post.clone())
    } else {
        map.remove(key);
        None
    }
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

pub fn decode_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp..];
        let Some(semi) = after[..after.len().min(12)].find(';') else {
            out.push('&');
            rest = &after[1..];
            continue;
        };
        let entity = &after[1..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "#39" | "#039" => Some('\''),
            "nbsp" => Some(' '),
            s if s.starts_with("#x") || s.starts_with("#X") => {
                u32::from_str_radix(&s[2..], 16).ok().and_then(char::from_u32)
            }
            s if s.starts_with('#') => s[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        if let Some(ch) = decoded {
            out.push(ch);
            rest = &after[semi + 1..];
        } else {
            out.push('&');
            rest = &after[1..];
        }
    }
    out.push_str(rest);
    out
}

pub fn unescape_json_url(raw: &str) -> String {
    decode_html_entities(raw)
        .replace("\\u002F", "/")
        .replace("\\u002f", "/")
        .replace("\\u0026", "&")
        .replace("\\u0025", "%")
        .replace("\\/", "/")
        .replace('\\', "")
        .trim()
        .to_string()
}

pub fn detect_platform_key(raw_url: &str) -> &'static str {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return "direct";
    };
    let host = parsed
        .host_str()
        .unwrap_or("")
        .to_ascii_lowercase()
        .trim_start_matches("www.")
        .trim_start_matches("m.")
        .trim_start_matches("mobile.")
        .trim_start_matches("web.")
        .trim_start_matches("mbasic.")
        .trim_start_matches("old.")
        .trim_start_matches("np.")
        .to_string();
    if host.contains("youtube.com") || host == "youtu.be" {
        "youtube"
    } else if host.contains("tiktok.com") {
        "tiktok"
    } else if host.contains("instagram.com") || host == "instagr.am" {
        "instagram"
    } else if host.contains("facebook.com")
        || host == "fb.watch"
        || host == "fb.com"
        || host == "fb.me"
    {
        "facebook"
    } else if host == "x.com"
        || host.contains("twitter.com")
        || host == "t.co"
        || host == "fxtwitter.com"
        || host == "vxtwitter.com"
    {
        "x"
    } else if host == "pin.it" || crate::url_resolver::is_platform_host_allowed("pinterest", &host) {
        "pinterest"
    } else if host.contains("reddit.com") || host == "redd.it" || host == "v.redd.it" {
        "reddit"
    } else if host.contains("pixiv.net") || host.contains("pximg.net") {
        "pixiv"
    } else if host.contains("spotify.com") || host == "spotify.link" || host == "spoti.fi" {
        "spotify"
    } else if host.contains("soundcloud.com") {
        "soundcloud"
    } else if host == "threads.net"
        || host.ends_with(".threads.net")
        || host == "threads.com"
        || host.ends_with(".threads.com")
    {
        "threads"
    } else {
        "direct"
    }
}

fn find_attr_value(tag: &str, names: &[&str]) -> Option<String> {
    let low = tag.to_ascii_lowercase();
    for name in names {
        let needle = format!("{name}=");
        let mut start = 0;
        while let Some(pos) = low[start..].find(&needle) {
            let idx = start + pos;
            if idx > 0 {
                let prev = low.as_bytes()[idx - 1];
                if !prev.is_ascii_whitespace() {
                    start = idx + needle.len();
                    continue;
                }
            }
            let after = &tag[idx + needle.len()..];
            let quote = after.as_bytes().first().copied()?;
            if quote == b'"' || quote == b'\'' {
                let inner = &after[1..];
                if let Some(end) = inner.find(quote as char) {
                    return Some(decode_html_entities(&inner[..end]).trim().to_string());
                }
            }
            break;
        }
    }
    None
}

pub fn extract_og_meta(html: &str) -> HashMap<String, String> {
    let mut meta = HashMap::new();
    let low = html.to_ascii_lowercase();
    let mut pos = 0;
    while let Some(start) = low[pos..].find("<meta") {
        let abs = pos + start;
        let Some(end) = low[abs..].find('>') else {
            break;
        };
        let tag = &html[abs..abs + end + 1];
        pos = abs + end + 1;
        let Some(prop) = find_attr_value(tag, &["property", "name"]) else {
            continue;
        };
        let prop_low = prop.to_ascii_lowercase();
        let Some(key) = prop_low.strip_prefix("og:") else {
            continue;
        };
        if !matches!(key, "title" | "description" | "image" | "video") {
            continue;
        }
        if let Some(content) = find_attr_value(tag, &["content"]) {
            if !content.is_empty() {
                meta.entry(key.to_string()).or_insert(content);
            }
        }
    }
    meta
}

pub fn parse_opengraph_preview(html: &str, url: &str) -> Option<Value> {
    let og = extract_og_meta(html);
    let title = og.get("title").cloned();
    let image = og.get("image").cloned().filter(|u| u.starts_with("http://") || u.starts_with("https://"));
    if title.is_none() && image.is_none() {
        return None;
    }
    let plat = detect_platform_key(url);
    let plat_label = if plat == "direct" {
        Value::Null
    } else if plat == "x" {
        json!("X")
    } else {
        json!(capitalize(plat))
    };
    let final_title = title.unwrap_or_else(|| {
        Url::parse(url.trim())
            .ok()
            .and_then(|u| u.path_segments().and_then(|s| s.last()).map(str::to_string))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Media".to_string())
    });
    Some(json!({
        "title": truncate_chars(&final_title, 160),
        "thumbnail": image,
        "uploader": Value::Null,
        "duration": Value::Null,
        "width": Value::Null,
        "height": Value::Null,
        "fps": Value::Null,
        "media_kind": "image",
        "platform": plat_label,
        "items": []
    }))
}

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn extract_script_by_id(html: &str, id: &str) -> Option<String> {
    let low = html.to_ascii_lowercase();
    let id_pat_dq = format!("id=\"{}\"", id.to_ascii_lowercase());
    let id_pat_sq = format!("id='{}'", id.to_ascii_lowercase());
    let id_pos = low.find(&id_pat_dq).or_else(|| low.find(&id_pat_sq))?;
    let tag_end = html[id_pos..].find('>')? + id_pos + 1;
    let close = low[tag_end..].find("</script>")?;
    Some(html[tag_end..tag_end + close].to_string())
}

fn extract_json_after_marker(text: &str, marker: &str) -> Option<Value> {
    let idx = text.find(marker)?;
    let rest = &text[idx + marker.len()..];
    let brace = rest.find('{')?;
    let json_slice = &rest[brace..];
    let mut de = serde_json::Deserializer::from_str(json_slice);
    serde::Deserialize::deserialize(&mut de).ok()
}

fn find_first_key<'a>(node: &'a Value, target: &str) -> Option<&'a Value> {
    match node {
        Value::Object(map) => {
            if let Some(v) = map.get(target) {
                return Some(v);
            }
            for v in map.values() {
                if let Some(found) = find_first_key(v, target) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for item in arr {
                if let Some(found) = find_first_key(item, target) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn runs_to_text(obj: &Value) -> String {
    if let Some(s) = obj.get("simpleText").and_then(Value::as_str) {
        return s.trim().to_string();
    }
    if let Some(arr) = obj.get("runs").and_then(Value::as_array) {
        let mut buf = String::new();
        for r in arr {
            if let Some(t) = r.get("text").and_then(Value::as_str) {
                buf.push_str(t);
            }
        }
        return buf.trim().to_string();
    }
    String::new()
}

fn url_ext(raw_url: &str) -> String {
    Url::parse(raw_url)
        .ok()
        .and_then(|u| {
            u.path_segments()
                .and_then(|s| s.last())
                .and_then(|last| last.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()))
        })
        .unwrap_or_default()
}

pub fn extract_x_tweet_id(raw_url: &str) -> Option<String> {
    let parsed = Url::parse(raw_url.trim()).ok()?;
    let host = parsed
        .host_str()?
        .to_ascii_lowercase()
        .trim_start_matches("www.")
        .trim_start_matches("m.")
        .trim_start_matches("mobile.")
        .to_string();
    if !matches!(host.as_str(), "x.com" | "twitter.com" | "fxtwitter.com" | "vxtwitter.com") {
        return None;
    }
    let path = parsed.path();
    let after = path
        .split_once("/statuses/")
        .or_else(|| path.split_once("/status/"))?
        .1;
    let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() { None } else { Some(digits) }
}

fn float_to_js_base36(value: f64) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if !value.is_finite() || value <= 0.0 {
        return "0".to_string();
    }
    let bits = value.to_bits();
    let exp_bits = ((bits >> 52) & 0x7ff) as i32;
    let frac_bits = bits & ((1u64 << 52) - 1);
    let mant = if exp_bits == 0 { frac_bits } else { (1u64 << 52) | frac_bits };
    let exp2 = if exp_bits == 0 { -1074 } else { exp_bits - 1023 - 52 };

    let int_part = value.floor() as u128;
    let int_str = if int_part == 0 {
        "0".to_string()
    } else {
        let mut n = int_part;
        let mut chars = Vec::new();
        while n > 0 {
            chars.push(DIGITS[(n % 36) as usize] as char);
            n /= 36;
        }
        chars.iter().rev().collect()
    };

    if exp2 >= 0 {
        return int_str;
    }
    let shift = (-exp2) as u32;
    if shift > 110 {
        return int_str;
    }
    let denom = 1i128 << shift;
    let scaled_val = (mant as i128) * 2;
    let scaled_lo = scaled_val - 1;
    let scaled_hi = scaled_val + 1;
    let scaled_denom = denom * 2;
    let int_scaled = (int_part as i128) * scaled_denom;

    let mut rem_val = scaled_val - int_scaled;
    let mut rem_lo = scaled_lo - int_scaled;
    let mut rem_hi = scaled_hi - int_scaled;
    if int_scaled > scaled_lo && int_scaled < scaled_hi {
        return int_str;
    }

    let mut frac_str = String::new();
    for _ in 0..32 {
        rem_val *= 36;
        rem_lo *= 36;
        rem_hi *= 36;
        let d_val = rem_val / scaled_denom;
        let d_lo = d_val * scaled_denom;
        let d_hi = (d_val + 1) * scaled_denom;
        if d_lo > rem_lo && d_lo < rem_hi {
            frac_str.push(DIGITS[d_val.clamp(0, 35) as usize] as char);
            break;
        }
        if d_hi > rem_lo && d_hi < rem_hi {
            frac_str.push(DIGITS[(d_val + 1).clamp(0, 35) as usize] as char);
            break;
        }
        frac_str.push(DIGITS[d_val.clamp(0, 35) as usize] as char);
        let sub = d_val * scaled_denom;
        rem_val -= sub;
        rem_lo -= sub;
        rem_hi -= sub;
    }
    let trimmed = frac_str.trim_end_matches('0');
    if trimmed.is_empty() { int_str } else { format!("{int_str}.{trimmed}") }
}

pub fn compute_x_syndication_token(tweet_id: &str) -> String {
    let Ok(id) = tweet_id.trim().parse::<u128>() else {
        return "0".to_string();
    };
    let val = (id as f64 / 1e15) * std::f64::consts::PI;
    float_to_js_base36(val)
        .chars()
        .filter(|c| *c != '0' && *c != '.')
        .collect()
}

pub fn parse_x_syndication_payload(raw_json: &str, url: &str) -> Option<ExtractedPost> {
    let data: Value = serde_json::from_str(raw_json).ok()?;
    if !data.is_object() {
        return None;
    }
    let text = data.get("text").and_then(Value::as_str).unwrap_or("").trim();
    let user = data.get("user");
    let uploader = user
        .and_then(|u| u.get("name").or_else(|| u.get("screen_name")))
        .and_then(Value::as_str)
        .map(|s| truncate_chars(s.trim(), 80))
        .filter(|s| !s.is_empty());

    let media_list = data
        .get("mediaDetails")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .or_else(|| {
            data.get("quoted_tweet")
                .and_then(|q| q.get("mediaDetails"))
                .and_then(Value::as_array)
        });

    let mut items = Vec::new();
    if let Some(list) = media_list {
        for entry in list {
            let mtype = entry
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            let poster = entry.get("media_url_https").and_then(Value::as_str);
            let orig = entry.get("original_info");
            let w = orig.and_then(|o| o.get("width")).and_then(Value::as_u64).map(|v| v as u32);
            let h = orig.and_then(|o| o.get("height")).and_then(Value::as_u64).map(|v| v as u32);

            if mtype == "photo" {
                if let Some(p) = poster.filter(|s| s.starts_with("http")) {
                    let full = if p.contains('?') { p.to_string() } else { format!("{p}?name=orig") };
                    items.push(ExtractedItem {
                        index: items.len() + 1,
                        kind: "image".into(),
                        url: full,
                        thumbnail: Some(p.to_string()),
                        width: w,
                        height: h,
                        label: format!("Photo {}", items.len() + 1),
                    });
                }
            } else if mtype == "video" || mtype == "animated_gif" {
                let variants = entry
                    .get("video_info")
                    .and_then(|v| v.get("variants"))
                    .and_then(Value::as_array);
                if let Some(vars) = variants {
                    let best = vars
                        .iter()
                        .filter(|v| {
                            v.get("content_type")
                                .and_then(Value::as_str)
                                .is_some_and(|ct| ct.eq_ignore_ascii_case("video/mp4"))
                                && v.get("url").and_then(Value::as_str).is_some()
                        })
                        .max_by_key(|v| v.get("bitrate").and_then(Value::as_u64).unwrap_or(0));
                    if let Some(b) = best {
                        let vurl = b.get("url").and_then(Value::as_str).unwrap_or("");
                        items.push(ExtractedItem {
                            index: items.len() + 1,
                            kind: "video".into(),
                            url: vurl.to_string(),
                            thumbnail: poster.map(str::to_string),
                            width: w,
                            height: h,
                            label: if mtype == "animated_gif" {
                                "GIF".into()
                            } else {
                                format!("Video {}", items.len() + 1)
                            },
                        });
                    }
                }
            }
        }
    }

    if items.is_empty() {
        if let Some(photos) = data.get("photos").and_then(Value::as_array) {
            for ph in photos {
                if let Some(u) = ph.get("url").and_then(Value::as_str) {
                    let full = if u.contains('?') { u.to_string() } else { format!("{u}?name=orig") };
                    items.push(ExtractedItem {
                        index: items.len() + 1,
                        kind: "image".into(),
                        url: full,
                        thumbnail: Some(u.to_string()),
                        width: ph.get("width").and_then(Value::as_u64).map(|v| v as u32),
                        height: ph.get("height").and_then(Value::as_u64).map(|v| v as u32),
                        label: format!("Photo {}", items.len() + 1),
                    });
                }
            }
        }
    }

    if items.is_empty() {
        if let Some(vobj) = data.get("video").and_then(Value::as_object) {
            if let Some(vars) = vobj.get("variants").and_then(Value::as_array) {
                let best = vars.iter().rev().find(|v| {
                    v.get("type")
                        .or_else(|| v.get("content_type"))
                        .and_then(Value::as_str)
                        .is_some_and(|ct| ct.eq_ignore_ascii_case("video/mp4"))
                        && v.get("src").or_else(|| v.get("url")).and_then(Value::as_str).is_some()
                });
                if let Some(b) = best {
                    let vurl = b.get("src").or_else(|| b.get("url")).and_then(Value::as_str).unwrap_or("");
                    items.push(ExtractedItem {
                        index: 1,
                        kind: "video".into(),
                        url: vurl.to_string(),
                        thumbnail: vobj.get("poster").and_then(Value::as_str).map(str::to_string),
                        width: None,
                        height: None,
                        label: "Video 1".into(),
                    });
                }
            }
        }
    }

    if items.is_empty() {
        return None;
    }
    let media_kind = if items.len() > 1 {
        "album"
    } else if items[0].kind == "video" {
        "video"
    } else {
        "image"
    };
    let first = &items[0];
    let title = if !text.is_empty() {
        truncate_chars(text, 160)
    } else {
        format!("X Post {}", extract_x_tweet_id(url).unwrap_or_default()).trim().to_string()
    };
    Some(ExtractedPost {
        title,
        platform: "X".into(),
        media_kind: media_kind.into(),
        thumbnail: first.thumbnail.clone().or_else(|| Some(first.url.clone())),
        uploader,
        duration: None,
        width: first.width,
        height: first.height,
        referer: None,
        embedded_video_url: None,
        items,
    })
}

pub fn is_facebook_story_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    if !(host.ends_with("facebook.com") || host == "fb.com") {
        return false;
    }
    let low = parsed.path().to_ascii_lowercase();
    low.contains("/stories/") || low.contains("/share/s/")
}

pub fn is_facebook_photo_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    if !host.ends_with("facebook.com") {
        return false;
    }
    let low = parsed.path().to_ascii_lowercase();
    let q_low = parsed.query().unwrap_or("").to_ascii_lowercase();
    let share_photo = low
        .strip_prefix("/share/")
        .and_then(|rest| rest.split('/').next())
        .is_some_and(|token| !token.is_empty() && !matches!(token, "v" | "r" | "s"));
    ["/photo", "/photos/", "/posts/", "/share/p/", "/permalink.php"]
        .iter()
        .any(|tok| low.contains(tok))
        || share_photo
        || q_low.contains("fbid=")
}

pub fn is_facebook_private_html(html: &str) -> bool {
    let low = html.to_ascii_lowercase();
    if ["photo_image", "viewer_image", "browser_native_hd_url", "playable_url"]
        .iter()
        .any(|ok| low.contains(ok))
    {
        return false;
    }
    let has_real_og_img = extract_og_meta(html)
        .get("image")
        .is_some_and(|u| !should_skip_fb_img(&u.to_ascii_lowercase()));
    if has_real_og_img {
        return false;
    }
    [
        "this content isn't available right now",
        "this content isn&#039;t available",
        "you must log in to continue",
        "log in to continue",
        "id=\"login_form\"",
        "action=\"/login",
        "this story is no longer available",
        "content not found",
        "private group",
    ]
    .iter()
    .any(|m| low.contains(m))
}

fn should_skip_fb_img(url_low: &str) -> bool {
    [
        "static.xx.fbcdn.net",
        "rsrc.php",
        "emoji.php",
        "safe_image.php",
        "/safe_image",
        "external.",
        "/images/fb_icon",
        "facebook.com/images/",
        "/images/emoji",
        "sprite",
        "favicon",
        "spacer.gif",
        "/v/t1.30497-1/",
        "/v/t39.30808-1/",
        "/v/t1.6435-1/",
        "/v/t1.0-1/",
        "t1.30497-1",
        "t39.30808-1",
        "84628273_176159830277856_",
        "453178253_471506465671661_",
        "profile_pic",
        "default_avatar",
        "silhouette",
        "p40x40",
        "s40x40",
        "p50x50",
        "s50x50",
        "p60x60",
        "s60x60",
        "p100x100",
        "s100x100",
        "p130x130",
        "s130x130",
        "p160x160",
        "s160x160",
        "p200x200",
        "s200x200",
        "cp0_dst-jpg_p",
        "dst-jpg_s100x100",
        "dst-jpg_p100x100",
        "e_blur",
    ]
    .iter()
    .any(|skip| url_low.contains(skip))
}

fn fb_image_dedup_key(raw_url: &str) -> String {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return raw_url.trim().split('?').next().unwrap_or("").to_string();
    };
    let basename = parsed.path().rsplit('/').next().unwrap_or("");
    if basename.len() >= 8 {
        basename.to_string()
    } else {
        parsed.path().to_string()
    }
}

fn fb_image_quality_score(url: &str, w: Option<u32>, h: Option<u32>) -> u64 {
    let has_stp = url.contains("stp=");
    if let (Some(wv), Some(hv)) = (w, h) {
        let mut score = wv as u64 * hv as u64;
        if !has_stp {
            score += 50_000_000;
        }
        score
    } else if has_stp {
        1_000_000
    } else {
        20_000_000
    }
}

fn extract_json_u32_field(body: &str, key: &str) -> Option<u32> {
    let needle = format!("\"{key}\"");
    let pos = body.find(&needle)?;
    let rest = body[pos + needle.len()..].trim_start();
    let rest = rest.strip_prefix(':')?.trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u32>().ok()
}

fn extract_json_uri_field(body: &str) -> Option<String> {
    let pos = body.find("\"uri\"")?;
    let rest = body[pos + 5..].trim_start().strip_prefix(':')?.trim_start();
    let inner = rest.strip_prefix('"')?;
    let end = inner.find('"')?;
    let val = &inner[..end];
    if val.starts_with("https:") { Some(val.to_string()) } else { None }
}

fn push_fb_img(
    items: &mut Vec<ExtractedItem>,
    seen: &mut HashMap<String, (usize, u64)>,
    raw_u: &str,
    w: Option<u32>,
    h: Option<u32>,
) {
    let clean = unescape_json_url(raw_u);
    if !clean.starts_with("http") {
        return;
    }
    if let (Some(wv), Some(hv)) = (w, h) {
        if wv.max(hv) < 240 || wv.min(hv) < 120 {
            return;
        }
    }
    if should_skip_fb_img(&clean.to_ascii_lowercase()) {
        return;
    }
    let key = fb_image_dedup_key(&clean);
    let score = fb_image_quality_score(&clean, w, h);
    if let Some(&(idx, best_score)) = seen.get(&key) {
        if score > best_score {
            seen.insert(key, (idx, score));
            items[idx] = ExtractedItem {
                index: idx + 1,
                kind: "image".into(),
                url: clean.clone(),
                thumbnail: Some(clean),
                width: w,
                height: h,
                label: format!("Photo {}", idx + 1),
            };
        }
        return;
    }
    let idx = items.len();
    seen.insert(key, (idx, score));
    items.push(ExtractedItem {
        index: idx + 1,
        kind: "image".into(),
        url: clean.clone(),
        thumbnail: Some(clean),
        width: w,
        height: h,
        label: format!("Photo {}", idx + 1),
    });
}

pub fn parse_facebook_public_html(html: &str, _url: &str) -> Option<ExtractedPost> {
    let og = extract_og_meta(html);
    let mut seen: HashMap<String, (usize, u64)> = HashMap::new();
    let mut items = Vec::new();

    let scan_image_keys = |keys: &[&str],
                               max_items: usize,
                               skip_object_context: bool,
                               items: &mut Vec<ExtractedItem>,
                               seen: &mut HashMap<String, (usize, u64)>| {
        for key in keys {
            let mut start = 0;
            while let Some(pos) = html[start..].find(key) {
                let abs = start + pos;
                start = abs + key.len();
                if skip_object_context {
                    let before = floor_char_boundary(html, abs.saturating_sub(160));
                    let context = html[before..abs].to_ascii_lowercase();
                    if ["profile_picture", "actor", "avatar", "author", "comment"]
                        .iter()
                        .any(|skip| context.contains(skip))
                    {
                        continue;
                    }
                }
                let after = html[start..].trim_start();
                let Some(rest) = after.strip_prefix(':').map(str::trim_start) else {
                    continue;
                };
                if !rest.starts_with('{') {
                    continue;
                }
                let max_end = rest.len().min(420);
                let window = &rest[..floor_char_boundary(rest, max_end)];
                let Some(close) = window.find('}') else {
                    continue;
                };
                let body = &window[1..close];
                if let Some(uri) = extract_json_uri_field(body) {
                    let w = extract_json_u32_field(body, "width");
                    let h = extract_json_u32_field(body, "height");
                    push_fb_img(items, seen, &uri, w, h);
                    if items.len() >= max_items {
                        break;
                    }
                }
            }
            if items.len() >= max_items {
                break;
            }
        }
    };

    scan_image_keys(
        &["\"viewer_image\"", "\"photo_image\"", "\"full_image\""],
        20,
        false,
        &mut items,
        &mut seen,
    );

    if let Some(og_img) = og.get("image") {
        push_fb_img(&mut items, &mut seen, og_img, None, None);
    }

    if items.is_empty() {
        scan_image_keys(&["\"image\""], 20, true, &mut items, &mut seen);
    }
    if items.is_empty() {
        let mut start = 0;
        while let Some(pos) = html[start..].find("scontent") {
            let abs = start + pos;
            start = abs + 8;
            let prefix_start = abs.saturating_sub(12);
            let slice_start = html[prefix_start..abs]
                .rfind("https:")
                .map(|i| prefix_start + i);
            let Some(u_start) = slice_start else {
                continue;
            };
            let rest = &html[u_start..];
            let end = rest
                .find(|c: char| matches!(c, '"' | '\'' | '<' | '>' | ' ' | '\n' | '\r' | '\t'))
                .unwrap_or(rest.len());
            let cand = &rest[..end];
            let cand_low = cand.to_ascii_lowercase();
            if ["-6/", "-2/", "-15/", "-10/", "-9/"]
                .iter()
                .any(|b| cand_low.contains(b))
                && [".jpg", ".jpeg", ".png", ".webp"].iter().any(|ext| cand_low.contains(ext))
            {
                push_fb_img(&mut items, &mut seen, cand, None, None);
                if items.len() >= 10 {
                    break;
                }
            }
        }
    }

    if items.is_empty() {
        return None;
    }
    for (i, item) in items.iter_mut().enumerate() {
        item.index = i + 1;
        item.label = format!("Photo {}", i + 1);
    }
    let media_kind = if items.len() > 1 { "album" } else { "image" };
    let title = og.get("title").cloned().unwrap_or_else(|| "Facebook Post".to_string());
    Some(ExtractedPost {
        title: truncate_chars(&title, 160),
        platform: "Facebook".into(),
        media_kind: media_kind.into(),
        thumbnail: items[0].thumbnail.clone(),
        uploader: None,
        duration: None,
        width: items[0].width,
        height: items[0].height,
        referer: None,
        embedded_video_url: None,
        items,
    })
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    if idx >= s.len() {
        return s.len();
    }
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

pub fn parse_gallery_dl_items(raw_json: &str, url: &str, platform_hint: &str) -> Option<ExtractedPost> {
    let entries: Value = serde_json::from_str(raw_json).ok()?;
    let arr = entries.as_array()?;
    if arr.is_empty() {
        return None;
    }

    let mut post_meta = serde_json::Map::new();
    let mut items: Vec<ExtractedItem> = Vec::new();
    let is_tiktok_photo = url.to_ascii_lowercase().contains("tiktok.com")
        && url.to_ascii_lowercase().contains("/photo/");
    let is_facebook = platform_hint.eq_ignore_ascii_case("facebook");
    let mut seen = HashSet::new();

    for entry in arr {
        let Some(ea) = entry.as_array() else {
            continue;
        };
        if ea.len() < 2 {
            continue;
        }
        let code = ea[0].as_i64().unwrap_or(-1);
        if code == 2 {
            if let Some(m) = ea[1].as_object() {
                for (k, v) in m {
                    post_meta.insert(k.clone(), v.clone());
                }
            }
        } else if code == 3 && ea.len() >= 3 {
            let Some(f_url) = ea[1].as_str() else {
                continue;
            };
            if !(f_url.starts_with("http://") || f_url.starts_with("https://")) {
                continue;
            }
            if is_facebook && should_skip_fb_img(&f_url.to_ascii_lowercase()) {
                continue;
            }
            let f_meta = ea[2].as_object();
            let ext = f_meta
                .and_then(|m| m.get("extension"))
                .and_then(Value::as_str)
                .map(|s| s.trim_start_matches('.').to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| url_ext(f_url));
            let is_video = matches!(ext.as_str(), "mp4" | "mov" | "mkv" | "webm" | "m4v" | "flv" | "ts");
            let dedup_key = if is_facebook && !is_video {
                fb_image_dedup_key(f_url)
            } else {
                f_url.to_string()
            };
            if !seen.insert(dedup_key) {
                continue;
            }

            if matches!(ext.as_str(), "mp3" | "m4a" | "ogg" | "wav" | "aac" | "opus") {
                continue;
            }

            if f_meta
                .and_then(|m| m.get("type"))
                .and_then(Value::as_str)
                .is_some_and(|t| t.eq_ignore_ascii_case("preview"))
            {
                let preview_thumb = if f_url.contains("pbs.twimg.com/") {
                    f_url.replace("name=orig", "name=medium")
                } else {
                    f_url.to_string()
                };
                for it in items.iter_mut().rev() {
                    if (it.kind == "video" || it.kind == "live_photo") && it.thumbnail.is_none() {
                        it.thumbnail = Some(preview_thumb);
                        break;
                    }
                }
                continue;
            }

            if items.len() >= MAX_ALBUM_ITEMS {
                continue;
            }

            let (kind, thumb, label) = if is_video {
                let k = if is_tiktok_photo { "live_photo" } else { "video" };
                let th = f_meta
                    .and_then(|m| {
                        m.get("thumbnail")
                            .or_else(|| m.get("cover"))
                            .and_then(Value::as_str)
                    })
                    .or_else(|| {
                        post_meta
                            .get("thumbnail")
                            .or_else(|| post_meta.get("cover"))
                            .and_then(Value::as_str)
                    })
                    .filter(|s| s.starts_with("http"))
                    .map(str::to_string);
                let lb = if k == "live_photo" {
                    format!("Live Photo {}", items.len() + 1)
                } else {
                    format!("Video {}", items.len() + 1)
                };
                if !post_meta.contains_key("duration") {
                    if let Some(d) = f_meta.and_then(|m| m.get("duration")) {
                        post_meta.insert("duration".into(), d.clone());
                    }
                }
                (k, th, lb)
            } else {
                let th = if f_url.contains("pbs.twimg.com/media/") {
                    f_url.replace("name=orig", "name=medium")
                } else {
                    f_url.to_string()
                };
                let lb = if is_tiktok_photo {
                    format!("Slide {}", items.len() + 1)
                } else {
                    format!("Photo {}", items.len() + 1)
                };
                ("image", Some(th), lb)
            };

            if let Some(m) = f_meta {
                for key in ["title", "desc", "description", "caption", "content", "author", "user", "uploader", "username", "nick", "category", "width", "height"] {
                    if !post_meta.contains_key(key) {
                        if let Some(v) = m.get(key) {
                            post_meta.insert(key.into(), v.clone());
                        }
                    }
                }
            }
            let w = f_meta.and_then(|m| m.get("width")).and_then(Value::as_u64).map(|v| v as u32);
            let h = f_meta.and_then(|m| m.get("height")).and_then(Value::as_u64).map(|v| v as u32);
            items.push(ExtractedItem {
                index: items.len() + 1,
                kind: kind.into(),
                url: f_url.to_string(),
                thumbnail: thumb,
                width: w,
                height: h,
                label,
            });
        }
    }

    if items.is_empty() {
        return None;
    }

    let title = ["title", "desc", "description", "caption", "content"]
        .iter()
        .find_map(|k| post_meta.get(*k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()))
        .map(|s| truncate_chars(s, 160))
        .unwrap_or_else(|| {
            Url::parse(url.trim())
                .ok()
                .and_then(|u| u.path_segments().and_then(|s| s.last()).map(str::to_string))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Media".to_string())
        });

    let uploader = ["author", "user", "uploader", "username", "nick"]
        .iter()
        .find_map(|k| {
            let v = post_meta.get(*k)?;
            if let Some(obj) = v.as_object() {
                ["nickname", "name", "nick", "uniqueId", "unique_id", "username"]
                    .iter()
                    .find_map(|sub| obj.get(*sub).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()))
                    .map(|s| truncate_chars(s, 80))
            } else {
                v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(|s| truncate_chars(s, 80))
            }
        });

    let cat = post_meta
        .get("category")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(if platform_hint.is_empty() { "Media" } else { platform_hint });
    let platform = if matches!(cat.to_ascii_lowercase().as_str(), "twitter" | "x") {
        "X".to_string()
    } else {
        capitalize(cat)
    };
    let media_kind = if items.len() > 1 {
        "album"
    } else if items[0].kind == "video" || items[0].kind == "live_photo" {
        "video"
    } else {
        "image"
    };
    let duration = post_meta
        .get("duration")
        .and_then(Value::as_f64)
        .filter(|d| *d > 0.0)
        .map(|d| d.round() as i64);
    let first_thumb = items.iter().find_map(|it| it.thumbnail.clone());

    Some(ExtractedPost {
        title,
        platform,
        media_kind: media_kind.into(),
        thumbnail: first_thumb,
        uploader,
        duration,
        width: items[0].width,
        height: items[0].height,
        referer: None,
        embedded_video_url: None,
        items,
    })
}

pub fn extract_pixiv_illust_id(raw_url: &str) -> Option<String> {
    let parsed = Url::parse(raw_url.trim()).ok()?;
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    if !host.contains("pixiv.net") {
        return None;
    }
    if let Some((_, rest)) = parsed.path().split_once("/artworks/") {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            return Some(digits);
        }
    }
    for (k, v) in parsed.query_pairs() {
        if k == "illust_id" && v.chars().all(|c| c.is_ascii_digit()) && !v.is_empty() {
            return Some(v.into_owned());
        }
    }
    None
}

pub fn parse_pixiv_ajax_payload(raw_json: &str) -> Option<(String, Option<String>, Option<String>, Option<u32>, Option<u32>, usize)> {
    let data: Value = serde_json::from_str(raw_json).ok()?;
    if data.get("error").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let body = data.get("body")?;
    let title = body
        .get("title")
        .or_else(|| body.get("illustTitle"))
        .and_then(Value::as_str)
        .unwrap_or("Pixiv Artwork")
        .trim()
        .to_string();
    let uploader = body
        .get("userName")
        .and_then(Value::as_str)
        .map(|s| truncate_chars(s.trim(), 80))
        .filter(|s| !s.is_empty());
    let orig_url = body
        .get("urls")
        .and_then(|u| u.get("original").or_else(|| u.get("regular")).or_else(|| u.get("small")))
        .and_then(Value::as_str)
        .filter(|s| s.starts_with("http"))
        .map(str::to_string);
    let w = body.get("width").and_then(Value::as_u64).map(|v| v as u32);
    let h = body.get("height").and_then(Value::as_u64).map(|v| v as u32);
    let page_count = body.get("pageCount").and_then(Value::as_u64).unwrap_or(1).max(1) as usize;
    Some((truncate_chars(&title, 160), uploader, orig_url, w, h, page_count))
}

pub fn parse_pixiv_pages_payload(raw_json: &str) -> Vec<String> {
    let Ok(data) = serde_json::from_str::<Value>(raw_json) else {
        return Vec::new();
    };
    if data.get("error").and_then(Value::as_bool) == Some(true) {
        return Vec::new();
    }
    let Some(arr) = data.get("body").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .take(MAX_ALBUM_ITEMS)
        .filter_map(|p| {
            p.get("urls")
                .and_then(|u| u.get("original").or_else(|| u.get("regular")))
                .and_then(Value::as_str)
                .filter(|s| s.starts_with("http"))
                .map(str::to_string)
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct SpotifyMeta {
    pub title: String,
    pub artist: Option<String>,
    pub thumbnail: Option<String>,
    pub duration: Option<i64>,
}

pub fn extract_spotify_track_id(raw_url: &str) -> Option<String> {
    let parsed = Url::parse(raw_url.trim()).ok()?;
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    if !host.ends_with("spotify.com") {
        return None;
    }
    let (_, after) = parsed.path().split_once("/track/")?;
    let id: String = after.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
    if (10..=40).contains(&id.len()) { Some(id) } else { None }
}

pub fn parse_spotify_embed_html(html: &str) -> Option<SpotifyMeta> {
    let raw_json = extract_script_by_id(html, "__NEXT_DATA__")?;
    let payload: Value = serde_json::from_str(&raw_json).ok()?;
    let entity = find_first_key(&payload, "entity")?;
    let title = entity
        .get("name")
        .or_else(|| entity.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.to_ascii_lowercase().starts_with("spotify"))?;

    let mut artists = Vec::new();
    if let Some(arr) = entity.get("artists").and_then(Value::as_array) {
        for a in arr {
            if let Some(name) = a.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                artists.push(name.to_string());
            }
        }
    }
    if artists.is_empty() {
        if let Some(sub) = entity.get("subtitle").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            artists.push(sub.to_string());
        }
    }

    let mut thumb = None;
    let mut best_w: i64 = -1;
    let lists = [
        entity.get("visualIdentity").and_then(|v| v.get("image")).and_then(Value::as_array),
        entity.get("coverArt").and_then(|c| c.get("sources")).and_then(Value::as_array),
    ];
    for lst in lists.into_iter().flatten() {
        for entry in lst {
            let Some(u) = entry.get("url").and_then(Value::as_str) else {
                continue;
            };
            let w = entry
                .get("maxWidth")
                .or_else(|| entry.get("width"))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if w >= best_w {
                best_w = w;
                thumb = Some(u.to_string());
            }
        }
    }
    let duration = entity
        .get("duration")
        .and_then(Value::as_f64)
        .filter(|ms| *ms > 0.0)
        .map(|ms| (ms / 1000.0).round() as i64);

    Some(SpotifyMeta {
        title: truncate_chars(title, 160),
        artist: if artists.is_empty() {
            None
        } else {
            Some(truncate_chars(&artists.join(", "), 100))
        },
        thumbnail: thumb,
        duration,
    })
}

pub fn parse_spotify_oembed_json(raw_json: &str) -> Option<SpotifyMeta> {
    let data: Value = serde_json::from_str(raw_json).ok()?;
    let title = data
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.to_ascii_lowercase().starts_with("spotify"))?;
    let thumb = data
        .get("thumbnail_url")
        .and_then(Value::as_str)
        .filter(|s| s.starts_with("http"))
        .map(str::to_string);
    Some(SpotifyMeta {
        title: truncate_chars(title, 160),
        artist: None,
        thumbnail: thumb,
        duration: None,
    })
}

pub fn parse_spotify_meta_html(html: &str) -> Option<SpotifyMeta> {
    let og = extract_og_meta(html);
    let raw_title = og.get("title")?.trim();
    let title = raw_title
        .split(" | Spotify")
        .next()
        .unwrap_or(raw_title)
        .trim();
    if title.is_empty() || title.to_ascii_lowercase().starts_with("spotify") {
        return None;
    }
    let artist = og.get("description").and_then(|d| {
        let parts: Vec<&str> = d.split(" · ").collect();
        if parts.len() >= 2 {
            Some(truncate_chars(parts[0].trim(), 100))
        } else {
            None
        }
    });
    Some(SpotifyMeta {
        title: truncate_chars(title, 160),
        artist,
        thumbnail: og.get("image").cloned().filter(|u| u.starts_with("http")),
        duration: None,
    })
}

pub fn upgrade_soundcloud_thumb(url: &str) -> String {
    let clean = url.trim();
    for ext in [".jpg", ".jpeg", ".png", ".webp"] {
        if let Some(stem) = clean.strip_suffix(ext) {
            for suffix in ["-large", "-t300x300", "-t200x200", "-t120x120", "-small", "-tiny"] {
                if let Some(base) = stem.strip_suffix(suffix) {
                    return format!("{base}-t500x500{ext}");
                }
            }
        }
    }
    clean.to_string()
}

fn upgrade_yt_image_url(raw: &str) -> String {
    let mut clean = raw.trim().to_string();
    if clean.starts_with("//") {
        clean = format!("https:{clean}");
    }
    if let Some(pos) = clean.rfind("=s") {
        let after = &clean[pos + 2..];
        if after.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return format!("{}=s0", &clean[..pos]);
        }
    }
    clean
}

pub fn is_youtube_post_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    if !host.contains("youtube.com") {
        return false;
    }
    parsed.path().contains("/post/")
        || (parsed.path().contains("/community") && parsed.query_pairs().any(|(k, _)| k == "lb"))
}

pub fn parse_youtube_post_html(html: &str) -> Option<ExtractedPost> {
    let data = extract_json_after_marker(html, "var ytInitialData =")
        .or_else(|| extract_json_after_marker(html, "window[\"ytInitialData\"] ="))
        .or_else(|| extract_json_after_marker(html, "ytInitialData ="));

    let mut items = Vec::new();
    let mut title = String::new();
    let mut uploader = None;
    let mut embedded_video_url = None;

    if let Some(ref root) = data {
        if let Some(post) = find_first_key(root, "backstagePostRenderer") {
            let up = runs_to_text(post.get("authorText").unwrap_or(&Value::Null));
            if !up.is_empty() {
                uploader = Some(truncate_chars(&up, 80));
            }
            title = truncate_chars(&runs_to_text(post.get("contentText").unwrap_or(&Value::Null)), 160);
            if let Some(att) = post.get("backstageAttachment") {
                if let Some(imgs) = att.get("postMultiImageRenderer").and_then(|m| m.get("images")).and_then(Value::as_array) {
                    for wrap in imgs.iter().take(MAX_ALBUM_ITEMS) {
                        if let Some(thumbs) = wrap.get("backstageImageRenderer").and_then(|b| b.get("image")).and_then(|i| i.get("thumbnails")).and_then(Value::as_array) {
                            if let Some(best) = thumbs.last() {
                                if let Some(u) = best.get("url").and_then(Value::as_str) {
                                    let full = upgrade_yt_image_url(u);
                                    items.push(ExtractedItem {
                                        index: items.len() + 1,
                                        kind: "image".into(),
                                        url: full.clone(),
                                        thumbnail: Some(full),
                                        width: best.get("width").and_then(Value::as_u64).map(|v| v as u32),
                                        height: best.get("height").and_then(Value::as_u64).map(|v| v as u32),
                                        label: format!("Image {}", items.len() + 1),
                                    });
                                }
                            }
                        }
                    }
                } else if let Some(thumbs) = att.get("backstageImageRenderer").and_then(|b| b.get("image")).and_then(|i| i.get("thumbnails")).and_then(Value::as_array) {
                    if let Some(best) = thumbs.last() {
                        if let Some(u) = best.get("url").and_then(Value::as_str) {
                            let full = upgrade_yt_image_url(u);
                            items.push(ExtractedItem {
                                index: 1,
                                kind: "image".into(),
                                url: full.clone(),
                                thumbnail: Some(full),
                                width: best.get("width").and_then(Value::as_u64).map(|v| v as u32),
                                height: best.get("height").and_then(Value::as_u64).map(|v| v as u32),
                                label: "Image 1".into(),
                            });
                        }
                    }
                } else if let Some(vid) = att.get("videoRenderer").and_then(|v| v.get("videoId")).and_then(Value::as_str) {
                    let vurl = format!("https://www.youtube.com/watch?v={vid}");
                    embedded_video_url = Some(vurl.clone());
                    let vthumb = att
                        .get("videoRenderer")
                        .and_then(|v| v.get("thumbnail"))
                        .and_then(|t| t.get("thumbnails"))
                        .and_then(Value::as_array)
                        .and_then(|a| a.last())
                        .and_then(|t| t.get("url"))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    items.push(ExtractedItem {
                        index: 1,
                        kind: "video".into(),
                        url: vurl,
                        thumbnail: vthumb,
                        width: None,
                        height: None,
                        label: "Attached Video".into(),
                    });
                }
            }
        }
    }

    if items.is_empty() {
        let og = extract_og_meta(html);
        if let Some(img) = og.get("image").filter(|u| u.starts_with("http")) {
            let full = upgrade_yt_image_url(img);
            items.push(ExtractedItem {
                index: 1,
                kind: "image".into(),
                url: full.clone(),
                thumbnail: Some(full),
                width: None,
                height: None,
                label: "Post Image".into(),
            });
            if title.is_empty() {
                title = og.get("title").cloned().unwrap_or_default();
            }
        }
    }

    if items.is_empty() {
        return None;
    }
    let media_kind = if embedded_video_url.is_some() {
        "video"
    } else if items.len() > 1 {
        "album"
    } else {
        "image"
    };
    Some(ExtractedPost {
        title: if title.is_empty() { "YouTube Community Post".into() } else { truncate_chars(&title, 160) },
        platform: "YouTube Post".into(),
        media_kind: media_kind.into(),
        thumbnail: items[0].thumbnail.clone().or_else(|| Some(items[0].url.clone())),
        uploader,
        duration: None,
        width: items[0].width,
        height: items[0].height,
        referer: None,
        embedded_video_url,
        items,
    })
}

pub fn is_youtube_channel_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    if !host.contains("youtube.com") {
        return false;
    }
    let path = parsed.path();
    if path.contains("/post/") || path.contains("/watch") || path.contains("/shorts/") {
        return false;
    }
    path.starts_with("/@")
        || path.starts_with("/channel/UC")
        || path.starts_with("/c/")
        || path.starts_with("/user/")
}

pub fn parse_youtube_channel_avatar_html(html: &str) -> Option<ExtractedPost> {
    let data = extract_json_after_marker(html, "var ytInitialData =")
        .or_else(|| extract_json_after_marker(html, "window[\"ytInitialData\"] ="))
        .or_else(|| extract_json_after_marker(html, "ytInitialData ="));
    let mut avatar_url = None;
    let mut channel_name = String::new();

    if let Some(ref root) = data {
        if let Some(meta) = find_first_key(root, "channelMetadataRenderer") {
            channel_name = meta.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string();
            avatar_url = meta
                .get("avatar")
                .and_then(|a| a.get("thumbnails"))
                .and_then(Value::as_array)
                .and_then(|a| a.last())
                .and_then(|t| t.get("url"))
                .and_then(Value::as_str)
                .map(upgrade_yt_image_url);
        }
        if avatar_url.is_none() {
            avatar_url = find_first_key(root, "avatarViewModel")
                .and_then(|a| a.get("image"))
                .and_then(|i| i.get("sources"))
                .and_then(Value::as_array)
                .and_then(|a| a.last())
                .and_then(|t| t.get("url"))
                .and_then(Value::as_str)
                .map(upgrade_yt_image_url);
        }
    }
    if avatar_url.is_none() {
        let og = extract_og_meta(html);
        if let Some(img) = og.get("image").filter(|u| u.starts_with("http")) {
            avatar_url = Some(upgrade_yt_image_url(img));
            if channel_name.is_empty() {
                channel_name = og
                    .get("title")
                    .map(|t| t.trim_end_matches(" - YouTube").trim().to_string())
                    .unwrap_or_default();
            }
        }
    }
    let url = avatar_url?;
    let title = if channel_name.is_empty() {
        "YouTube Channel Avatar".to_string()
    } else {
        truncate_chars(&format!("{channel_name} - Avatar"), 160)
    };
    Some(ExtractedPost {
        title,
        platform: "YouTube Avatar".into(),
        media_kind: "image".into(),
        thumbnail: Some(url.clone()),
        uploader: if channel_name.is_empty() { None } else { Some(truncate_chars(&channel_name, 80)) },
        duration: None,
        width: None,
        height: None,
        referer: None,
        embedded_video_url: None,
        items: vec![ExtractedItem {
            index: 1,
            kind: "image".into(),
            url: url.clone(),
            thumbnail: Some(url),
            width: None,
            height: None,
            label: "Channel Avatar (HD)".into(),
        }],
    })
}

pub fn is_tiktok_profile_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    if !host.ends_with("tiktok.com") {
        return false;
    }
    let trimmed = parsed.path().trim_end_matches('/');
    trimmed.starts_with("/@") && !trimmed[2..].contains('/') && trimmed.len() > 2
}

pub fn parse_tiktok_profile_avatar_html(html: &str, url: &str) -> Option<ExtractedPost> {
    let mut avatar_url = None;
    let mut nickname = String::new();
    let mut unique_id = String::new();

    if let Some(raw_json) = extract_script_by_id(html, "__UNIVERSAL_DATA_FOR_REHYDRATION__") {
        if let Ok(data) = serde_json::from_str::<Value>(&raw_json) {
            if let Some(user) = find_first_key(&data, "userInfo").and_then(|u| u.get("user")) {
                nickname = user.get("nickname").and_then(Value::as_str).unwrap_or("").trim().to_string();
                unique_id = user.get("uniqueId").and_then(Value::as_str).unwrap_or("").trim().to_string();
                for k in ["avatarLarger", "avatarMedium", "avatarThumb"] {
                    if let Some(u) = user.get(k).and_then(Value::as_str).filter(|s| s.starts_with("http")) {
                        avatar_url = Some(u.to_string());
                        break;
                    }
                }
            }
        }
    }
    if avatar_url.is_none() {
        if let Some(pos) = html.find("\"avatarLarger\"") {
            let after = html[pos + 14..].trim_start().strip_prefix(':').map(str::trim_start);
            if let Some(rest) = after.and_then(|s| s.strip_prefix('"')) {
                if let Some(end) = rest.find('"') {
                    let u = unescape_json_url(&rest[..end]);
                    if u.starts_with("http") {
                        avatar_url = Some(u);
                    }
                }
            }
        }
    }
    if avatar_url.is_none() {
        let og = extract_og_meta(html);
        if let Some(img) = og.get("image").filter(|u| u.starts_with("http")) {
            avatar_url = Some(img.clone());
            if nickname.is_empty() {
                nickname = og.get("title").map(|t| t.split('(').next().unwrap_or(t).trim().to_string()).unwrap_or_default();
            }
        }
    }
    let av = avatar_url?;
    let handle = if !unique_id.is_empty() {
        unique_id
    } else {
        Url::parse(url.trim())
            .ok()
            .map(|u| u.path().trim_matches('/').trim_start_matches('@').to_string())
            .unwrap_or_default()
    };
    let display = if !nickname.is_empty() {
        nickname
    } else if !handle.is_empty() {
        format!("@{handle}")
    } else {
        "TikTok User".to_string()
    };
    Some(ExtractedPost {
        title: truncate_chars(&format!("{display} - Avatar"), 160),
        platform: "TikTok Avatar".into(),
        media_kind: "image".into(),
        thumbnail: Some(av.clone()),
        uploader: if handle.is_empty() { Some(display) } else { Some(format!("@{handle}")) },
        duration: None,
        width: None,
        height: None,
        referer: None,
        embedded_video_url: None,
        items: vec![ExtractedItem {
            index: 1,
            kind: "image".into(),
            url: av.clone(),
            thumbnail: Some(av),
            width: None,
            height: None,
            label: "Profile Avatar (HD)".into(),
        }],
    })
}

pub fn extract_youtube_video_id(raw_url: &str) -> Option<String> {
    let parsed = Url::parse(raw_url.trim()).ok()?;
    let host = parsed
        .host_str()?
        .to_ascii_lowercase()
        .trim_start_matches("www.")
        .trim_start_matches("m.")
        .to_string();
    let cand = if host == "youtu.be" {
        parsed.path_segments()?.next()?.to_string()
    } else if host.contains("youtube.com") {
        let p = parsed.path();
        if p == "/watch" {
            parsed.query_pairs().find(|(k, _)| k == "v")?.1.into_owned()
        } else if let Some(rest) = p
            .strip_prefix("/shorts/")
            .or_else(|| p.strip_prefix("/embed/"))
            .or_else(|| p.strip_prefix("/live/"))
        {
            rest.split('/').next()?.to_string()
        } else {
            return None;
        }
    } else {
        return None;
    };
    if cand.len() == 11 && cand.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        Some(cand)
    } else {
        None
    }
}

fn fb_video_dedup_key(raw_url: &str) -> String {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return raw_url.trim().split('?').next().unwrap_or("").to_ascii_lowercase();
    };
    let basename = parsed.path().rsplit('/').next().unwrap_or("");
    let mut key = if basename.len() >= 8 {
        basename.to_ascii_lowercase()
    } else {
        parsed.path().to_ascii_lowercase()
    };
    if let Some(stem) = key.strip_suffix(".mp4") {
        let trimmed = stem
            .strip_suffix("_hd")
            .or_else(|| stem.strip_suffix("_sd"))
            .unwrap_or(stem);
        key = format!("{trimmed}.mp4");
    }
    key
}

fn collect_best_fb_story_thumb(
    html: &str,
    photo_post: Option<&ExtractedPost>,
    img_items: &mut Vec<ExtractedItem>,
) -> Option<ExtractedItem> {
    let mut seen: HashMap<String, (usize, u64)> = HashMap::new();
    for key in [
        "\"viewer_image\"",
        "\"photo_image\"",
        "\"full_image\"",
        "\"previewImage\"",
        "\"preferred_thumbnail\"",
    ] {
        let mut start = 0;
        while let Some(pos) = html[start..].find(key) {
            let abs = start + pos;
            start = abs + key.len();
            let Some(rest) = html[start..]
                .trim_start()
                .strip_prefix(':')
                .map(str::trim_start)
            else {
                continue;
            };
            if let Some(inner) = rest.strip_prefix('"') {
                let Some(end) = inner.find('"') else {
                    continue;
                };
                push_fb_img(img_items, &mut seen, &inner[..end], None, None);
            } else if rest.starts_with('{') {
                let window = &rest[..floor_char_boundary(rest, rest.len().min(420))];
                let Some(close) = window.find('}') else {
                    continue;
                };
                let body = &window[1..close];
                if let Some(uri) = extract_json_uri_field(body) {
                    let w = extract_json_u32_field(body, "width");
                    let h = extract_json_u32_field(body, "height");
                    push_fb_img(img_items, &mut seen, &uri, w, h);
                }
            }
        }
    }
    if let Some(og_img) = extract_og_meta(html).get("image") {
        push_fb_img(img_items, &mut seen, og_img, None, None);
    }
    if let Some(pp) = photo_post {
        for it in &pp.items {
            push_fb_img(img_items, &mut seen, &it.url, it.width, it.height);
        }
    }
    img_items
        .iter()
        .max_by_key(|it| fb_image_quality_score(&it.url, it.width, it.height))
        .cloned()
}

pub fn parse_facebook_story_html(html: &str, url: &str) -> Option<ExtractedPost> {
    let scan_story_videos = |keys: &[&str]| {
        let mut found = Vec::new();
        let mut seen_keys = HashSet::new();
        for key in keys {
            let mut start = 0;
            while let Some(pos) = html[start..].find(key) {
                let abs = start + pos;
                start = abs + key.len();
                let Some(rest) = html[start..].trim_start().strip_prefix(':').map(str::trim_start)
                else {
                    continue;
                };
                let Some(inner) = rest.strip_prefix('"') else {
                    continue;
                };
                let Some(end) = inner.find('"') else {
                    continue;
                };
                let clean = unescape_json_url(&inner[..end]);
                let path = clean.split('?').next().unwrap_or(&clean).to_ascii_lowercase();
                if !clean.starts_with("http")
                    || [".jpg", ".png", ".webp"].iter().any(|ext| path.ends_with(ext))
                    || !seen_keys.insert(fb_video_dedup_key(&clean))
                {
                    continue;
                }
                found.push(ExtractedItem {
                    index: found.len() + 1,
                    kind: "video".into(),
                    url: clean,
                    thumbnail: None,
                    width: None,
                    height: None,
                    label: format!("Story Video {}", found.len() + 1),
                });
                if found.len() >= 15 {
                    break;
                }
            }
            if found.len() >= 15 {
                break;
            }
        }
        found
    };

    let mut items = scan_story_videos(&[
        "\"browser_native_hd_url\"",
        "\"playable_url_quality_hd\"",
    ]);
    if items.is_empty() {
        items = scan_story_videos(&["\"browser_native_sd_url\"", "\"playable_url\""]);
    }
    if items.is_empty() {
        items = scan_story_videos(&["\"progressive_url\""]);
    }

    let photo_post = parse_facebook_public_html(html, url);
    let mut img_items = Vec::new();
    let best_thumb = collect_best_fb_story_thumb(html, photo_post.as_ref(), &mut img_items);
    if items.is_empty() && !img_items.is_empty() {
        items = img_items
            .into_iter()
            .enumerate()
            .map(|(i, mut it)| {
                it.index = i + 1;
                it.label = format!("Story Photo {}", i + 1);
                it
            })
            .collect();
    } else if let Some(thumb) = best_thumb.as_ref() {
        for it in &mut items {
            if it.thumbnail.is_none() {
                it.thumbnail = Some(thumb.url.clone());
            }
        }
    }

    if items.is_empty() {
        return None;
    }
    let og = extract_og_meta(html);
    let media_kind = if items.len() > 1 {
        "album"
    } else if items[0].kind == "video" {
        "video"
    } else {
        "image"
    };
    Some(ExtractedPost {
        title: truncate_chars(og.get("title").map(String::as_str).unwrap_or("Facebook Story"), 160),
        platform: "Facebook Story".into(),
        media_kind: media_kind.into(),
        thumbnail: best_thumb
            .as_ref()
            .map(|t| t.url.clone())
            .or_else(|| items[0].thumbnail.clone()),
        uploader: None,
        duration: None,
        width: items[0].width,
        height: items[0].height,
        referer: None,
        embedded_video_url: None,
        items,
    })
}

pub fn parse_tiktok_story_html(html: &str) -> Option<ExtractedPost> {
    parse_tiktok_rehydration_html(html, true)
}

pub fn parse_tiktok_photo_html(html: &str) -> Option<ExtractedPost> {
    parse_tiktok_rehydration_html(html, false)
}

fn parse_tiktok_rehydration_html(html: &str, is_story: bool) -> Option<ExtractedPost> {
    let raw_json = extract_script_by_id(html, "__UNIVERSAL_DATA_FOR_REHYDRATION__")?;
    let data: Value = serde_json::from_str(&raw_json).ok()?;
    let item_struct = find_first_key(&data, "itemStruct")?;
    let desc = item_struct
        .get("desc")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, 160))
        .unwrap_or_else(|| if is_story { "TikTok Story" } else { "TikTok Photo" }.to_string());
    let uploader = item_struct
        .get("author")
        .and_then(|a| a.get("nickname").or_else(|| a.get("uniqueId")))
        .and_then(Value::as_str)
        .map(|s| truncate_chars(s.trim(), 80))
        .filter(|s| !s.is_empty());

    let mut items = Vec::new();
    if let Some(imgs) = item_struct
        .get("imagePost")
        .and_then(|p| p.get("images"))
        .and_then(Value::as_array)
    {
        for img in imgs.iter().take(MAX_ALBUM_ITEMS) {
            if let Some(u) = img
                .get("imageURL")
                .and_then(|iu| iu.get("urlList"))
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(Value::as_str)
                .filter(|s| s.starts_with("http"))
            {
                items.push(ExtractedItem {
                    index: items.len() + 1,
                    kind: "image".into(),
                    url: u.to_string(),
                    thumbnail: Some(u.to_string()),
                    width: img.get("imageWidth").and_then(Value::as_u64).map(|v| v as u32),
                    height: img.get("imageHeight").and_then(Value::as_u64).map(|v| v as u32),
                    label: format!(
                        "{} {}",
                        if is_story { "Story Slide" } else { "Slide" },
                        items.len() + 1
                    ),
                });
            }
        }
    }

    if items.is_empty() {
        if let Some(vid) = item_struct.get("video") {
            let play = vid
                .get("downloadAddr")
                .or_else(|| vid.get("playAddr"))
                .and_then(Value::as_str)
                .filter(|s| s.starts_with("http"));
            let cover = vid
                .get("originCover")
                .or_else(|| vid.get("cover"))
                .and_then(Value::as_str)
                .filter(|s| s.starts_with("http"))
                .map(str::to_string);
            if let Some(play_url) = play {
                items.push(ExtractedItem {
                    index: 1,
                    kind: "video".into(),
                    url: play_url.to_string(),
                    thumbnail: cover,
                    width: vid.get("width").and_then(Value::as_u64).map(|v| v as u32),
                    height: vid.get("height").and_then(Value::as_u64).map(|v| v as u32),
                    label: if is_story { "Story Video" } else { "Video" }.into(),
                });
            }
        }
    }

    if items.is_empty() {
        return None;
    }
    let media_kind = if items.len() > 1 {
        "album"
    } else if items[0].kind == "video" {
        "video"
    } else {
        "image"
    };
    Some(ExtractedPost {
        title: desc,
        platform: if is_story { "TikTok Story" } else { "TikTok Photo" }.into(),
        media_kind: media_kind.into(),
        thumbnail: items[0].thumbnail.clone(),
        uploader,
        duration: None,
        width: items[0].width,
        height: items[0].height,
        referer: None,
        embedded_video_url: None,
        items,
    })
}

pub fn is_instagram_story_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    host.ends_with("instagram.com") && parsed.path().to_ascii_lowercase().starts_with("/stories/")
}

pub fn is_tiktok_story_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url.trim()) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    host.ends_with("tiktok.com") && parsed.path().to_ascii_lowercase().contains("/story/")
}

pub fn normalize_tiktok_story_to_video_url(raw_url: &str) -> Option<String> {
    let parsed = Url::parse(raw_url.trim()).ok()?;
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    if !host.ends_with("tiktok.com") {
        return None;
    }
    let path = parsed.path().trim_matches('/');
    let mut parts = path.split('/');
    let user = parts.next()?.strip_prefix('@')?;
    let seg = parts.next()?;
    let id = parts.next()?;
    if seg.eq_ignore_ascii_case("story") && !user.is_empty() && id.chars().all(|c| c.is_ascii_digit()) && !id.is_empty() {
        Some(format!("https://www.tiktok.com/@{user}/video/{id}"))
    } else {
        None
    }
}

const MAX_THREADS_JSON_DEPTH: usize = 64;

pub fn extract_threads_shortcode(raw_url: &str) -> Option<String> {
    let parsed = Url::parse(raw_url.trim()).ok()?;
    let segs: Vec<&str> = parsed.path_segments()?.filter(|s| !s.is_empty()).collect();
    let idx = segs.iter().position(|s| *s == "post" || *s == "t")?;
    let code = *segs.get(idx + 1)?;
    if (5..=40).contains(&code.len())
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        Some(code.to_string())
    } else {
        None
    }
}

fn is_valid_threads_media_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let low = raw.trim().to_ascii_lowercase();
    !low.contains("rsrc.php") && !low.contains("emoji") && !low.contains("blank.gif")
}

fn threads_pick_image(media: &Value) -> Option<(String, Option<u32>, Option<u32>)> {
    let candidates = media
        .get("image_versions2")?
        .get("candidates")?
        .as_array()?;
    candidates
        .iter()
        .filter_map(|c| {
            let url = c.get("url").and_then(Value::as_str)?;
            if !is_valid_threads_media_url(url) {
                return None;
            }
            Some((
                url.to_string(),
                c.get("width").and_then(Value::as_u64).map(|v| v as u32),
                c.get("height").and_then(Value::as_u64).map(|v| v as u32),
            ))
        })
        .max_by_key(|(_, w, _)| *w)
}

fn threads_pick_video(media: &Value) -> Option<(String, Option<u32>, Option<u32>)> {
    let versions = media.get("video_versions")?.as_array()?;
    versions
        .iter()
        .filter_map(|v| {
            let url = v.get("url").and_then(Value::as_str)?;
            if !is_valid_threads_media_url(url) {
                return None;
            }
            let width = v
                .get("width")
                .and_then(Value::as_u64)
                .map(|x| x as u32)
                .or_else(|| {
                    media
                        .get("original_width")
                        .and_then(Value::as_u64)
                        .map(|x| x as u32)
                });
            let height = v
                .get("height")
                .and_then(Value::as_u64)
                .map(|x| x as u32)
                .or_else(|| {
                    media
                        .get("original_height")
                        .and_then(Value::as_u64)
                        .map(|x| x as u32)
                });
            Some((url.to_string(), width, height))
        })
        .max_by_key(|(_, w, h)| w.unwrap_or(0) as u64 * h.unwrap_or(0) as u64)
}

fn threads_media_item(media: &Value, index: usize) -> Option<ExtractedItem> {
    let image = threads_pick_image(media);
    if let Some((url, width, height)) = threads_pick_video(media) {
        return Some(ExtractedItem {
            index,
            kind: "video".into(),
            url,
            thumbnail: image.map(|(url, _, _)| url),
            width,
            height,
            label: format!("Video {index}"),
        });
    }
    let (url, width, height) = image?;
    Some(ExtractedItem {
        index,
        kind: "image".into(),
        url: url.clone(),
        thumbnail: Some(url),
        width,
        height,
        label: format!("Photo {index}"),
    })
}

fn find_threads_post_json<'a>(node: &'a Value, code: &str, depth: usize) -> Option<&'a Value> {
    if depth > MAX_THREADS_JSON_DEPTH {
        return None;
    }
    if node.get("code").and_then(Value::as_str) == Some(code) {
        return Some(node);
    }
    match node {
        Value::Object(map) => map
            .values()
            .find_map(|v| find_threads_post_json(v, code, depth + 1)),
        Value::Array(arr) => arr
            .iter()
            .find_map(|v| find_threads_post_json(v, code, depth + 1)),
        _ => None,
    }
}

fn build_threads_post(post_obj: &Value, shortcode: &str) -> Option<ExtractedPost> {
    let mut items: Vec<ExtractedItem> = Vec::new();
    let mut seen_urls: HashSet<String> = HashSet::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let media_list: Vec<&Value> = post_obj
        .get("carousel_media")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .map(|a| a.iter().take(MAX_ALBUM_ITEMS).collect())
        .unwrap_or_else(|| vec![post_obj]);
    for media in media_list {
        let Some(item) = threads_media_item(media, items.len() + 1) else {
            continue;
        };
        if !seen_urls.insert(item.url.clone()) {
            continue;
        }
        let media_id = media
            .get("id")
            .or_else(|| media.get("pk"))
            .map(|v| {
                v.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| v.to_string())
            });
        if let Some(id) = media_id {
            if !seen_ids.insert(id) {
                continue;
            }
        }
        items.push(item);
        if items.len() >= MAX_ALBUM_ITEMS {
            break;
        }
    }
    if items.is_empty() {
        return None;
    }
    let caption = post_obj
        .get("caption")
        .and_then(|c| c.get("text"))
        .and_then(Value::as_str)
        .or_else(|| post_obj.get("text").and_then(Value::as_str))
        .unwrap_or("")
        .trim();
    let title = if caption.is_empty() {
        format!("Threads Post {shortcode}")
    } else {
        truncate_chars(caption, 160)
    };
    let uploader = post_obj
        .get("user")
        .and_then(|u| u.get("username").or_else(|| u.get("full_name")))
        .and_then(Value::as_str)
        .map(|s| truncate_chars(s.trim(), 80))
        .filter(|s| !s.is_empty());
    let media_kind = if items.len() > 1 {
        "album"
    } else if items[0].kind == "video" {
        "video"
    } else {
        "image"
    };
    Some(ExtractedPost {
        title,
        platform: "Threads".into(),
        media_kind: media_kind.into(),
        thumbnail: items[0].thumbnail.clone(),
        uploader,
        duration: None,
        width: items[0].width,
        height: items[0].height,
        referer: Some("https://www.threads.net/".into()),
        embedded_video_url: None,
        items,
    })
}

fn parse_threads_og(html: &str) -> Option<ExtractedPost> {
    let og = extract_og_meta(html);
    let video = og
        .get("video")
        .filter(|u| is_valid_threads_media_url(u))
        .cloned();
    let image = og
        .get("image")
        .filter(|u| is_valid_threads_media_url(u))
        .cloned();
    let (url, kind, thumb) = if let Some(v) = video {
        (v, "video", image)
    } else if let Some(i) = image {
        (i.clone(), "image", Some(i))
    } else {
        return None;
    };
    let title = og
        .get("title")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, 160))
        .unwrap_or_else(|| "Threads Post".to_string());
    let item = ExtractedItem {
        index: 1,
        kind: kind.into(),
        url,
        thumbnail: thumb,
        width: None,
        height: None,
        label: if kind == "video" {
            "Video 1".into()
        } else {
            "Photo 1".into()
        },
    };
    Some(ExtractedPost {
        title,
        platform: "Threads".into(),
        media_kind: kind.into(),
        thumbnail: item.thumbnail.clone(),
        uploader: None,
        duration: None,
        width: None,
        height: None,
        referer: Some("https://www.threads.net/".into()),
        embedded_video_url: None,
        items: vec![item],
    })
}

pub fn parse_threads_html(html: &str, url: &str) -> Option<ExtractedPost> {
    let shortcode = extract_threads_shortcode(url);
    if let Some(code) = shortcode.as_deref() {
        let low = html.to_ascii_lowercase();
        let mut search = 0;
        while let Some(rel) = low[search..].find("<script") {
            let start = search + rel;
            let Some(tag_rel_end) = low[start..].find('>') else {
                break;
            };
            let tag_end = start + tag_rel_end + 1;
            let tag = &html[start..tag_end];
            let Some(close_rel) = low[tag_end..].find("</script>") else {
                break;
            };
            let block_end = tag_end + close_rel;
            let is_json = find_attr_value(tag, &["type"])
                .map(|v| v.trim().eq_ignore_ascii_case("application/json"))
                .unwrap_or(false);
            if is_json {
                if let Ok(value) = serde_json::from_str::<Value>(&html[tag_end..block_end]) {
                    if let Some(post_obj) = find_threads_post_json(&value, code, 0) {
                        if let Some(post) = build_threads_post(post_obj, code) {
                            return Some(post);
                        }
                    }
                }
            }
            search = block_end + "</script>".len();
        }
    }
    parse_threads_og(html)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_x_syndication_token_and_payload() {
        assert_eq!(extract_x_tweet_id("https://x.com/user/status/1800000000000000000"), Some("1800000000000000000".into()));
        assert_eq!(compute_x_syndication_token("1800000000000000000"), "4d2v7cbm2xj");
        assert_eq!(compute_x_syndication_token("20"), "6dq1a2xwd9");

        let sample = r#"{
            "text": "Test tweet with photo",
            "user": {"name": "Alice"},
            "mediaDetails": [
                {"type": "photo", "media_url_https": "https://pbs.twimg.com/media/abc.jpg", "original_info": {"width": 1200, "height": 800}}
            ]
        }"#;
        let post = parse_x_syndication_payload(sample, "https://x.com/a/status/1800000000000000000").unwrap();
        assert_eq!(post.media_kind, "image");
        assert_eq!(post.items[0].url, "https://pbs.twimg.com/media/abc.jpg?name=orig");
    }

    #[test]
    fn test_gallery_dl_items_tiktok_and_x() {
        let tt = r#"[
            [2, {"title": "Slide post", "author": {"nickname": "Tester"}}],
            [3, "https://p16.tiktokcdn.com/slide1.jpg", {"extension": "jpg", "width": 1080, "height": 1920}],
            [3, "https://v16.tiktokcdn.com/live.mp4", {"extension": "mp4"}],
            [3, "https://sf16.tiktokcdn.com/bgm.mp3", {"extension": "mp3"}]
        ]"#;
        let post = parse_gallery_dl_items(tt, "https://www.tiktok.com/@u/photo/123", "tiktok").unwrap();
        assert_eq!(post.media_kind, "album");
        assert_eq!(post.items.len(), 2);
        assert_eq!(post.items[1].kind, "live_photo");

        let x_raw = r#"[
            [3, "https://video.twimg.com/v.mp4", {"extension": "mp4"}],
            [3, "https://pbs.twimg.com/media/poster.jpg?name=orig", {"extension": "jpg", "type": "preview"}]
        ]"#;
        let xp = parse_gallery_dl_items(x_raw, "https://x.com/u/status/1", "twitter").unwrap();
        assert_eq!(xp.platform, "X");
        assert_eq!(xp.items.len(), 1);
        assert_eq!(xp.items[0].thumbnail.as_deref(), Some("https://pbs.twimg.com/media/poster.jpg?name=medium"));
    }

    #[test]
    fn test_facebook_public_and_private() {
        assert!(is_facebook_photo_url("https://www.facebook.com/share/p/12345/"));
        assert!(is_facebook_private_html("<html>You must log in to continue</html>"));
        let html = r#"<html><head><meta property="og:title" content="Xin chào &amp; test" /><meta property="og:image" content="https://scontent.xx.fbcdn.net/v/t39/big.jpg" /></head></html>"#;
        let post = parse_facebook_public_html(html, "https://www.facebook.com/share/p/1/").unwrap();
        assert_eq!(post.title, "Xin chào & test");
        assert_eq!(post.items.len(), 1);
    }

    #[test]
    fn test_facebook_login_html_with_fb_icon_og_image_is_private() {
        let html = r#"<html><head><meta property="og:image" content="https://www.facebook.com/images/fb_icon_325x325.png"/></head><body><form id="login_form"></form></body></html>"#;
        assert!(is_facebook_private_html(html));
    }

    #[test]
    fn test_facebook_share_url_detection() {
        assert!(is_facebook_photo_url("https://www.facebook.com/share/1Fz4FuMTph/"));
        assert!(!is_facebook_photo_url("https://www.facebook.com/share/r/abc/"));
        assert!(!is_facebook_photo_url("https://www.facebook.com/share/v/abc/"));
        assert!(!is_facebook_photo_url("https://www.facebook.com/share/s/abc/"));
        assert!(is_facebook_story_url(
            "https://www.facebook.com/stories/122093354955003265/UzpfSVNDOjExNDQyNjU2Nzg0Mzk2OTc"
        ));
    }

    #[test]
    fn test_facebook_dedup_and_avatar_filter() {
        let html = r#"<html><head><meta property="og:title" content="Shared album" /></head><body>
            {"photo_image":{"uri":"https://scontent-cdg4-1.xx.fbcdn.net/v/t39.30808-6/481234567_12345_67890_n.jpg?stp=dst-jpg_s720x720&_nc_cat=1","width":720,"height":720}}
            {"photo_image":{"uri":"https://scontent.xx.fbcdn.net/v/t39.30808-6/481234567_12345_67890_n.jpg?stp=dst-jpg_s720x720&_nc_cat=2","width":720,"height":720}}
            {"photo_image":{"uri":"https://scontent-cdg4-2.xx.fbcdn.net/v/t39.30808-6/481234567_12345_67890_n.jpg?_nc_cat=1","width":1080,"height":1080}}
            {"photo_image":{"uri":"https://scontent-cdg4-3.xx.fbcdn.net/v/t39.30808-6/481234567_12345_67890_n.jpg?stp=dst-jpg_s960x960&_nc_cat=1","width":960,"height":960}}
            {"photo_image":{"uri":"https://scontent-cdg4-4.xx.fbcdn.net/v/t39.30808-6/481234567_12345_67890_n.jpg?stp=dst-jpg_s600x600&_nc_cat=1","width":600,"height":600}}
            {"photo_image":{"uri":"https://scontent-cdg4-1.xx.fbcdn.net/v/t1.30497-1/84628273_176159830277856_972693363922829312_n.jpg","width":320,"height":320}}
            {"photo_image":{"uri":"https://scontent-cdg4-1.xx.fbcdn.net/v/t39.30808-1/453178253_471506465671661_2781666950760530985_n.png","width":320,"height":320}}
            {"photo_image":{"uri":"https://scontent.xx.fbcdn.net/v/t1.6435-1/safe_image.php?d=abc","width":320,"height":320}}
            {"photo_image":{"uri":"https://static.xx.fbcdn.net/rsrc.php/v3/y1/r/icon.png","width":320,"height":320}}
        </body></html>"#;
        let post = parse_facebook_public_html(html, "https://www.facebook.com/share/1Fz4FuMTph/").unwrap();
        assert_eq!(post.media_kind, "image");
        assert_eq!(post.items.len(), 1);
        assert_eq!(post.items[0].index, 1);
        assert_eq!(post.items[0].label, "Photo 1");
        assert_eq!(post.items[0].width, Some(1080));
        assert!(post.items[0].url.contains("scontent-cdg4-2"));
        assert!(!post.items[0].url.contains("stp="));
    }

    #[test]
    fn test_facebook_album_dedup_and_indexes() {
        let html = r#"<html><body>
            {"photo_image":{"uri":"https://scontent.xx.fbcdn.net/v/t39.30808-6/111111111_111_111_n.jpg","width":720,"height":720}}
            {"photo_image":{"uri":"https://scontent.xx.fbcdn.net/v/t39.30808-6/222222222_222_222_n.jpg","width":720,"height":720}}
        </body></html>"#;
        let post = parse_facebook_public_html(html, "https://www.facebook.com/share/1Fz4FuMTph/").unwrap();
        assert_eq!(post.media_kind, "album");
        assert_eq!(post.items.len(), 2);
        assert_eq!(post.items[0].index, 1);
        assert_eq!(post.items[0].label, "Photo 1");
        assert_eq!(post.items[1].index, 2);
        assert_eq!(post.items[1].label, "Photo 2");
    }

    #[test]
    fn test_facebook_story_dedup_hd_sd_and_best_thumb() {
        let html = r#"<html><head>
            <meta property="og:title" content="Story" />
            <meta property="og:image" content="https://scontent.xx.fbcdn.net/v/t15.5256-10/small.jpg?stp=dst-jpg_p200x200" />
        </head><body>
            "browser_native_hd_url":"https:\/\/video.xx.fbcdn.net\/v\/t42.1790-2\/123456789_n_hd.mp4?_nc_cat=1",
            "playable_url_quality_hd":"https:\/\/video.xx.fbcdn.net\/v\/t42.1790-2\/123456789_n_hd.mp4?_nc_cat=2",
            "browser_native_sd_url":"https:\/\/video.xx.fbcdn.net\/v\/t42.1790-2\/123456789_n_sd.mp4?_nc_cat=3",
            "progressive_url":"https:\/\/video.xx.fbcdn.net\/v\/t42.1790-2\/123456789_n.mp4?_nc_cat=4",
            "viewer_image":{"uri":"https:\/\/scontent.xx.fbcdn.net\/v\/t15.5256-10\/small.jpg?stp=dst-jpg_p200x200","width":200,"height":200},
            "previewImage":{"uri":"https:\/\/scontent.xx.fbcdn.net\/v\/t15.5256-10\/sharp.jpg","width":1080,"height":1920}
        </body></html>"#;
        let post = parse_facebook_story_html(html, "https://www.facebook.com/stories/1").unwrap();
        assert_eq!(post.media_kind, "video");
        assert_eq!(post.items.len(), 1);
        assert_eq!(post.items[0].kind, "video");
        let thumb = post.thumbnail.as_deref().unwrap();
        assert!(thumb.contains("sharp.jpg"), "got: {thumb}");
        assert!(!thumb.contains("stp="), "got: {thumb}");
        assert_eq!(post.items[0].thumbnail.as_deref(), Some(thumb));
    }

    #[test]
    fn test_pixiv_spotify_soundcloud() {
        assert_eq!(extract_pixiv_illust_id("https://www.pixiv.net/artworks/12345678"), Some("12345678".into()));
        let ajax = r#"{"error":false,"body":{"title":"Art","userName":"Pix","pageCount":2,"width":1000,"height":1000,"urls":{"original":"https://i.pximg.net/img-original/1.png"}}}"#;
        let (title, up, orig, _, _, cnt) = parse_pixiv_ajax_payload(ajax).unwrap();
        assert_eq!(title, "Art");
        assert_eq!(up.as_deref(), Some("Pix"));
        assert_eq!(cnt, 2);
        assert!(orig.unwrap().contains("pximg.net"));

        let pages = parse_pixiv_pages_payload(r#"{"error":false,"body":[{"urls":{"original":"https://i.pximg.net/1.png"}},{"urls":{"original":"https://i.pximg.net/2.png"}}]}"#);
        assert_eq!(pages.len(), 2);

        assert_eq!(extract_spotify_track_id("https://open.spotify.com/intl-vi/track/4uLU6hMCjMI75M1A2tKUQC"), Some("4uLU6hMCjMI75M1A2tKUQC".into()));
        let emb = r#"<script id="__NEXT_DATA__">{"props":{"pageProps":{"state":{"data":{"entity":{"name":"Song","artists":[{"name":"Singer"}],"duration":180000,"visualIdentity":{"image":[{"url":"https://i.scdn.co/a.jpg","maxWidth":640}]}}}}}}}</script>"#;
        let meta = parse_spotify_embed_html(emb).unwrap();
        assert_eq!(meta.title, "Song");
        assert_eq!(meta.artist.as_deref(), Some("Singer"));
        assert_eq!(meta.duration, Some(180));

        assert_eq!(
            upgrade_soundcloud_thumb("https://i1.sndcdn.com/artworks-abc-large.jpg"),
            "https://i1.sndcdn.com/artworks-abc-t500x500.jpg"
        );
    }

    #[test]
    fn test_youtube_post_and_tiktok_story() {
        assert!(is_youtube_post_url("https://www.youtube.com/post/UgkxAbc"));
        let html = r#"<script>var ytInitialData = {"contents":{"backstagePostRenderer":{"authorText":{"simpleText":"Chan"},"contentText":{"runs":[{"text":"Hello"}]},"backstageAttachment":{"backstageImageRenderer":{"image":{"thumbnails":[{"url":"https://yt3.ggpht.com/abc=s200-c-fcrop"}]}}}}}};</script>"#;
        let post = parse_youtube_post_html(html).unwrap();
        assert_eq!(post.media_kind, "image");
        assert_eq!(post.items[0].url, "https://yt3.ggpht.com/abc=s0");
        assert_eq!(
            normalize_tiktok_story_to_video_url("https://www.tiktok.com/@alice/story/7300000000000000000"),
            Some("https://www.tiktok.com/@alice/video/7300000000000000000".into())
        );
    }

    #[test]
    fn test_youtube_video_id_and_story_parsers() {
        assert_eq!(extract_youtube_video_id("https://youtu.be/_xwOiIMM2a4"), Some("_xwOiIMM2a4".into()));
        assert_eq!(extract_youtube_video_id("https://www.youtube.com/watch?v=_xwOiIMM2a4&t=5s"), Some("_xwOiIMM2a4".into()));
        assert_eq!(extract_youtube_video_id("https://www.youtube.com/shorts/_xwOiIMM2a4"), Some("_xwOiIMM2a4".into()));
        assert_eq!(extract_youtube_video_id("https://www.youtube.com/@Google"), None);

        let fb_vid = r#"<meta property="og:title" content="FB Vid Story"/><meta property="og:image" content="https://scontent.xx.fbcdn.net/poster.jpg"/>"browser_native_hd_url":"https:\/\/video.xx.fbcdn.net\/s.mp4""#;
        let fp = parse_facebook_story_html(fb_vid, "https://www.facebook.com/stories/123").unwrap();
        assert_eq!(fp.media_kind, "video");
        assert_eq!(fp.items[0].url, "https://video.xx.fbcdn.net/s.mp4");
        assert!(fp.items[0].thumbnail.is_some());

        let fb_img = r#"<meta property="og:image" content="https://scontent.xx.fbcdn.net/photo.jpg"/>"#;
        let fp2 = parse_facebook_story_html(fb_img, "https://www.facebook.com/stories/456").unwrap();
        assert_eq!(fp2.media_kind, "image");
        assert_eq!(fp2.items[0].label, "Story Photo 1");

        let tt_vid = r#"<script id="__UNIVERSAL_DATA_FOR_REHYDRATION__">{"itemStruct":{"desc":"TT Story","author":{"nickname":"Bob"},"video":{"playAddr":"https://v16.tiktokcdn.com/s.mp4","cover":"https://p16.tiktokcdn.com/c.jpg"}}}</script>"#;
        let tp = parse_tiktok_story_html(tt_vid).unwrap();
        assert_eq!(tp.media_kind, "video");
        assert_eq!(tp.uploader.as_deref(), Some("Bob"));

        let tt_img = r#"<script id="__UNIVERSAL_DATA_FOR_REHYDRATION__">{"itemStruct":{"desc":"TT Photo Story","imagePost":{"images":[{"imageURL":{"urlList":["https://p16.tiktokcdn.com/slide.jpg"]}}]}}}</script>"#;
        let tp2 = parse_tiktok_story_html(tt_img).unwrap();
        assert_eq!(tp2.media_kind, "image");
        assert_eq!(tp2.items[0].label, "Story Slide 1");
    }

    #[test]
    fn test_threads_shortcode_and_media_filter() {
        assert_eq!(
            extract_threads_shortcode("https://www.threads.net/@user/post/C8abcXYZ123?xmt=1"),
            Some("C8abcXYZ123".into())
        );
        assert_eq!(
            extract_threads_shortcode("https://www.threads.net/t/C8abcXYZ123"),
            Some("C8abcXYZ123".into())
        );
        assert_eq!(extract_threads_shortcode("https://www.threads.net/@user"), None);
        assert!(is_valid_threads_media_url(
            "https://scontent.cdninstagram.com/abc.jpg"
        ));
        assert!(!is_valid_threads_media_url(
            "https://static.cdninstagram.com/rsrc.php/v3/foo.png"
        ));
        assert!(!is_valid_threads_media_url("https://example.com/emoji.png"));
        assert!(!is_valid_threads_media_url("https://example.com/blank.gif"));
        assert!(!is_valid_threads_media_url("ftp://example.com/a.jpg"));
        assert_eq!(
            detect_platform_key("https://www.threads.net/@user/post/C8abcXYZ123"),
            "threads"
        );
        assert_eq!(
            detect_platform_key("https://threads.com/@user/post/C8abcXYZ123"),
            "threads"
        );
        assert_eq!(detect_platform_key("https://evil-threads.net/x"), "direct");
    }

    #[test]
    fn test_parse_threads_html_matching_code_and_filtering() {
        let html = r#"
<script type="application/json">{"items":[{"code":"OTHER1","image_versions2":{"candidates":[{"url":"https://scontent.cdninstagram.com/other.jpg","width":1080,"height":1080}]}}]}</script>
<SCRIPT TYPE="application/json">{"data":{"post":{"code":"C8abcXYZ123","caption":{"text":"Hello Threads"},"user":{"username":"alice"},"carousel_media":[
{"id":"1","image_versions2":{"candidates":[{"url":"https://static.cdninstagram.com/rsrc.php/v3/foo.png","width":9999,"height":9999},{"url":"https://scontent.cdninstagram.com/a.jpg","width":1080,"height":1350}]}},
{"id":"2","video_versions":[{"url":"https://scontent.cdninstagram.com/v.mp4","width":720,"height":1280}],"image_versions2":{"candidates":[{"url":"https://scontent.cdninstagram.com/poster.jpg","width":720,"height":1280}]}}
]}}}</SCRIPT>
"#;
        let url = "https://www.threads.net/@alice/post/C8abcXYZ123";
        let post = parse_threads_html(html, url).unwrap();
        assert_eq!(post.platform, "Threads");
        assert_eq!(post.title, "Hello Threads");
        assert_eq!(post.uploader.as_deref(), Some("alice"));
        assert_eq!(post.media_kind, "album");
        assert_eq!(post.items.len(), 2);
        assert_eq!(post.items[0].kind, "image");
        assert_eq!(post.items[0].url, "https://scontent.cdninstagram.com/a.jpg");
        assert_eq!(post.items[0].width, Some(1080));
        assert_eq!(post.items[1].kind, "video");
        assert_eq!(post.items[1].url, "https://scontent.cdninstagram.com/v.mp4");
        assert_eq!(
            post.items[1].thumbnail.as_deref(),
            Some("https://scontent.cdninstagram.com/poster.jpg")
        );
        assert!(post
            .items
            .iter()
            .all(|it| !it.url.contains("rsrc.php")
                && it
                    .thumbnail
                    .as_deref()
                    .map_or(true, |t| !t.contains("rsrc.php"))));

        let other_url = "https://www.threads.net/@alice/post/OTHER1";
        let other = parse_threads_html(html, other_url).unwrap();
        assert_eq!(other.items[0].url, "https://scontent.cdninstagram.com/other.jpg");
    }

    #[test]
    fn test_parse_threads_html_deep_json_and_og_fallback() {
        let url = "https://www.threads.net/@u/post/C8abcXYZ123";
        let target = r#"{"code":"C8abcXYZ123","caption":{"text":"Deep"},"image_versions2":{"candidates":[{"url":"https://scontent.cdninstagram.com/deep.jpg","width":100,"height":100}]}}"#;

        let shallow = format!("{}{}{}", "{\"a\":".repeat(10), target, "}".repeat(10));
        let html = format!("<script type=\"application/json\">{shallow}</script>");
        let post = parse_threads_html(&html, url).unwrap();
        assert_eq!(post.items[0].url, "https://scontent.cdninstagram.com/deep.jpg");

        let deep = format!("{}{}{}", "{\"a\":".repeat(80), target, "}".repeat(80));
        let html = format!("<script type=\"application/json\">{deep}</script>");
        assert!(parse_threads_html(&html, url).is_none());

        let absurd = format!("{}{}{}", "{\"a\":".repeat(5000), target, "}".repeat(5000));
        let html = format!("<script type=\"application/json\">{absurd}</script>");
        assert!(parse_threads_html(&html, url).is_none());

        let bad_og =
            r#"<meta property="og:image" content="https://static.cdninstagram.com/rsrc.php/v3/foo.png">"#;
        assert!(parse_threads_html(bad_og, url).is_none());
        let good_og = r#"<meta property="og:title" content="OG Threads"><meta property="og:image" content="https://scontent.cdninstagram.com/og.jpg">"#;
        let post = parse_threads_html(good_og, url).unwrap();
        assert_eq!(post.title, "OG Threads");
        assert_eq!(post.items[0].url, "https://scontent.cdninstagram.com/og.jpg");
        assert_eq!(post.media_kind, "image");
    }
}
