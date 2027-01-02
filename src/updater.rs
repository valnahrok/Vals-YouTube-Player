use crate::models::AppLanguage;
use anyhow::{Context, Result, anyhow};
use reqwest::blocking::{Client, Response};
use serde::Deserialize;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;
use url::Url;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/valnahrok/Vals-YouTube-Player/releases/latest";
const UPDATE_USER_AGENT: &str = concat!("VVP/", env!("CARGO_PKG_VERSION"));
const MAX_RELEASE_JSON_BYTES: usize = 512 * 1024;
const MAX_CHECKSUMS_BYTES: usize = 64 * 1024;
const MAX_INSTALLER_BYTES: u64 = 128 * 1024 * 1024;
const TEMP_DIR_PREFIX: &str = "vvp-update-";
const LEGACY_TEMP_DIR_PREFIX: &str = "vytp-update-";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateReleaseInfo {
    pub version: String,
    pub release_notes: String,
    pub installer_name: String,
    pub installer_url: String,
    pub installer_size: u64,
    pub checksums_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

fn shared_update_client() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .user_agent(UPDATE_USER_AGENT)
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(60))
            .build()
            .unwrap_or_else(|_| Client::new())
    })
}

/// Validates that an API URL strictly uses HTTPS and points to `api.github.com`.
pub fn is_trusted_github_api_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw) else {
        return false;
    };
    parsed.scheme() == "https"
        && parsed
            .host_str()
            .is_some_and(|host| host.eq_ignore_ascii_case("api.github.com"))
}

/// Validates that a download URL strictly uses HTTPS and points to an official GitHub host.
pub fn is_trusted_github_download_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    matches!(
        host.to_ascii_lowercase().as_str(),
        "github.com"
            | "objects.githubusercontent.com"
            | "release-assets.githubusercontent.com"
            | "github-releases.githubusercontent.com"
    )
}

/// Parses a semantic version like `v1.2.3`, `1.2.3`, or `1.2` into `(major, minor, patch)`.
/// Returns `None` for non-version tags (e.g. `"release"`).
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let core = stripped.split(['-', '+']).next()?.trim();
    if core.is_empty() {
        return None;
    }
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

/// Returns `true` if `candidate` is strictly newer than `current`.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

/// Formats a byte size cleanly for the update UI (e.g. `7.3 MB`).
pub fn format_bytes_mb(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    let mb = bytes as f64 / (1024.0 * 1024.0);
    format!("{:.1} MB", mb)
}

fn read_bounded_response(resp: Response, max_bytes: usize) -> Result<Vec<u8>> {
    if let Some(len) = resp.content_length()
        && len > max_bytes as u64
    {
        return Err(anyhow!("Antwort überschreitet das Sicherheitslimit"));
    }
    let mut buf = Vec::new();
    let mut limited = resp.take((max_bytes + 1) as u64);
    limited.read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        return Err(anyhow!("Antwort überschreitet das Sicherheitslimit"));
    }
    Ok(buf)
}

fn sanitize_release_notes(raw: Option<String>) -> String {
    raw.unwrap_or_default()
        .replace("\r\n", "\n")
        .trim()
        .to_string()
}

/// Extracts the language-specific section when a release body contains `## Deutsch` / `## English`
/// headings; otherwise falls back to returning the full release notes unchanged.
pub fn localized_release_notes<'a>(notes: &'a str, lang: AppLanguage) -> String {
    let mut en_lines: Vec<&'a str> = Vec::new();
    let mut de_lines: Vec<&'a str> = Vec::new();
    let mut active: Option<AppLanguage> = None;

    for line in notes.lines() {
        let trimmed = line.trim();
        let heading = trimmed
            .trim_start_matches('#')
            .trim()
            .to_ascii_lowercase();
        if trimmed.starts_with('#') {
            if matches!(heading.as_str(), "deutsch" | "german" | "de")
                || heading.starts_with("deutsch ")
                || heading.starts_with("neu in ")
            {
                active = Some(AppLanguage::De);
                continue;
            }
            if matches!(heading.as_str(), "english" | "englisch" | "en")
                || heading.starts_with("english ")
                || heading.starts_with("what's new")
            {
                active = Some(AppLanguage::En);
                continue;
            }
        }
        match active {
            Some(AppLanguage::De) => de_lines.push(line),
            Some(AppLanguage::En) => en_lines.push(line),
            None => {}
        }
    }

    if !en_lines.is_empty() && !de_lines.is_empty() {
        let chosen = match lang {
            AppLanguage::De => de_lines,
            AppLanguage::En => en_lines,
        };
        return chosen.join("\n").trim().to_string();
    }

    notes.trim().to_string()
}

