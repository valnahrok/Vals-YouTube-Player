use crate::models::{VideoItem, format_duration, parse_duration_seconds};
use crate::storage::{
    cached_thumbnail_if_exists, detect_image_extension, detect_image_extension_header,
    invalidate_cached_thumbnail, register_cached_thumbnail, safe_thumbnail_key,
    thumbnail_cache_dir, thumbnail_path_with_ext,
};
use anyhow::{Context, Result, anyhow};
use reqwest::blocking::Client;
use reqwest::redirect::Policy;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;
use url::Url;

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";
const INNERTUBE_CLIENT_VERSION: &str = "2.20261201.00.00";
const MAX_IMAGE_BYTES: u64 = 5 * 1024 * 1024;
const MAX_EMBED_HTML_BYTES: u64 = 2 * 1024 * 1024;
const MAX_PLAYLIST_HTML_BYTES: u64 = 8 * 1024 * 1024;
const MAX_INNERTUBE_JSON_BYTES: u64 = 8 * 1024 * 1024;
const MAX_JSON_WALK_DEPTH: usize = 64;

/// Shared Innertube `context` payload reused across single-video and playlist API requests.
fn innertube_client_context() -> Value {
    json!({
        "client": {
            "clientName": "WEB",
            "clientVersion": INNERTUBE_CLIENT_VERSION,
            "hl": "de",
            "gl": "DE"
        }
    })
}

/// Parses a bounded JSON response body to protect against unexpectedly large HTTP payloads.
fn read_bounded_json(resp: reqwest::blocking::Response, max_bytes: u64) -> Option<Value> {
    let bytes = read_bounded_bytes(resp, max_bytes)?;
    serde_json::from_slice(&bytes).ok()
}

static SHARED_API_CLIENT: OnceLock<Client> = OnceLock::new();
static SHARED_THUMB_CLIENT: OnceLock<Client> = OnceLock::new();

fn shared_api_client() -> &'static Client {
    SHARED_API_CLIENT.get_or_init(|| {
        Client::builder()
            .user_agent(USER_AGENT)
            .redirect(Policy::limited(5))
            .pool_max_idle_per_host(4)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| Client::new())
    })
}

fn shared_thumb_client() -> &'static Client {
    SHARED_THUMB_CLIENT.get_or_init(|| {
        Client::builder()
            .user_agent(USER_AGENT)
            .redirect(Policy::limited(5))
            .pool_max_idle_per_host(8)
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(12))
            .build()
            .unwrap_or_else(|_| Client::new())
    })
}

fn read_bounded_bytes(resp: reqwest::blocking::Response, max_bytes: u64) -> Option<Vec<u8>> {
    if let Some(len) = resp.content_length()
        && len > max_bytes
    {
        return None;
    }
    let mut buf = Vec::new();
    resp.take(max_bytes + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > max_bytes {
        return None;
    }
    Some(buf)
}

#[derive(Debug, Clone)]
pub struct ImportedPlaylist {
    pub playlist_id: String,
    pub source_url: String,
    pub title: String,
    pub description: String,
    pub cover_url: Option<String>,
    pub videos: Vec<VideoItem>,
}

/// Extracts a YouTube playlist ID from a full URL or raw playlist ID string.
pub fn extract_playlist_id(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Ok(parsed) = Url::parse(trimmed) {
        for (key, value) in parsed.query_pairs() {
            if key == "list" && is_valid_playlist_id(&value) {
                return Some(value.into_owned());
            }
        }
        return None;
    }

    if is_valid_playlist_id(trimmed) {
        return Some(trimmed.to_string());
    }

    None
}

fn is_valid_playlist_id(s: &str) -> bool {
    let len = s.len();
    (10..=128).contains(&len)
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && (s.starts_with("PL")
            || s.starts_with("OL")
            || s.starts_with("UU")
            || s.starts_with("RD")
            || s.starts_with("FL")
            || s.starts_with("LL")
            || s.starts_with("WL")
            || len >= 16)
}

/// Extracts a YouTube 11-character video ID from any common YouTube URL or raw video ID.
pub fn extract_video_id(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }

    if is_valid_video_id(trimmed) {
        return Some(trimmed.to_string());
    }

    let parsed = Url::parse(trimmed).ok()?;
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();

    if host == "youtu.be" || host.ends_with(".youtu.be") {
        let seg = parsed.path_segments()?.next()?;
        if is_valid_video_id(seg) {
            return Some(seg.to_string());
        }
    }

    if is_youtube_host(&host) {
        for (key, value) in parsed.query_pairs() {
            if key == "v" && is_valid_video_id(&value) {
                return Some(value.into_owned());
            }
        }
        let segments: Vec<&str> = parsed.path_segments()?.filter(|s| !s.is_empty()).collect();
        if segments.len() >= 2
            && matches!(segments[0], "embed" | "shorts" | "live" | "v")
            && is_valid_video_id(segments[1])
        {
            return Some(segments[1].to_string());
        }
    }

    None
}

fn is_youtube_host(host: &str) -> bool {
    host == "youtube.com"
        || host.ends_with(".youtube.com")
        || host == "youtube-nocookie.com"
        || host.ends_with(".youtube-nocookie.com")
}

