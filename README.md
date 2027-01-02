<div align="center">
  <img src="assets/app_icon.png" alt="Val's Video Player Logo" width="84" />
  <h1>Val's Video Player</h1>
  <p>
    <strong>A Player for YouTube</strong> — a fast, distraction-free Windows desktop app for managing and watching your YouTube playlists, music mixes, and live streams — 100% vibecoded.
  </p>

  <p>
    <img src="https://img.shields.io/badge/100%25-Vibecoded-6c5ce7?style=flat-square" alt="100% Vibecoded" />
    <img src="https://img.shields.io/badge/Platform-Windows%20x64-0078D6?style=flat-square" alt="Windows x64" />
    <img src="https://img.shields.io/badge/Built%20With-Rust%20%2B%20GPUI-f97316?style=flat-square" alt="Rust + GPUI" />
    <img src="https://img.shields.io/badge/UI-English%20%2F%20Deutsch-22c55e?style=flat-square" alt="EN / DE" />
    <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-3b82f6?style=flat-square" alt="License: MIT" /></a>
  </p>
</div>

<p align="center">
  <img src="docs/preview.jpg" alt="Val's Video Player — Playlist Overview" width="100%" />
</p>

---

## ✨ What is Val's Video Player?

**Val's Video Player** — a player for YouTube — turns your favorite YouTube playlists, custom video collections, music mixes, and 24/7 live streams into a clean, dedicated desktop library. No cluttered browser tabs, no algorithmic rabbit holes, and no YouTube account required — just your curated playlists, your folders, and seamless playback right where you left off.

> **⚡ 100% Vibecoded**  
> Every single line of this project — from the native Rust & GPUI interface, animations, and WebView2 player bridge to the custom icons and multilingual Windows installer — was **100% vibecoded** through iterative AI-assisted development.

---

## 🚀 Key Features

- **📊 Personal Dashboard, Watch History & Statistics**  
  Start on a dedicated home dashboard with a personalized time-of-day greeting (customizable display name), watch-time stats (last 7 days, total watch time, watched videos, current streak), an interactive activity chart across 7 days, 30 days, 12 months, and years, top channels, and a chronological watch history with one-click playback resume.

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

- **🌍 Languages & 3 Built-In Themes (EN / DE)**  
  Switch between **English** and **German** and pick from **3 themes** (*Default*, *Light*, and *Slate*) with live preview in the Options dialog. The Windows installer automatically detects your system language as well.

- **🔒 100% Local & Private**  
  All playlists, folders, settings, watch history, and statistics stay locally on your machine in an embedded SQLite database (`%APPDATA%\ValsVideoPlayer\vvp.db`) alongside cached thumbnails.

---

## ⌨️ Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Space` | Play / Pause |
| `←` / `→` | Seek backward / forward 5 seconds |
| `M` | Mute / Unmute |
| `F` | Toggle fullscreen |
| `Esc` | Exit fullscreen / close active dialog |

---

## 🛠️ Tech Stack

- **Language:** Rust (Edition 2024)
- **UI Framework:** [GPUI](https://www.gpui.rs/) (GPU-accelerated native desktop UI)
- **Database:** SQLite (`rusqlite`, WAL mode)
- **Video Engine:** Microsoft Edge WebView2 (`webview2-com` / `windows`)
- **Installer:** Inno Setup 6 (Native Windows x64 installer & uninstaller with automatic EN/DE detection and in-app updates)

---

## 📄 License

This project is open source and licensed under the [MIT License](LICENSE).

---

## ❤️ Support

This started as a personal project, but it turned out so nice that anyone who wants to give it a try is welcome. If you like the player or find it useful, feel free to buy me a coffee to make up for all the headaches I've had arguing with the AI.

[![Support on Ko-fi](https://img.shields.io/badge/Support%20on-Ko--fi-ff5e5b?style=for-the-badge&logo=ko-fi&logoColor=white)](https://ko-fi.com/valnahrok)

---

<div align="center">
  <sub>Developed with ❤️ by Valnahrok</sub>
</div>