/// Extracts a concise single-line preview from release notes for the compact update banner.
/// Prefers the first content/bullet line over generic section headings like `## What's New`.
pub fn release_notes_preview(notes: &str, lang: AppLanguage) -> Option<String> {
    let localized = localized_release_notes(notes, lang);
    let mut fallback_heading: Option<String> = None;
    for line in localized.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('#') {
            if fallback_heading.is_none() {
                let h = strip_inline_markdown(trimmed.trim_start_matches('#').trim());
                if !h.is_empty() {
                    fallback_heading = Some(h);
                }
            }
            continue;
        }
        let cleaned = strip_inline_markdown(trimmed.trim_start_matches(['-', '*', '•']).trim());
        if !cleaned.is_empty() {
            return Some(cleaned);
        }
    }
    fallback_heading
}

/// Strips bold (`**`) and inline-code (`` ` ``) markdown markers in a single pass.
pub fn strip_inline_markdown(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '`' {
            continue;
        }
        if ch == '*' && chars.peek() == Some(&'*') {
            chars.next();
            continue;
        }
        out.push(ch);
    }
    out
}

/// Formats a stored ISO date (`YYYY-MM-DD`) for display according to the active app language:
/// German uses `DD.MM.YYYY`, English keeps `YYYY-MM-DD`.
pub fn format_display_date(iso_date: &str, lang: AppLanguage) -> String {
    if lang == AppLanguage::De {
        let bytes = iso_date.as_bytes();
        if bytes.len() == 10
            && bytes[4] == b'-'
            && bytes[7] == b'-'
            && bytes
                .iter()
                .enumerate()
                .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
        {
            return format!(
                "{}.{}.{}",
                &iso_date[8..10],
                &iso_date[5..7],
                &iso_date[0..4]
            );
        }
    }
    iso_date.to_string()
}

/// Checks GitHub Releases (`releases/latest`) for a newer stable version with a matching x64 installer.
/// Returns `Ok(None)` when already up to date or no matching installer asset is published.
pub fn check_for_update() -> Result<Option<UpdateReleaseInfo>> {
    let resp = shared_update_client()
        .get(GITHUB_LATEST_RELEASE_URL)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .send()
        .context("GitHub-Update-Prüfung fehlgeschlagen")?;

    if !resp.status().is_success() {
        return Err(anyhow!("GitHub lieferte HTTP {}", resp.status()));
    }
    if !is_trusted_github_api_url(resp.url().as_str()) {
        return Err(anyhow!("Weiterleitung auf nicht vertrauenswürdigen Host"));
    }

    let bytes = read_bounded_response(resp, MAX_RELEASE_JSON_BYTES)?;
    let release: GitHubRelease =
        serde_json::from_slice(&bytes).context("Ungültige GitHub-Release-Antwort")?;

    Ok(select_update_from_release(release, CURRENT_VERSION))
}