fn is_valid_video_id(s: &str) -> bool {
    s.len() == 11
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Fetches metadata for a single YouTube video (no API key required).
pub fn fetch_single_video(input: &str) -> Result<VideoItem> {
    let video_id = extract_video_id(input).ok_or_else(|| {
        anyhow!("Ungültige YouTube-Video-URL oder Video-ID. Beispiel: https://www.youtube.com/watch?v=dQw4w9WgXcQ")
    })?;

    let client = shared_api_client();

    // Try YouTube oEmbed first (fast, reliable, never blocked by cookie walls)
    let oembed_url = format!(
        "https://www.youtube.com/oembed?url=https://www.youtube.com/watch?v={}&format=json",
        video_id
    );

    let (mut title, mut channel) = match client.get(&oembed_url).send() {
        Ok(resp) if resp.status().is_success() => {
            let json = read_bounded_json(resp, 256 * 1024).unwrap_or(Value::Null);
            let t = json
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let c = json
                .get("author_name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            (t, c)
        }
        _ => (String::new(), String::new()),
    };

    // Enrich with duration + live status (and title/channel fallback) via Innertube player endpoint
    let mut duration_seconds: Option<u64> = None;
    let mut is_live = false;
    let player_payload = json!({
        "context": innertube_client_context(),
        "videoId": video_id
    });

    if let Ok(resp) = client
        .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
        .header("Content-Type", "application/json")
        .header("Origin", "https://www.youtube.com")
        .json(&player_payload)
        .send()
        && resp.status().is_success()
        && let Some(data) = read_bounded_json(resp, MAX_INNERTUBE_JSON_BYTES)
        && let Some(details) = data.get("videoDetails")
    {
        if title.is_empty()
            && let Some(t) = details.get("title").and_then(|v| v.as_str())
        {
            title = t.to_string();
        }
        if channel.is_empty()
            && let Some(c) = details.get("author").and_then(|v| v.as_str())
        {
            channel = c.to_string();
        }
        let details_live = details
            .get("isLive")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let micro_live = data
            .pointer("/microformat/playerMicroformatRenderer/liveBroadcastDetails/isLiveNow")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        is_live = details_live || micro_live;
        if !is_live
            && let Some(secs) = details
                .get("lengthSeconds")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<u64>().ok())
            && secs > 0
        {
            duration_seconds = Some(secs);
        }
    }

    if !is_live && duration_seconds.is_none() && input.to_ascii_lowercase().contains("/live/") {
        is_live = true;
    }

    if title.is_empty() {
        title = format!("YouTube Video ({})", video_id);
    }
    if channel.is_empty() {
        channel = "YouTube".to_string();
    }
    let duration = if is_live {
        "LIVE".to_string()
    } else {
        duration_seconds.map(format_duration).unwrap_or_default()
    };

    Ok(VideoItem::new(
        video_id,
        title,
        channel,
        duration,
        if is_live { None } else { duration_seconds },
    ))
}

/// Imports a public/unlisted YouTube playlist (supports >100 videos via continuation tokens).
pub fn fetch_youtube_playlist(input: &str) -> Result<ImportedPlaylist> {
    let playlist_id = extract_playlist_id(input).ok_or_else(|| {
        anyhow!("Keine gültige YouTube-Playlist-URL oder ID erkannt (erwartet z. B. ...?list=PL...)")
    })?;
    let source_url = format!("https://www.youtube.com/playlist?list={}", playlist_id);
    let client = shared_api_client();

    // Primary strategy: YouTube Innertube browse API (bypasses EU consent HTML pages cleanly)
    match fetch_playlist_via_innertube(client, &playlist_id, &source_url) {
        Ok(pl) if !pl.videos.is_empty() => return Ok(pl),
        Ok(_) | Err(_) => {}
    }

    // Fallback strategy: Fetch playlist web page and parse ytInitialData
    fetch_playlist_via_html(client, &playlist_id, &source_url)
}

fn fetch_playlist_via_innertube(
    client: &Client,
    playlist_id: &str,
    source_url: &str,
) -> Result<ImportedPlaylist> {
    let browse_id = if playlist_id.starts_with("VL") {
        playlist_id.to_string()
    } else {
        format!("VL{}", playlist_id)
    };

    let initial_body = json!({
        "context": innertube_client_context(),
        "browseId": browse_id
    });

    let resp = client
        .post("https://www.youtube.com/youtubei/v1/browse?prettyPrint=false")
        .header("Content-Type", "application/json")
        .header("Origin", "https://www.youtube.com")
        .header("Referer", source_url)
        .header("X-YouTube-Client-Name", "1")
        .header("X-YouTube-Client-Version", INNERTUBE_CLIENT_VERSION)
        .json(&initial_body)
        .send()
        .context("Netzwerkfehler beim Abrufen der YouTube-Playlist")?;

    if !resp.status().is_success() {
        return Err(anyhow!(
            "YouTube hat mit Status {} geantwortet",
            resp.status()
        ));
    }

    let root = read_bounded_json(resp, MAX_INNERTUBE_JSON_BYTES)
        .ok_or_else(|| anyhow!("Antwort von YouTube konnte nicht als JSON gelesen werden"))?;

    let title = extract_playlist_title(&root)
        .unwrap_or_else(|| format!("YouTube Playlist ({})", playlist_id));
    let description = extract_playlist_description(&root).unwrap_or_default();

    let mut videos = Vec::new();
    let mut seen_ids = HashSet::new();
    let mut continuation = extract_videos_and_continuation(&root, &mut videos, &mut seen_ids);

    // Follow up to 8 continuation pages (up to ~900 videos)
    let mut pages = 0;
    while let Some(token) = continuation
        && pages < 8
    {
        pages += 1;
        let cont_body = json!({
            "context": innertube_client_context(),
            "continuation": token
        });

        let Ok(next_resp) = client
            .post("https://www.youtube.com/youtubei/v1/browse?prettyPrint=false")
            .header("Content-Type", "application/json")
            .header("Origin", "https://www.youtube.com")
            .header("X-YouTube-Client-Name", "1")
            .header("X-YouTube-Client-Version", INNERTUBE_CLIENT_VERSION)
            .json(&cont_body)
            .send()
        else {
            break;
        };

        if !next_resp.status().is_success() {
            break;
        }

        let Some(next_json) = read_bounded_json(next_resp, MAX_INNERTUBE_JSON_BYTES) else {
            break;
        };

        let before = videos.len();
        continuation = extract_videos_and_continuation(&next_json, &mut videos, &mut seen_ids);
        if videos.len() == before {
            break;
        }
    }

    if videos.is_empty() {
        return Err(anyhow!(
            "Keine abspielbaren Videos in dieser Playlist gefunden (evtl. privat oder leer)."
        ));
    }

    let cover_url = extract_playlist_cover_url(&root, videos.first().map(|v| v.video_id.as_str()));

    Ok(ImportedPlaylist {
        playlist_id: playlist_id.to_string(),
        source_url: source_url.to_string(),
        title,
        description,
        cover_url,
        videos,
    })
}

fn fetch_playlist_via_html(
    client: &Client,
    playlist_id: &str,
    source_url: &str,
) -> Result<ImportedPlaylist> {
    let resp = client
        .get(source_url)
        .header("Accept-Language", "de-DE,de;q=0.9,en;q=0.8")
        .header("Cookie", "CONSENT=YES+cb; SOCS=CAI")
        .send()
        .context("Konnte YouTube-Playlist-Seite nicht laden")?;

    if !resp.status().is_success() {
        return Err(anyhow!(
            "YouTube hat mit Status {} geantwortet",
            resp.status()
        ));
    }

    let bytes = read_bounded_bytes(resp, MAX_PLAYLIST_HTML_BYTES)
        .ok_or_else(|| anyhow!("Antwort der YouTube-Seite ist zu groß oder unvollständig"))?;
    let html = String::from_utf8_lossy(&bytes);

    let initial_data = extract_yt_initial_data(&html).ok_or_else(|| {
        anyhow!("YouTube-Playlist konnte nicht ausgelesen werden. Stelle sicher, dass die Playlist öffentlich oder nicht gelistet ist.")
    })?;

    let title = extract_playlist_title(&initial_data)
        .unwrap_or_else(|| format!("YouTube Playlist ({})", playlist_id));
    let description = extract_playlist_description(&initial_data).unwrap_or_default();

    let mut videos = Vec::new();
    let mut seen_ids = HashSet::new();
    let _ = extract_videos_and_continuation(&initial_data, &mut videos, &mut seen_ids);

    if videos.is_empty() {
        return Err(anyhow!(
            "Keine Videos gefunden. Ist die Playlist privat oder leer?"
        ));
    }

    let cover_url =
        extract_playlist_cover_url(&initial_data, videos.first().map(|v| v.video_id.as_str()));

    Ok(ImportedPlaylist {
        playlist_id: playlist_id.to_string(),
        source_url: source_url.to_string(),
        title,
        description,
        cover_url,
        videos,
    })
}

fn extract_yt_initial_data(html: &str) -> Option<Value> {
    let markers = [
        "var ytInitialData = ",
        "window[\"ytInitialData\"] = ",
        "ytInitialData = ",
    ];

    for marker in markers {
        if let Some(start_idx) = html.find(marker) {
            let rest = &html[start_idx + marker.len()..];
            if let Some(json_str) = extract_balanced_json_object(rest)
                && let Ok(val) = serde_json::from_str::<Value>(json_str)
            {
                return Some(val);
            }
        }
    }
    None
}

fn extract_balanced_json_object(s: &str) -> Option<&str> {
    let start = s.find('{')?;
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;

    for (offset, &b) in bytes[start..].iter().enumerate() {
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }

        match b {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(&s[start..=start + offset]);
                }
            }
            _ => {}
        }
    }
    None
}

