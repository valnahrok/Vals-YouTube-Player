<div align="center">
  <img src="assets/app_icon.png" alt="Val's YouTube Player Logo" width="84" />
  <h1>Val's YouTube Player (VYTP)</h1>
  <p>
    <strong>A fast, distraction-free Windows desktop app for managing and watching your YouTube playlists, music mixes, and live streams — 100% vibecoded.</strong>
  </p>

  <p>
    <img src="https://img.shields.io/badge/100%25-Vibecoded-6c5ce7?style=flat-square" alt="100% Vibecoded" />
    <img src="https://img.shields.io/badge/Platform-Windows%20x64-0078D6?style=flat-square" alt="Windows x64" />
    <img src="https://img.shields.io/badge/Built%20With-Rust%20%2B%20GPUI-f97316?style=flat-square" alt="Rust + GPUI" />
    <img src="https://img.shields.io/badge/UI-English%20%2F%20Deutsch-22c55e?style=flat-square" alt="EN / DE" />
  </p>
</div>

<p align="center">
  <img src="docs/preview.jpg" alt="Val's YouTube Player — Playlist Overview" width="100%" />
</p>

---

## ✨ What is Val's YouTube Player?

**Val's YouTube Player (VYTP)** turns your favorite YouTube playlists, custom video collections, music mixes, and 24/7 live streams into a clean, dedicated desktop library. No cluttered browser tabs, no algorithmic rabbit holes, and no YouTube account required — just your curated playlists, your folders, and seamless playback right where you left off.

It was a projekt only for my own, but it turns out nice so anyone wants to give it a try are welcome. If you like the player or have found a use for it, feel free to buy me a coffee to make up for all the headaches I've had arguing with the AI. [KoFi](https://ko-fi.com/valnahrok)

> **⚡ 100% Vibecoded**  
> Every single line of this project — from the native Rust & GPUI interface, animations, and WebView2 player bridge to the custom icons and multilingual Windows installer — was **100% vibecoded** through iterative AI-assisted development.

---

## 🚀 Key Features

- **📥 Import YouTube Playlists**  
  Paste any public or unlisted YouTube playlist URL (or playlist ID) to import its full video list, metadata, duration, and cover art. Sync imported playlists anytime with a single click — new videos are pulled in automatically while preserving your watched progress.

- **🎬 Create Custom Playlists**  
  Build your own personal collections by adding any YouTube video via URL or video ID (`watch?v=`, `youtu.be/`, `shorts/`, etc.). Freely reorder videos and playlists using smooth Drag & Drop.

- **🎵 Music Mixes & Live Streams**  
  Import music and live YouTube streams (such as 24/7 lo-fi or synthwave radios) right alongside regular videos. Live streams are detected automatically with a `LIVE` badge and skip timestamp/watched tracking so they always jump straight into the live broadcast.

- **📁 Collapsible Folder Sidebar**  
  Organize your playlists into custom folders with Drag & Drop reordering and drag-to-folder assignment. Collapse the sidebar into a compact Discord-style icon rail whenever you want more screen space.

- **▶️ Custom Native Player & Fullscreen Controls**  
  Powered by an embedded Microsoft Edge WebView2 player wrapped in custom native controls: seek bar with live timestamps, animated play/pause morph button, 2% fine-grained volume slider, playback speed & quality selection, autoplay, loop, keyboard shortcuts, and sleek floating fullscreen pills.

- **📌 Automatic Progress & Resume**  
  Automatically remembers which video you watched last, saves your exact playback timestamp, marks completed videos as watched, and lets you resume any playlist in one click.

- **🌍 Bilingual Interface (EN / DE)**  
  Switch instantly between **English** and **German** right from the titlebar. The Windows installer automatically detects your system language as well.

- **🔒 100% Local & Private**  
  All playlists, folders, settings, and cached thumbnails stay locally on your machine in `%APPDATA%\ValsYouTubePlayer` with atomic saves and automatic backup recovery.

---

## 🛠️ Tech Stack

- **Language:** Rust (Edition 2024)
- **UI Framework:** [GPUI](https://www.gpui.rs/) (GPU-accelerated native desktop UI)
- **Video Engine:** Microsoft Edge WebView2 (`webview2-com` / `windows`)
- **Installer:** Inno Setup 6 (Native Windows x64 installer & uninstaller with automatic EN/DE detection)

---

## 📦 Installation & Building from Source

### Option 1: Windows Installer

Download and run `VYTP-Setup.exe` from the Releases page (Windows 10/11 64-bit with Microsoft Edge WebView2 Runtime, pre-installed on Windows 11).

### Option 2: Build from Source

**Prerequisites:**

- Windows 10/11 (64-bit)
- Rust toolchain (`rustup`, MSVC build tools)
- Optional: [Inno Setup 6](https://jrsoftware.org/isinfo.php) to build the installer

```powershell
# Run in release mode
cargo run --release --bin VYTP

# Build release binary + Windows installer (outputs to dist/)
powershell -ExecutionPolicy Bypass -File .\build-installer.ps1
```

---

## 📂 Project Structure

```text
├── assets/               # App icon (.ico / .png)
├── docs/                 # README showcase screenshot
├── src/
│   ├── main.rs           # Application entry point & window lifecycle
│   ├── models.rs         # Playlists, folders, videos & progress stats
│   ├── storage.rs        # Atomic JSON persistence, backups & thumbnail cache
│   ├── youtube.rs        # YouTube playlist/video parsing & metadata fetching
│   ├── player_bridge.rs  # WebView2 host, IPC bridge & fullscreen overlay controls
│   ├── i18n.rs           # English / German localization
│   ├── theme.rs          # Dark-mode palette & styling tokens
│   ├── assets.rs         # Embedded SVG icons & app icon asset source
│   └── ui/               # GPUI views (sidebar, playlists, player, modals, text input)
├── installer.iss         # Multilingual Inno Setup 6 installer script
└── build-installer.ps1   # One-command release & installer build script
```