/// Safely opens an external `https://` URL in the user's default browser via Win32 `ShellExecuteW`.
pub fn open_external_url(raw_url: &str) {
    let Ok(parsed) = Url::parse(raw_url) else {
        return;
    };
    if parsed.scheme() != "https" {
        return;
    }

    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows_core::PCWSTR;

    let to_wide = |s: &str| -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    };
    let verb = to_wide("open");
    let target = to_wide(parsed.as_str());
    unsafe {
        let _ = ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn select_update_from_release(
    release: GitHubRelease,
    current_version: &str,
) -> Option<UpdateReleaseInfo> {
    if release.draft || release.prerelease {
        return None;
    }
    let parsed = parse_semver(&release.tag_name)?;
    if !is_newer_version(current_version, &release.tag_name) {
        return None;
    }

    let version = format!("{}.{}.{}", parsed.0, parsed.1, parsed.2);
    let expected_versioned = format!("VVP_{}_x64.exe", version);

    // Prefer exact `VVP_<version>_x64.exe`, then any `VVP_*_x64.exe`, then legacy `VYTP_*_x64.exe` / `*Setup*.exe`
    let installer = release
        .assets
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(&expected_versioned))
        .or_else(|| {
            release.assets.iter().find(|a| {
                let lower = a.name.to_ascii_lowercase();
                lower.starts_with("vvp_") && lower.ends_with("_x64.exe")
            })
        })
        .or_else(|| {
            release.assets.iter().find(|a| {
                let lower = a.name.to_ascii_lowercase();
                (lower.starts_with("vytp_") && lower.ends_with("_x64.exe"))
                    || (lower.ends_with(".exe") && lower.contains("setup"))
            })
        })?;

    if !is_trusted_github_download_url(&installer.browser_download_url) {
        return None;
    }
    if installer.size > MAX_INSTALLER_BYTES {
        return None;
    }

    let checksums_url = release
        .assets
        .iter()
        .find(|a| {
            let lower = a.name.to_ascii_lowercase();
            lower == "sha256sums.txt" || lower == "sha256sums"
        })
        .map(|a| a.browser_download_url.clone())
        .filter(|u| is_trusted_github_download_url(u));

    Some(UpdateReleaseInfo {
        version,
        release_notes: sanitize_release_notes(release.body),
        installer_name: installer.name.clone(),
        installer_url: installer.browser_download_url.clone(),
        installer_size: installer.size,
        checksums_url,
    })
}