fn extract_text(value: &Value) -> Option<String> {
    if let Some(s) = value.as_str() {
        let t = s.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    if let Some(s) = value.get("simpleText").and_then(|v| v.as_str()) {
        let t = s.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    if let Some(runs) = value.get("runs").and_then(|v| v.as_array()) {
        let joined: String = runs
            .iter()
            .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
            .collect();
        let trimmed = joined.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if let Some(content) = value.get("content").and_then(|v| v.as_str()) {
        let t = content.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    None
}

fn extract_playlist_title(root: &Value) -> Option<String> {
    // Classic metadata renderer
    if let Some(title) = root
        .pointer("/metadata/playlistMetadataRenderer/title")
        .and_then(extract_text)
    {
        return Some(title);
    }
    // Header playlistHeaderRenderer
    if let Some(title) = root
        .pointer("/header/playlistHeaderRenderer/title")
        .and_then(extract_text)
    {
        return Some(title);
    }
    // Newer pageHeaderRenderer (2024–2026 YouTube UI)
    if let Some(title) = root
        .pointer("/header/pageHeaderRenderer/pageTitle")
        .and_then(extract_text)
    {
        return Some(title);
    }
    if let Some(title) = root
        .pointer("/header/pageHeaderRenderer/content/pageHeaderViewModel/title/dynamicTextViewModel/text/content")
        .and_then(extract_text)
    {
        return Some(title);
    }
    // Microformat fallback
    root.pointer("/microformat/microformatDataRenderer/title")
        .and_then(extract_text)
}

fn extract_playlist_description(root: &Value) -> Option<String> {
    root.pointer("/metadata/playlistMetadataRenderer/description")
        .and_then(extract_text)
        .or_else(|| {
            root.pointer("/header/playlistHeaderRenderer/descriptionText")
                .and_then(extract_text)
        })
        .or_else(|| {
            root.pointer("/microformat/microformatDataRenderer/description")
                .and_then(extract_text)
        })
}

/// Extracts a custom YouTube playlist cover URL if the playlist defines its own banner/cover
/// distinct from the first video's standard thumbnail.
fn extract_playlist_cover_url(root: &Value, first_video_id: Option<&str>) -> Option<String> {
    let candidate_arrays = [
        "/header/pageHeaderRenderer/content/pageHeaderViewModel/heroImage/contentPreviewImageViewModel/image/sources",
        "/header/playlistHeaderRenderer/playlistHeaderBanner/heroPlaylistThumbnailRenderer/thumbnail/thumbnails",
        "/microformat/microformatDataRenderer/thumbnail/thumbnails",
    ];
    let first_vid_marker = first_video_id.map(|vid| format!("/vi/{}/", vid));

    for ptr in candidate_arrays {
        if let Some(arr) = root.pointer(ptr).and_then(|v| v.as_array())
            && let Some(best_url) = arr
                .iter()
                .filter_map(|item| {
                    let url = item.get("url")?.as_str()?.trim();
                    if !url.starts_with("https://") {
                        return None;
                    }
                    let w = item.get("width").and_then(|v| v.as_u64()).unwrap_or(0);
                    let h = item.get("height").and_then(|v| v.as_u64()).unwrap_or(0);
                    Some((w.saturating_mul(h), url))
                })
                .max_by_key(|(area, _)| *area)
                .map(|(_, url)| url.to_string())
        {
            // If YouTube's banner is simply the first video's regular thumbnail, skip storing a
            // duplicate cover URL so we reuse the first video's already-cached thumbnail directly.
            if let Some(marker) = first_vid_marker.as_deref()
                && best_url.contains(marker)
            {
                return None;
            }
            return Some(best_url);
        }
    }
    None
}

fn extract_videos_and_continuation(
    value: &Value,
    out: &mut Vec<VideoItem>,
    seen: &mut HashSet<String>,
) -> Option<String> {
    let mut continuation = None;
    walk_value(value, out, seen, &mut continuation, 0);
    continuation
}

fn walk_value(
    value: &Value,
    out: &mut Vec<VideoItem>,
    seen: &mut HashSet<String>,
    continuation: &mut Option<String>,
    depth: usize,
) {
    if depth >= MAX_JSON_WALK_DEPTH {
        return;
    }
    match value {
        Value::Object(map) => {
            if let Some(renderer) = map.get("playlistVideoRenderer") {
                if let Some(item) = parse_playlist_video_renderer(renderer)
                    && seen.insert(item.video_id.clone())
                {
                    out.push(item);
                }
                return;
            }
            if let Some(renderer) = map.get("playlistPanelVideoRenderer") {
                if let Some(item) = parse_playlist_video_renderer(renderer)
                    && seen.insert(item.video_id.clone())
                {
                    out.push(item);
                }
                return;
            }
            if let Some(lockup) = map.get("lockupViewModel") {
                if let Some(item) = parse_lockup_view_model(lockup)
                    && seen.insert(item.video_id.clone())
                {
                    out.push(item);
                }
                return;
            }
            if let Some(cont_item) = map.get("continuationItemRenderer")
                && continuation.is_none()
            {
                if let Some(tok) = cont_item
                    .pointer("/continuationEndpoint/continuationCommand/token")
                    .and_then(|v| v.as_str())
                {
                    *continuation = Some(tok.to_string());
                }
                return;
            }
            if let Some(cont_vm) = map.get("continuationItemViewModel")
                && continuation.is_none()
            {
                if let Some(tok) = cont_vm
                    .pointer("/continuationCommand/innertubeCommand/continuationCommand/token")
                    .or_else(|| cont_vm.pointer("/continuationCommand/continuationCommand/token"))
                    .and_then(|v| v.as_str())
                {
                    *continuation = Some(tok.to_string());
                }
                return;
            }

            for child in map.values() {
                walk_value(child, out, seen, continuation, depth + 1);
            }
        }
        Value::Array(items) => {
            for item in items {
                walk_value(item, out, seen, continuation, depth + 1);
            }
        }
        _ => {}
    }
}

fn is_unavailable_video_title(title: &str) -> bool {
    let lower = title.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "[deleted video]" | "[private video]" | "[gelöschtes video]" | "[privates video]"
    )
}

fn parse_lockup_view_model(lockup: &Value) -> Option<VideoItem> {
    // Only extract video lockups (ignore playlist/channel/radio cards if present)
    if let Some(content_type) = lockup.get("contentType").and_then(|v| v.as_str())
        && content_type != "LOCKUP_CONTENT_TYPE_VIDEO"
        && content_type != "LOCKUP_CONTENT_TYPE_SHORT"
    {
        return None;
    }

    let video_id = lockup
        .get("contentId")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|id| is_valid_video_id(id))
        .or_else(|| {
            lockup
                .pointer("/rendererContext/commandContext/onTap/innertubeCommand/watchEndpoint/videoId")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|id| is_valid_video_id(id))
        })?;

    let title = lockup
        .pointer("/metadata/lockupMetadataViewModel/title")
        .and_then(extract_text)
        .unwrap_or_else(|| format!("Video {}", video_id));

    if is_unavailable_video_title(&title) {
        return None;
    }

    let channel = lockup
        .pointer("/metadata/lockupMetadataViewModel/metadata/contentMetadataViewModel/metadataRows/0/metadataParts/0/text")
        .and_then(extract_text)
        .unwrap_or_else(|| "YouTube".to_string());

    let mut duration = String::new();
    let mut duration_seconds = None;
    let mut is_live = false;

    if let Some(overlays) = lockup
        .pointer("/contentImage/thumbnailViewModel/overlays")
        .and_then(|v| v.as_array())
    {
        for overlay in overlays {
            if let Some(badges) = overlay
                .pointer("/thumbnailBottomOverlayViewModel/badges")
                .and_then(|v| v.as_array())
            {
                for badge in badges {
                    let style = badge
                        .pointer("/thumbnailBadgeViewModel/badgeStyle")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let text = badge
                        .pointer("/thumbnailBadgeViewModel/text")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim();
                    if style.contains("LIVE") || text.eq_ignore_ascii_case("live") {
                        is_live = true;
                        duration = "LIVE".to_string();
                        duration_seconds = None;
                        break;
                    }
                    if let Some(secs) = parse_duration_seconds(text) {
                        duration = text.to_string();
                        duration_seconds = Some(secs);
                        break;
                    }
                }
            }
            if is_live || duration_seconds.is_some() {
                break;
            }
        }
    }

    Some(VideoItem::new(
        video_id,
        title,
        channel,
        duration,
        duration_seconds,
    ))
}

fn parse_playlist_video_renderer(r: &Value) -> Option<VideoItem> {
    let video_id = r.get("videoId")?.as_str()?.trim();
    if !is_valid_video_id(video_id) {
        return None;
    }

    let title = r
        .get("title")
        .and_then(extract_text)
        .unwrap_or_else(|| format!("Video {}", video_id));

    // Skip deleted/private placeholder rows
    if is_unavailable_video_title(&title) {
        return None;
    }

    let channel = r
        .get("shortBylineText")
        .and_then(extract_text)
        .or_else(|| r.get("longBylineText").and_then(extract_text))
        .unwrap_or_else(|| "YouTube".to_string());

    let overlay_is_live = r
        .get("thumbnailOverlays")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter().any(|ov| {
                let style = ov
                    .pointer("/thumbnailOverlayTimeStatusRenderer/style")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let txt = ov
                    .pointer("/thumbnailOverlayTimeStatusRenderer/text")
                    .and_then(extract_text)
                    .unwrap_or_default();
                style.eq_ignore_ascii_case("LIVE") || txt.trim().eq_ignore_ascii_case("live")
            })
        })
        .unwrap_or(false);

    let badge_is_live = r
        .get("badges")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter().any(|b| {
                let style = b
                    .pointer("/metadataBadgeRenderer/style")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let label = b
                    .pointer("/metadataBadgeRenderer/label")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                style.contains("LIVE") || label.trim().eq_ignore_ascii_case("live")
            })
        })
        .unwrap_or(false);

    let raw_length_text = r.get("lengthText").and_then(extract_text).unwrap_or_default();
    let is_live = overlay_is_live
        || badge_is_live
        || raw_length_text.trim().eq_ignore_ascii_case("live");

    let duration_seconds = if is_live {
        None
    } else {
        r.get("lengthSeconds")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|&s| s > 0)
            .or_else(|| parse_duration_seconds(&raw_length_text))
    };

    let duration = if is_live {
        "LIVE".to_string()
    } else if !raw_length_text.is_empty() {
        raw_length_text
    } else {
        duration_seconds.map(format_duration).unwrap_or_default()
    };

    Some(VideoItem::new(
        video_id,
        title,
        channel,
        duration,
        duration_seconds,
    ))
}

