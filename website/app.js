(() => {
  const TRANSLATIONS = {
    en: {
      nav_features: "Features",
      nav_dashboard: "Dashboard",
      nav_shortcuts: "Shortcuts",
      nav_why: "Why Val's Video Player?",
      nav_download: "Download",
      badge_vibecoded: "100% Vibecoded",
      badge_platform: "Windows 10/11 (x64) • Free & Local",
      hero_title:
        'Your YouTube Playlists.<br /><span class="text-gradient">Clean, Fast, Distraction-Free.</span>',
      hero_subtitle:
        "Val's Video Player — a player for YouTube. Turns your YouTube playlists, custom video collections, music mixes, and 24/7 live streams into a sleek Windows desktop library — complete with folders, personal watch stats, and zero browser clutter.",
      cta_download: "Download for Windows",
      cta_github: "View on GitHub",
      cta_kofi: "Support on Ko-fi",
      hero_note:
        "No YouTube login required • 100% private on your PC • Automatic in-app updates",
      chip_gpui: "Fast & Lightweight Windows App",
      chip_live: "Music & Live Streams Ready",
      chip_local: "100% Private & Account-Free",
      feat_eyebrow: "FEATURES",
      feat_title: "Everything you need for focused YouTube watching",
      feat_desc:
        "Designed to feel calm, fast, and uncluttered — tailored to how you actually watch playlists, series, and music streams.",
      f1_title: "Import & Sync YouTube Playlists",
      f1_desc:
        "Paste any public or unlisted YouTube playlist link to pull in all videos, durations, and thumbnails. Sync anytime in one click — new videos appear while your watched progress stays untouched.",
      f2_title: "Custom Playlists & Drag & Drop",
      f2_desc:
        "Create your own playlists from individual YouTube links (videos, short links, shorts). Reorder videos, playlists, and folders effortlessly via smooth Drag & Drop.",
      f3_title: "Music Mixes & Live Streams",
      f3_desc:
        "Add 24/7 lo-fi radios, music mixes, and live broadcasts right alongside regular videos. Live streams are detected automatically so they always jump straight into the live broadcast.",
      f4_title: "Collapsible Folder Sidebar",
      f4_desc:
        "Keep dozens of playlists neatly organized in your own folders with simple drag-to-folder sorting. Collapse the sidebar into a compact icon rail whenever you want extra space.",
      f5_title: "Clean Player & Fullscreen Mode",
      f5_desc:
        "Distraction-free playback with smooth controls: timeline with live timestamps, fine volume control, video quality & speed options, autoplay, loop, and a sleek floating fullscreen bar.",
      f6_title: "1-Click Updates & English / German",
      f6_desc:
        "Automatically lets you know when a new version is ready, shows what's new, updates itself in one click, and starts right back up with all your playlists intact.",
      dash_eyebrow: "YOUR PERSONAL DASHBOARD",
      dash_title: "Your watch history & stats — 100% private on your PC",
      dash_desc:
        "Start every session on your personal home screen. See how much you've watched across days, months, and years, pick up right where you left off — and rest easy knowing nothing ever leaves your computer.",
      dash_p1:
        '<strong>Personal Greeting:</strong> Friendly time-of-day welcome with your own name and 1-click "Continue watching".',
      dash_p2:
        "<strong>Activity Over Time:</strong> Switch between 7 Days, 30 Days, 12 Months, and Years at a glance.",
      dash_p3:
        "<strong>Watch History & Top Channels:</strong> Jump straight back into your last 15 watched videos and see your favorite creators.",
      dash_p4:
        "<strong>Private by Design:</strong> No cloud account, no ads, no tracking — all your playlists and stats stay safely on your PC.",
      mock_greeting: "Good evening, Val!",
      mock_sub: "1 hr 42 min watched today • 18 total active days",
      mock_continue: "Continue",
      kpi_7d: "Last 7 Days",
      kpi_total: "Total Time",
      kpi_watched: "Watched",
      kpi_streak: "Streak",
      kpi_streak_val: "6 Days",
      mock_chart_title: "Watch Activity",
      range_7d: "7 Days",
      range_12m: "12 Months",
      range_years: "Years",
      keys_eyebrow: "FAST CONTROLS",
      keys_title: "Keyboard Shortcuts",
      keys_desc:
        "Control playback effortlessly without lifting your hands off the keyboard — works in both normal and fullscreen mode.",
      key_space: "Play / Pause",
      key_arrows: "Seek backward / forward 5 seconds",
      key_m: "Mute / Unmute audio",
      key_f: "Toggle fullscreen",
      key_esc: "Exit fullscreen / close active dialog",
      why_eyebrow: "WHY VAL'S VIDEO PLAYER?",
      why_title: "Made for Everyday Watching. 100% Vibecoded.",
      why_desc:
        "Built from scratch as a 100% AI-assisted vibecoding project to replace cluttered browser tabs with a calm, fast, and genuinely enjoyable desktop player.",
      why_1_t: "No Account Needed",
      why_1_d: "Just paste a link and start watching",
      why_2_t: "Zero Clutter",
      why_2_d: "No recommendations, no rabbit holes",
      why_3_t: "Fast & Smooth",
      why_3_d: "Starts instantly and feels native",
      why_4_t: "100% Private",
      why_4_d: "Your playlists & stats stay on your PC",
      why_5_t: "Auto-Updates",
      why_5_d: "One click keeps the app up to date",
      why_6_t: "Languages & Themes",
      why_6_d: "Switch languages & 3 themes in Options",
      final_title: "Ready to declutter your YouTube playlists?",
      final_desc:
        "This started as a personal project, and turned out so clean that everyone is welcome to try it. Free, private, and built for Windows 10/11.",
      footer_brand: "Val's Video Player — A Player for YouTube",
      footer_love: "Developed with ❤️ by Valnahrok",
      footer_releases: "Releases",
    },
    de: {
      nav_features: "Features",
      nav_dashboard: "Dashboard",
      nav_shortcuts: "Shortcuts",
      nav_why: "Warum Val's Video Player?",
      nav_download: "Download",
      badge_vibecoded: "100% Vibecoded",
      badge_platform: "Windows 10/11 (x64) • Kostenlos & Lokal",
      hero_title:
        'Deine YouTube-Playlisten.<br /><span class="text-gradient">Schnell, aufgeräumt, ohne Ablenkung.</span>',
      hero_subtitle:
        "Val's Video Player – ein Player für YouTube. Verwandelt deine YouTube-Playlisten, eigene Video-Sammlungen, Musik-Mixes und 24/7 Live-Streams in eine aufgeräumte Windows-App — mit Ordnern, persönlichen Statistiken und ganz ohne Browser-Chaos.",
      cta_download: "Für Windows herunterladen",
      cta_github: "Auf GitHub ansehen",
      cta_kofi: "Auf Ko-fi unterstützen",
      hero_note:
        "Kein YouTube-Login nötig • 100% privat auf deinem PC • Automatische Updates in der App",
      chip_gpui: "Schnelle & schlanke Windows-App",
      chip_live: "Musik & Live-Streams bereit",
      chip_local: "100% Privat & ohne Account",
      feat_eyebrow: "FEATURES",
      feat_title: "Alles, was du für entspanntes YouTube-Schauen brauchst",
      feat_desc:
        "Gemacht für ruhiges, schnelles Schauen ohne Schnickschnack — perfekt abgestimmt auf Playlisten, Serien und Musik-Streams.",
      f1_title: "YouTube-Playlisten importieren & synchronisieren",
      f1_desc:
        "Füge einfach den Link einer öffentlichen oder nicht gelisteten YouTube-Playlist ein – alle Videos, Laufzeiten und Cover werden automatisch geladen. Mit 1 Klick aktualisierst du neue Videos, während dein Geschaut-Status erhalten bleibt.",
      f2_title: "Eigene Playlisten & Drag & Drop",
      f2_desc:
        "Stelle dir eigene Sammlungen aus einzelnen YouTube-Links zusammen (normale Videos, Kurzlinks, Shorts). Sortiere Videos, Playlisten und Ordner jederzeit frei per Drag & Drop.",
      f3_title: "Musik-Mixes & Live-Streams",
      f3_desc:
        "Füge 24/7 Lo-Fi-Radios, Musik-Mixes und YouTube-Livestreams direkt neben normalen Videos hinzu. Live-Streams werden automatisch erkannt und starten immer direkt im aktuellen Live-Signal.",
      f4_title: "Einklappbare Ordner-Seitenleiste",
      f4_desc:
        "Behalte selbst bei vielen Playlisten den Überblick, indem du sie einfach per Drag & Drop in eigene Ordner ziehst. Bei Bedarf lässt sich die Seitenleiste kompakt einklappen.",
      f5_title: "Aufgeräumter Player & Vollbildmodus",
      f5_desc:
        "Entspannte Wiedergabe mit allem, was man wirklich braucht: Zeitleiste mit Laufzeiten, feine Lautstärkeregelung, Qualität & Geschwindigkeit, Autoplay, Endlosschleife und eine schicke Vollbild-Steuerung.",
      f6_title: "1-Klick-Updates & Deutsch / Englisch",
      f6_desc:
        "Meldet automatisch, sobald eine neue Version verfügbar ist, zeigt dir die Neuerungen, aktualisiert sich mit einem Klick selbst und startet direkt wieder mit allen deinen Playlisten.",
      dash_eyebrow: "DEIN PERSÖNLICHES DASHBOARD",
      dash_title: "Dein Verlauf & deine Statistiken — 100% privat auf deinem PC",
      dash_desc:
        "Starte direkt auf deiner persönlichen Startseite. Sieh auf einen Blick, wie viel du über Tage, Monate und Jahre geschaut hast, und mach nahtlos da weiter, wo du aufgehört hast — ganz ohne Cloud oder Tracking.",
      dash_p1:
        "<strong>Persönliche Begrüßung:</strong> Freundlicher Gruß passend zur Tageszeit mit deinem eigenen Namen und 1-Klick-„Weiter schauen“.",
      dash_p2:
        "<strong>Aktivität über die Zeit:</strong> Wechsle auf einen Blick zwischen 7 Tagen, 30 Tagen, 12 Monaten und Jahren.",
      dash_p3:
        "<strong>Verlauf & Top-Kanäle:</strong> Springe mit einem Klick zurück in deine letzten 15 Videos und entdecke deine Lieblingskanäle.",
      dash_p4:
        "<strong>Privat ab Werk:</strong> Kein Account, keine Werbung, kein Tracking — alle deine Playlisten und Statistiken bleiben sicher auf deinem PC.",
      mock_greeting: "Guten Abend, Val!",
      mock_sub: "Heute bereits 1 Std. 42 Min. geschaut • 18 aktive Tage gesamt",
      mock_continue: "Weiter",
      kpi_7d: "Letzte 7 Tage",
      kpi_total: "Gesamtzeit",
      kpi_watched: "Geschaut",
      kpi_streak: "Serie",
      kpi_streak_val: "6 Tage",
      mock_chart_title: "Wiedergabe-Aktivität",
      range_7d: "7 Tage",
      range_12m: "12 Monate",
      range_years: "Jahre",
      keys_eyebrow: "SCHNELLE STEUERUNG",
      keys_title: "Tastenkürzel",
      keys_desc:
        "Steuere die Wiedergabe blitzschnell direkt über die Tastatur — sowohl im normalen Player als auch im Vollbild.",
      key_space: "Abspielen / Pausieren",
      key_arrows: "5 Sekunden vor- / zurückspulen",
      key_m: "Ton stumm / an",
      key_f: "Vollbild umschalten",
      key_esc: "Vollbild beenden / Dialog schließen",
      why_eyebrow: "WARUM VAL'S VIDEO PLAYER?",
      why_title: "Gemacht für den Alltag. 100% Vibecoded.",
      why_desc:
        "Entstanden zu 100 % durch KI-gestütztes Vibecoding, um chaotische Browser-Tabs durch einen ruhigen, schnellen und angenehmen Desktop-Player zu ersetzen.",
      why_1_t: "Ohne Account",
      why_1_d: "Link einfügen und direkt loslegen",
      why_2_t: "Keine Ablenkung",
      why_2_d: "Kein Algorithmus, kein Tab-Chaos",
      why_3_t: "Schnell & flüssig",
      why_3_d: "Startet sofort und reagiert direkt",
      why_4_t: "100% Privat",
      why_4_d: "Playlisten & Statistiken bleiben auf deinem PC",
      why_5_t: "Auto-Updates",
      why_5_d: "Ein Klick hält die App immer aktuell",
      why_6_t: "Sprachen & Themes",
      why_6_d: "Sprache & 3 Themes direkt in den Optionen",
      final_title: "Bereit für aufgeräumte YouTube-Playlisten?",
      final_desc:
        "Ursprünglich nur als eigenes Projekt gestartet – aber so rund geworden, dass jeder es ausprobieren kann. Kostenlos, privat und gemacht für Windows 10/11.",
      footer_brand: "Val's Video Player – Ein Player für YouTube",
      footer_love: "Entwickelt mit ❤️ von Valnahrok",
      footer_releases: "Releases",
    },
  };

  const DEMO_CHARTS = {
    "7d": {
      meta: { en: "Period: 11h 25m • Peak: 2h 35m", de: "Zeitraum: 11 Std. 25 Min. • Spitze: 2 Std. 35 Min." },
      bars: [
        { en: "Mon", de: "Mo", val: "1h 15m", pct: 48 },
        { en: "Tue", de: "Di", val: "45m", pct: 29 },
        { en: "Wed", de: "Mi", val: "2h 10m", pct: 84 },
        { en: "Thu", de: "Do", val: "1h 05m", pct: 42 },
        { en: "Fri", de: "Fr", val: "2h 35m", pct: 100 },
        { en: "Sat", de: "Sa", val: "1h 53m", pct: 73 },
        { en: "Sun", de: "So", val: "1h 42m", pct: 66 },
      ],
    },
    "12m": {
      meta: { en: "Period: 84h 10m • Peak: 14h 20m", de: "Zeitraum: 84 Std. 10 Min. • Spitze: 14 Std. 20 Min." },
      bars: [
        { en: "Feb", de: "Feb", val: "4h", pct: 28 },
        { en: "Mar", de: "Mär", val: "6h", pct: 42 },
        { en: "Apr", de: "Apr", val: "5h", pct: 35 },
        { en: "May", de: "Mai", val: "8h", pct: 56 },
        { en: "Jun", de: "Jun", val: "7h", pct: 49 },
        { en: "Jul", de: "Jul", val: "9h", pct: 63 },
        { en: "Aug", de: "Aug", val: "6h", pct: 42 },
        { en: "Sep", de: "Sep", val: "11h", pct: 77 },
        { en: "Oct", de: "Okt", val: "10h", pct: 70 },
        { en: "Nov", de: "Nov", val: "14h", pct: 100 },
        { en: "Dec", de: "Dez", val: "12h", pct: 86 },
      ],
    },
    years: {
      meta: { en: "All Time: 162h • Peak: 2026 (84h)", de: "Gesamt: 162 Std. • Spitze: 2026 (84 Std.)" },
      bars: [
        { en: "2024", de: "2024", val: "24h", pct: 30 },
        { en: "2025", de: "2025", val: "54h", pct: 65 },
        { en: "2026", de: "2026", val: "84h", pct: 100 },
      ],
    },
  };

  let currentLang = navigator.language && navigator.language.toLowerCase().startsWith("de") ? "de" : "en";
  let currentRange = "7d";

  const langBtn = document.getElementById("lang-toggle");
  const chartEl = document.getElementById("demo-bar-chart");
  const chartMetaEl = document.getElementById("chart-meta");

  function applyLanguage(lang) {
    currentLang = lang;
    document.documentElement.lang = lang;
    document.title =
      lang === "de"
        ? "Val's Video Player – Ein Player für YouTube"
        : "Val's Video Player — A Player for YouTube";
    if (langBtn) langBtn.textContent = lang.toUpperCase();

    const dict = TRANSLATIONS[lang];
    document.querySelectorAll("[data-i18n]").forEach((el) => {
      const key = el.getAttribute("data-i18n");
      if (key && dict[key]) {
        el.innerHTML = dict[key];
      }
    });
    renderDemoChart(currentRange);
  }

  function renderDemoChart(range) {
    currentRange = range;
    const data = DEMO_CHARTS[range] || DEMO_CHARTS["7d"];
    if (chartMetaEl) {
      chartMetaEl.textContent = data.meta[currentLang];
    }
    if (!chartEl) return;

    chartEl.innerHTML = "";
    data.bars.forEach((b, idx) => {
      const col = document.createElement("div");
      col.className = "bar-col" + (idx === data.bars.length - 1 ? " latest" : "");

      const val = document.createElement("span");
      val.className = "bar-val";
      val.textContent = b.val;

      const fill = document.createElement("div");
      fill.className = "bar-fill";
      fill.style.height = `${Math.max(8, Math.round(b.pct * 1.06))}px`;

      const lbl = document.createElement("span");
      lbl.className = "bar-lbl";
      lbl.textContent = b[currentLang];

      col.append(val, fill, lbl);
      chartEl.appendChild(col);
    });
  }

  if (langBtn) {
    langBtn.addEventListener("click", () => {
      applyLanguage(currentLang === "en" ? "de" : "en");
    });
  }

  document.querySelectorAll(".range-pill").forEach((pill) => {
    pill.addEventListener("click", () => {
      document.querySelectorAll(".range-pill").forEach((p) => p.classList.remove("active"));
      pill.classList.add("active");
      renderDemoChart(pill.getAttribute("data-range") || "7d");
    });
  });

  // Live GitHub Latest Release metadata (cleanly falls back to v1.2.2 if offline/rate-limited)
  async function hydrateLatestRelease() {
    try {
      const res = await fetch("https://api.github.com/repos/valnahrok/Vals-YouTube-Player/releases/latest", {
        headers: { Accept: "application/vnd.github+json" },
      });
      if (!res.ok) return;
      const rel = await res.json();
      if (!rel || !rel.tag_name) return;

      const tag = rel.tag_name.startsWith("v") ? rel.tag_name : `v${rel.tag_name}`;
      document.querySelectorAll("[data-version-label], [data-version-meta]").forEach((el) => {
        el.textContent = tag;
      });

      const exeAsset = Array.isArray(rel.assets)
        ? rel.assets.find((a) => typeof a.name === "string" && a.name.toLowerCase().endsWith(".exe"))
        : null;
      if (exeAsset && exeAsset.browser_download_url) {
        document.querySelectorAll("[data-download-link]").forEach((a) => {
          a.setAttribute("href", exeAsset.browser_download_url);
        });
      }
    } catch {
      // Static fallback links remain active
    }
  }

  // Smooth scroll reveal
  const observer = new IntersectionObserver(
    (entries) => {
      entries.forEach((entry) => {
        if (entry.isIntersecting) {
          entry.target.classList.add("is-visible");
          observer.unobserve(entry.target);
        }
      });
    },
    { threshold: 0.12 }
  );
  document.querySelectorAll(".reveal").forEach((el) => observer.observe(el));

  applyLanguage(currentLang);
  hydrateLatestRelease();
})();