/// Parses a standard `SHA256SUMS.txt` (`<64-hex>  <filename>`) and extracts the digest for `asset_name`.
pub fn parse_sha256_for_asset(content: &str, asset_name: &str) -> Option<String> {
    for raw_line in content.lines() {
        let line = raw_line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(file_part) = parts.next() else {
            continue;
        };
        let clean_name = file_part
            .trim_start_matches('*')
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(file_part);
        if clean_name.eq_ignore_ascii_case(asset_name)
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// RAII guard that removes a staging directory automatically unless explicitly disarmed.
struct TempDirGuard {
    path: PathBuf,
    armed: bool,
}

impl TempDirGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

/// Sanitizes an asset filename from GitHub into a safe `.exe` basename with no path traversal.
fn sanitize_installer_filename(raw_name: &str) -> String {
    let base = Path::new(raw_name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let cleaned: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    let trimmed = cleaned.trim_start_matches('.');
    if trimmed.len() > 4
        && trimmed.to_ascii_lowercase().ends_with(".exe")
        && !trimmed.contains("..")
    {
        trimmed.to_string()
    } else {
        "VVP-Setup.exe".to_string()
    }
}

/// Downloads the installer to a dedicated temporary directory, verifies the Windows PE header,
/// enforces the size cap, verifies the SHA-256 digest whenever `SHA256SUMS.txt` is published,
/// and reports normalized progress in `0.0..=1.0` via `on_progress`.
pub fn download_and_verify_installer(
    info: &UpdateReleaseInfo,
    mut on_progress: impl FnMut(f32),
) -> Result<PathBuf> {
    if !is_trusted_github_download_url(&info.installer_url) {
        return Err(anyhow!("Nicht vertrauenswürdige Download-URL"));
    }

    on_progress(0.03);

    let expected_sha256 = if let Some(cs_url) = info.checksums_url.as_deref() {
        if !is_trusted_github_download_url(cs_url) {
            return Err(anyhow!("Nicht vertrauenswürdige Checksum-URL"));
        }
        let cs_resp = shared_update_client()
            .get(cs_url)
            .send()
            .context("SHA256SUMS.txt konnte nicht geladen werden")?;
        if !cs_resp.status().is_success() {
            return Err(anyhow!(
                "SHA256SUMS.txt lieferte HTTP {}",
                cs_resp.status()
            ));
        }
        if !is_trusted_github_download_url(cs_resp.url().as_str()) {
            return Err(anyhow!(
                "Checksum-Weiterleitung auf nicht vertrauenswürdigen Host"
            ));
        }
        let cs_bytes = read_bounded_response(cs_resp, MAX_CHECKSUMS_BYTES)?;
        let cs_text = String::from_utf8_lossy(&cs_bytes);
        let parsed = parse_sha256_for_asset(&cs_text, &info.installer_name)
            .ok_or_else(|| anyhow!("Kein gültiger SHA-256-Eintrag für {}", info.installer_name))?;
        Some(parsed)
    } else {
        None
    };

    on_progress(0.06);

    let update_dir = std::env::temp_dir().join(format!(
        "{}{}-{}",
        TEMP_DIR_PREFIX,
        info.version,
        std::process::id()
    ));
    fs::create_dir_all(&update_dir).context("Temp-Ordner konnte nicht erstellt werden")?;
    let mut temp_guard = TempDirGuard::new(update_dir.clone());

    let installer_path = update_dir.join(sanitize_installer_filename(&info.installer_name));

    let mut resp = shared_update_client()
        .get(&info.installer_url)
        .send()
        .context("Installer-Download fehlgeschlagen")?;
    if !resp.status().is_success() {
        return Err(anyhow!("Download lieferte HTTP {}", resp.status()));
    }
    if !is_trusted_github_download_url(resp.url().as_str()) {
        return Err(anyhow!("Weiterleitung auf nicht vertrauenswürdigen Host"));
    }
    if let Some(len) = resp.content_length()
        && len > MAX_INSTALLER_BYTES
    {
        return Err(anyhow!("Installer überschreitet das maximale Größenlimit"));
    }

    let expected_total = resp
        .content_length()
        .filter(|&len| len > 0)
        .unwrap_or(info.installer_size);

    let (total_written, actual_hash, magic) = {
        let mut file = File::create(&installer_path)?;
        let mut hasher = Sha256::new();
        let mut chunk = [0u8; 32 * 1024];
        let mut total_written: u64 = 0;
        let mut magic = [0u8; 2];
        let mut magic_filled = 0usize;

        loop {
            let n = resp.read(&mut chunk)?;
            if n == 0 {
                break;
            }
            total_written = total_written.saturating_add(n as u64);
            if total_written > MAX_INSTALLER_BYTES {
                return Err(anyhow!("Installer überschreitet das maximale Größenlimit"));
            }
            if magic_filled < 2 {
                let take = (2 - magic_filled).min(n);
                magic[magic_filled..magic_filled + take].copy_from_slice(&chunk[..take]);
                magic_filled += take;
            }
            hasher.update(&chunk[..n]);
            file.write_all(&chunk[..n])?;

            let progress = if expected_total > 0 {
                0.06 + 0.90 * (total_written as f32 / expected_total as f32).clamp(0.0, 1.0)
            } else {
                // Smooth fallback curve when neither Content-Length nor GitHub size is known
                let mb = total_written as f32 / (4.0 * 1024.0 * 1024.0);
                0.06 + 0.85 * (1.0 - 1.0 / (1.0 + mb))
            };
            on_progress(progress);
        }
        file.flush()?;
        (total_written, hasher.finalize_hex(), magic)
    };

    if total_written < 1024 || magic != *b"MZ" {
        return Err(anyhow!(
            "Heruntergeladene Datei ist kein gültiger Windows-Installer"
        ));
    }

    if info.installer_size > 0 && total_written != info.installer_size {
        return Err(anyhow!("Dateigröße weicht vom GitHub-Release ab"));
    }

    if let Some(expected) = expected_sha256
        && actual_hash != expected
    {
        return Err(anyhow!("SHA-256-Prüfsumme stimmt nicht überein"));
    }

    on_progress(1.0);
    temp_guard.disarm();
    Ok(installer_path)
}

/// Launches the verified Inno Setup installer elevated via Win32 `ShellExecuteW` (`runas`)
/// in very-silent mode (`/VERYSILENT`) with `/LaunchApp=1` so the update installs without
/// any wizard/progress window and the updated app automatically restarts upon completion.
pub fn launch_silent_installer(installer_path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows_core::PCWSTR;

    let to_wide = |s: &std::ffi::OsStr| -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    };

    let verb = to_wide(std::ffi::OsStr::new("runas"));
    let file = to_wide(installer_path.as_os_str());
    let params = to_wide(std::ffi::OsStr::new(
        "/VERYSILENT /SUPPRESSMSGBOXES /CLOSEAPPLICATIONS /FORCECLOSEAPPLICATIONS /NORESTART /LaunchApp=1",
    ));

    let ret = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR(params.as_ptr()),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };

    // Per Win32 docs, ShellExecuteW returns a value > 32 on success.
    let code = ret.0 as isize;
    if code <= 32 {
        return Err(anyhow!(
            "Installer konnte nicht gestartet werden (Win32-Code {})",
            code
        ));
    }
    Ok(())
}

/// Cleans up leftover temporary update download folders from previous sessions.
pub fn cleanup_stale_update_dirs() {
    let temp = std::env::temp_dir();
    let Ok(entries) = fs::read_dir(&temp) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if name_str.starts_with(TEMP_DIR_PREFIX) || name_str.starts_with(LEGACY_TEMP_DIR_PREFIX) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

// --- Zero-dependency FIPS 180-4 SHA-256 implementation ---

struct Sha256 {
    state: [u32; 8],
    buffer: [u8; 64],
    buffer_len: usize,
    total_bits: u64,
}

impl Sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buffer: [0u8; 64],
            buffer_len: 0,
            total_bits: 0,
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_bits = self.total_bits.wrapping_add((data.len() as u64).wrapping_mul(8));

        if self.buffer_len > 0 {
            let need = 64 - self.buffer_len;
            let take = need.min(data.len());
            self.buffer[self.buffer_len..self.buffer_len + take].copy_from_slice(&data[..take]);
            self.buffer_len += take;
            data = &data[take..];
            if self.buffer_len == 64 {
                let block = self.buffer;
                self.compress(&block);
                self.buffer_len = 0;
            }
        }

        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }

        if !data.is_empty() {
            self.buffer[..data.len()].copy_from_slice(data);
            self.buffer_len = data.len();
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        let (chunks, _) = block.as_chunks::<4>();
        for (dst, &chunk) in w.iter_mut().zip(chunks) {
            *dst = u32::from_be_bytes(chunk);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for (&k, &wi) in Self::K.iter().zip(w.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k)
                .wrapping_add(wi);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }

    fn finalize_hex(mut self) -> String {
        let bit_len = self.total_bits;
        self.buffer[self.buffer_len] = 0x80;
        self.buffer_len += 1;
        if self.buffer_len > 56 {
            for b in &mut self.buffer[self.buffer_len..64] {
                *b = 0;
            }
            let block = self.buffer;
            self.compress(&block);
            self.buffer = [0u8; 64];
            self.buffer_len = 0;
        }
        for b in &mut self.buffer[self.buffer_len..56] {
            *b = 0;
        }
        self.buffer[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buffer;
        self.compress(&block);

        let mut out = String::with_capacity(64);
        for word in self.state {
            use std::fmt::Write;
            let _ = write!(&mut out, "{:08x}", word);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_compares_semver_safely() {
        assert_eq!(parse_semver("1.0.0"), Some((1, 0, 0)));
        assert_eq!(parse_semver("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_semver("V2.4"), Some((2, 4, 0)));
        assert_eq!(parse_semver("release"), None);
        assert_eq!(parse_semver("v1.2.3.4"), None);

        assert!(is_newer_version("1.0.0", "v1.0.1"));
        assert!(is_newer_version("1.0.0", "v1.1.0"));
        assert!(is_newer_version("1.9.9", "v2.0.0"));
        assert!(!is_newer_version("1.0.0", "v1.0.0"));
        assert!(!is_newer_version("1.2.0", "v1.1.9"));
        assert!(!is_newer_version("1.0.0", "release"));
    }

    #[test]
    fn validates_trusted_github_download_urls() {
        assert!(is_trusted_github_download_url(
            "https://github.com/valnahrok/Vals-YouTube-Player/releases/download/v1.1.0/VYTP-Setup.exe"
        ));
        assert!(is_trusted_github_download_url(
            "https://objects.githubusercontent.com/github-production-release-asset/12345"
        ));
        assert!(!is_trusted_github_download_url(
            "http://github.com/valnahrok/Vals-YouTube-Player/releases/download/v1.1.0/VYTP-Setup.exe"
        ));
        assert!(!is_trusted_github_download_url(
            "https://evil.example.com/VVP-Setup.exe"
        ));
        assert!(is_trusted_github_api_url(
            "https://api.github.com/repos/valnahrok/Vals-YouTube-Player/releases/latest"
        ));
        assert!(!is_trusted_github_api_url(
            "http://api.github.com/repos/valnahrok/Vals-YouTube-Player/releases/latest"
        ));
        assert!(!is_trusted_github_api_url("https://evil.example.com/latest"));
    }

    #[test]
    fn sanitizes_installer_filenames_against_traversal() {
        assert_eq!(
            sanitize_installer_filename("VVP_1.2.0_x64.exe"),
            "VVP_1.2.0_x64.exe"
        );
        assert_eq!(
            sanitize_installer_filename("../../evil..exe"),
            "VVP-Setup.exe"
        );
        assert_eq!(sanitize_installer_filename("..exe"), "VVP-Setup.exe");
        assert_eq!(sanitize_installer_filename("script.bat"), "VVP-Setup.exe");
    }

    #[test]
    fn computes_nist_sha256_vectors_accurately() {
        let h_empty = Sha256::new().finalize_hex();
        assert_eq!(
            h_empty,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        let mut h_abc = Sha256::new();
        h_abc.update(b"abc");
        assert_eq!(
            h_abc.finalize_hex(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let mut h_multi = Sha256::new();
        h_multi.update(b"abcdbcdecdefdefgefghfghighijhijk");
        h_multi.update(b"ijkljklmklmnlmnomnopnopq");
        assert_eq!(
            h_multi.finalize_hex(),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn parses_sha256sums_and_selects_valid_release() {
        let sums = "\u{feff}BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD  VVP_1.2.0_x64.exe\n";
        assert_eq!(
            parse_sha256_for_asset(sums, "VVP_1.2.0_x64.exe").as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );

        let rel = GitHubRelease {
            tag_name: "v1.2.0".to_string(),
            body: Some("## What's New\r\n- Silent Auto-Update\r\n- Performance boost".to_string()),
            draft: false,
            prerelease: false,
            assets: vec![
                GitHubAsset {
                    name: "VVP_1.2.0_x64.exe".to_string(),
                    browser_download_url: "https://github.com/valnahrok/Vals-YouTube-Player/releases/download/v1.2.0/VVP_1.2.0_x64.exe".to_string(),
                    size: 7_500_000,
                },
                GitHubAsset {
                    name: "SHA256SUMS.txt".to_string(),
                    browser_download_url: "https://github.com/valnahrok/Vals-YouTube-Player/releases/download/v1.2.0/SHA256SUMS.txt".to_string(),
                    size: 84,
                },
            ],
        };
        let picked = select_update_from_release(rel, "1.1.2").expect("should select v1.2.0");
        assert_eq!(picked.version, "1.2.0");
        assert_eq!(picked.installer_name, "VVP_1.2.0_x64.exe");
        assert!(picked.checksums_url.is_some());
        assert_eq!(
            release_notes_preview(&picked.release_notes, AppLanguage::En).as_deref(),
            Some("Silent Auto-Update")
        );
    }

    #[test]
    fn extracts_localized_release_notes_for_de_and_en() {
        let bilingual = "## Deutsch\n- Neues Dashboard\n- SQLite-Datenbank\n\n## English\n- New Dashboard\n- SQLite Database";
        assert_eq!(
            localized_release_notes(bilingual, AppLanguage::De),
            "- Neues Dashboard\n- SQLite-Datenbank"
        );
        assert_eq!(
            localized_release_notes(bilingual, AppLanguage::En),
            "- New Dashboard\n- SQLite Database"
        );
        assert_eq!(
            release_notes_preview(bilingual, AppLanguage::De).as_deref(),
            Some("Neues Dashboard")
        );
        assert_eq!(
            release_notes_preview(bilingual, AppLanguage::En).as_deref(),
            Some("New Dashboard")
        );
    }
}