/// Validates an already-cached image on disk by reading only its 12-byte magic header and file
/// length (zero heap allocation, self-healing if a file was truncated or corrupted).
fn load_valid_cached_image(cache_key: &str) -> Option<PathBuf> {
    let existing = cached_thumbnail_if_exists(cache_key)?;
    if let Ok(mut file) = File::open(&existing)
        && let Ok(meta) = file.metadata()
    {
        let mut header = [0u8; 12];
        if let Ok(n) = file.read(&mut header)
            && detect_image_extension_header(&header[..n], meta.len()).is_some()
        {
            return Some(existing);
        }
    }
    // Self-heal corrupted cached file
    let _ = fs::remove_file(&existing);
    invalidate_cached_thumbnail(cache_key);
    None
}

fn write_cached_image_atomic(cache_key: &str, bytes: &[u8]) -> Option<PathBuf> {
    let ext = detect_image_extension(bytes)?;
    let safe_key = safe_thumbnail_key(cache_key);
    if safe_key.is_empty() {
        return None;
    }
    let dir = thumbnail_cache_dir();
    fs::create_dir_all(&dir).ok()?;
    let temp = dir.join(format!("{}.tmp", safe_key));
    let target = thumbnail_path_with_ext(&safe_key, ext);
    fs::write(&temp, bytes).ok()?;

    if fs::rename(&temp, &target).is_ok() {
        register_cached_thumbnail(&safe_key, target.clone());
        return Some(target);
    }
    // Fallback copy if rename fails across drives/locks on Windows
    let copied = fs::copy(&temp, &target).is_ok();
    let _ = fs::remove_file(&temp);
    if copied {
        register_cached_thumbnail(&safe_key, target.clone());
        return Some(target);
    }
    None
}

/// Downloads and caches a video thumbnail atomically using a shared keep-alive HTTP client.
/// Prefers compact WebP (`vi_webp/mqdefault.webp` -> `hqdefault.webp`, ~30–40% smaller than JPEG)
/// with automatic JPEG fallback (`mqdefault` -> `hqdefault` -> `0.jpg`).
pub fn ensure_thumbnail_cached(video_id: &str) -> Option<PathBuf> {
    if !is_valid_video_id(video_id) {
        return None;
    }
    if let Some(existing) = load_valid_cached_image(video_id) {
        return Some(existing);
    }

    let client = shared_thumb_client();
    let candidates = [
        format!("https://i.ytimg.com/vi_webp/{}/mqdefault.webp", video_id),
        format!("https://i.ytimg.com/vi_webp/{}/hqdefault.webp", video_id),
        format!("https://i.ytimg.com/vi/{}/mqdefault.jpg", video_id),
        format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", video_id),
        format!("https://i.ytimg.com/vi/{}/0.jpg", video_id),
    ];

    for url in &candidates {
        let Ok(resp) = client.get(url).send() else {
            continue;
        };
        if !resp.status().is_success() {
            continue;
        }
        let Some(bytes) = read_bounded_bytes(resp, MAX_IMAGE_BYTES) else {
            continue;
        };
        if let Some(saved) = write_cached_image_atomic(video_id, &bytes) {
            return Some(saved);
        }
    }

    None
}

/// Downloads and caches an HTTPS image URL (e.g. a custom YouTube playlist cover or channel avatar)
/// atomically under `cache_key` in the thumbnail cache directory.
pub fn ensure_url_image_cached(cache_key: &str, url: &str) -> Option<PathBuf> {
    if !url.starts_with("https://") {
        return None;
    }
    if let Some(existing) = load_valid_cached_image(cache_key) {
        return Some(existing);
    }

    let resp = shared_thumb_client().get(url).send().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = read_bounded_bytes(resp, MAX_IMAGE_BYTES)?;
    write_cached_image_atomic(cache_key, &bytes)
}

/// Returns true only for trusted YouTube channel avatar HTTPS URLs.
pub fn is_trusted_youtube_avatar_url(url: &str) -> bool {
    (url.starts_with("https://yt3.ggpht.com/")
        || url.starts_with("https://yt3.googleusercontent.com/"))
        && url.len() >= 30
        && url.len() <= 512
}

/// Extracts the channel avatar URL (`yt3.ggpht.com` / `yt3.googleusercontent.com`)
/// from YouTube embed HTML (`channelThumbnail` JSON payload).
fn extract_channel_avatar_url(html: &str) -> Option<String> {
    let search_slice = html
        .find("channelThumbnail")
        .map(|idx| &html[idx..])
        .unwrap_or(html);

    let start = search_slice
        .find("https://yt3.ggpht.com/")
        .or_else(|| search_slice.find("https://yt3.googleusercontent.com/"))
        .or_else(|| search_slice.find("https:\\/\\/yt3.ggpht.com\\/"))
        .or_else(|| search_slice.find("https:\\/\\/yt3.googleusercontent.com\\/"))?;

    let rest = &search_slice[start..];
    let end = rest
        .find(|c: char| c == '"' || c == '\'' || c == ')' || c == '\\' || c.is_whitespace())
        .unwrap_or(rest.len());

    // Handle escaped slashes (https:\/\/yt3...) if matched
    let raw = if rest.starts_with("https:\\/\\/") {
        let raw_end = rest
            .find(|c: char| c == '"' || c == '\'' || c == ')' || c.is_whitespace())
            .unwrap_or(rest.len());
        let mut s = rest[..raw_end].replace("\\/", "/");
        if let Some(cut) = s.find('\\') {
            s.truncate(cut);
        }
        s
    } else {
        rest[..end].to_string()
    };

    if !raw.starts_with("https://yt3.") || raw.len() < 30 {
        return None;
    }

    let url = if raw.contains('=') {
        raw
    } else {
        format!("{}=s88-c-k-c0x00ffffff-no-rj", raw)
    };
    Some(url)
}

/// Extracts and caches the channel avatar for `video_id` directly from YouTube's embed metadata
/// (stored once per channel under `cache_key` in the thumbnail cache directory).
pub fn ensure_channel_avatar_cached(video_id: &str, cache_key: &str) -> Option<PathBuf> {
    if let Some(existing) = cached_thumbnail_if_exists(cache_key) {
        return Some(existing);
    }
    let url = format!("https://www.youtube.com/embed/{}", video_id);
    let resp = shared_api_client()
        .get(&url)
        .header("Referer", "https://vvp.example/")
        .header("Accept-Language", "de-DE,de;q=0.9,en;q=0.8")
        .header("Cookie", "CONSENT=YES+cb; SOCS=CAI")
        .send()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = read_bounded_bytes(resp, MAX_EMBED_HTML_BYTES)?;
    let html = String::from_utf8_lossy(&bytes);
    let avatar_url = extract_channel_avatar_url(&html)?;
    ensure_url_image_cached(cache_key, &avatar_url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_video_urls_and_ids() {
        assert_eq!(
            extract_video_id("https://www.youtube.com/watch?v=dQw4w9WgXcQ"),
            Some("dQw4w9WgXcQ".to_string())
        );
        assert_eq!(
            extract_video_id("https://youtu.be/dQw4w9WgXcQ?t=42"),
            Some("dQw4w9WgXcQ".to_string())
        );
        assert_eq!(
            extract_video_id("https://www.youtube.com/shorts/dQw4w9WgXcQ"),
            Some("dQw4w9WgXcQ".to_string())
        );
        assert_eq!(
            extract_video_id("https://www.youtube.com/embed/dQw4w9WgXcQ"),
            Some("dQw4w9WgXcQ".to_string())
        );
        assert_eq!(
            extract_video_id("dQw4w9WgXcQ"),
            Some("dQw4w9WgXcQ".to_string())
        );
        assert_eq!(extract_video_id("not-valid"), None);
        assert_eq!(extract_video_id("https://example.com/watch?v=123"), None);
        assert_eq!(
            extract_video_id("https://evil-youtube.com/watch?v=dQw4w9WgXcQ"),
            None
        );
    }

    #[test]
    fn extracts_channel_avatar_url_from_embed_html() {
        let sample = r#"\"videoDetails\":{\"embeddedPlayerOverlayVideoDetailsRenderer\":{\"channelThumbnail\":{\"thumbnails\":[{\"url\":\"https://yt3.ggpht.com/wz_Dr6J5MIEWysrH0XxahM3tVZwuApD8lNJT9gIpcEgtVuhBY6zTGfMSBM7yGN1O9AahcHA4wg\"}]}}}"#;
        let url = extract_channel_avatar_url(sample).expect("should extract avatar url");
        assert_eq!(
            url,
            "https://yt3.ggpht.com/wz_Dr6J5MIEWysrH0XxahM3tVZwuApD8lNJT9gIpcEgtVuhBY6zTGfMSBM7yGN1O9AahcHA4wg=s88-c-k-c0x00ffffff-no-rj"
        );
    }

    #[test]
    fn parses_playlist_urls_and_ids() {
        assert_eq!(
            extract_playlist_id("https://www.youtube.com/playlist?list=PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI"),
            Some("PLFgquLnL59alCl_2TQvOiD5Vgm1hCaGSI".to_string())
        );
        assert_eq!(
            extract_playlist_id("https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL1234567890ABCDEF"),
            Some("PL1234567890ABCDEF".to_string())
        );
        assert_eq!(
            extract_playlist_id("PL1234567890ABCDEF"),
            Some("PL1234567890ABCDEF".to_string())
        );
        assert_eq!(extract_playlist_id("https://example.com"), None);
    }

    #[test]
    fn parses_playlist_json_videos_and_continuation() {
        let sample = json!({
            "metadata": {
                "playlistMetadataRenderer": {
                    "title": "Rust & GPUI Talks",
                    "description": "Beste Vorträge"
                }
            },
            "contents": {
                "items": [
                    {
                        "playlistVideoRenderer": {
                            "videoId": "abcdefghijk",
                            "title": { "runs": [{ "text": "Intro zu GPUI" }] },
                            "shortBylineText": { "runs": [{ "text": "Zed Channel" }] },
                            "lengthSeconds": "754",
                            "lengthText": { "simpleText": "12:34" }
                        }
                    },
                    {
                        "playlistVideoRenderer": {
                            "videoId": "zzzzzzzzzzz",
                            "title": { "simpleText": "[Private video]" }
                        }
                    },
                    {
                        "continuationItemRenderer": {
                            "continuationEndpoint": {
                                "continuationCommand": {
                                    "token": "NEXT_PAGE_TOKEN"
                                }
                            }
                        }
                    }
                ]
            }
        });

        assert_eq!(
            extract_playlist_title(&sample).as_deref(),
            Some("Rust & GPUI Talks")
        );
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let token = extract_videos_and_continuation(&sample, &mut out, &mut seen);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].video_id, "abcdefghijk");
        assert_eq!(out[0].title, "Intro zu GPUI");
        assert_eq!(out[0].channel, "Zed Channel");
        assert_eq!(out[0].duration, "12:34");
        assert_eq!(out[0].duration_seconds, Some(754));
        assert_eq!(token.as_deref(), Some("NEXT_PAGE_TOKEN"));
    }

    #[test]
    fn parses_modern_lockup_view_model_playlist_items() {
        let sample = json!({
            "header": {
                "pageHeaderRenderer": {
                    "pageTitle": "Nicht gelistete Playlist"
                }
            },
            "contents": {
                "items": [
                    {
                        "lockupViewModel": {
                            "contentId": "fOT0BUpITw8",
                            "contentType": "LOCKUP_CONTENT_TYPE_VIDEO",
                            "contentImage": {
                                "thumbnailViewModel": {
                                    "overlays": [
                                        {
                                            "thumbnailBottomOverlayViewModel": {
                                                "badges": [
                                                    {
                                                        "thumbnailBadgeViewModel": {
                                                            "text": "3:55"
                                                        }
                                                    }
                                                ]
                                            }
                                        }
                                    ]
                                }
                            },
                            "metadata": {
                                "lockupMetadataViewModel": {
                                    "title": { "content": "Beispiel Song" },
                                    "metadata": {
                                        "contentMetadataViewModel": {
                                            "metadataRows": [
                                                {
                                                    "metadataParts": [
                                                        { "text": { "content": "Beispiel Kanal" } }
                                                    ]
                                                }
                                            ]
                                        }
                                    }
                                }
                            }
                        }
                    },
                    {
                        "continuationItemViewModel": {
                            "continuationCommand": {
                                "innertubeCommand": {
                                    "continuationCommand": {
                                        "token": "MODERN_CONT_TOKEN"
                                    }
                                }
                            }
                        }
                    }
                ]
            }
        });

        assert_eq!(
            extract_playlist_title(&sample).as_deref(),
            Some("Nicht gelistete Playlist")
        );
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let token = extract_videos_and_continuation(&sample, &mut out, &mut seen);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].video_id, "fOT0BUpITw8");
        assert_eq!(out[0].title, "Beispiel Song");
        assert_eq!(out[0].channel, "Beispiel Kanal");
        assert_eq!(out[0].duration, "3:55");
        assert_eq!(out[0].duration_seconds, Some(235));
        assert_eq!(token.as_deref(), Some("MODERN_CONT_TOKEN"));
    }

    #[test]
    fn validates_trusted_youtube_avatar_urls() {
        assert!(is_trusted_youtube_avatar_url(
            "https://yt3.ggpht.com/wz_Dr6J5MIEWysrH0XxahM3tVZwuApD8lNJT9gIpcEgtVuhBY6zTGfMSBM7yGN1O9AahcHA4wg=s88-c-k-c0x00ffffff-no-rj"
        ));
        assert!(is_trusted_youtube_avatar_url(
            "https://yt3.googleusercontent.com/abc1234567890=s88"
        ));
        assert!(!is_trusted_youtube_avatar_url(
            "http://yt3.ggpht.com/insecure-avatar"
        ));
        assert!(!is_trusted_youtube_avatar_url(
            "https://evil.example.com/yt3.ggpht.com/avatar.jpg"
        ));
        assert!(!is_trusted_youtube_avatar_url(
            "https://yt3.ggpht.com.evil.com/avatar.jpg"
        ));
        assert!(!is_trusted_youtube_avatar_url("javascript:alert(1)"));
    }

    #[test]
    fn json_walker_stops_safely_at_max_depth() {
        let mut nested = json!({
            "playlistVideoRenderer": {
                "videoId": "abcdefghijk",
                "title": { "simpleText": "Too Deep" }
            }
        });
        for _ in 0..80 {
            nested = json!({ "wrap": nested });
        }
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let token = extract_videos_and_continuation(&nested, &mut out, &mut seen);
        assert!(out.is_empty());
        assert!(token.is_none());
    }
}

