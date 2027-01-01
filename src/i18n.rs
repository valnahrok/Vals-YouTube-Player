use crate::models::AppLanguage;

include!(concat!(env!("OUT_DIR"), "/i18n_generated.rs"));

/// Zero-allocation compile-time static locale table backed by `locales/*.json`.
#[inline]
pub const fn t(lang: AppLanguage) -> &'static Strings {
    strings(lang)
}

/// Replaces `{placeholder}` tokens cleanly in a localized template string.
#[inline]
pub fn fmt1(template: &str, key: &str, value: &str) -> String {
    template.replace(key, value)
}

#[inline]
pub fn fmt2(template: &str, k1: &str, v1: &str, k2: &str, v2: &str) -> String {
    template.replace(k1, v1).replace(k2, v2)
}

#[inline]
pub fn fmt3(
    template: &str,
    k1: &str,
    v1: &str,
    k2: &str,
    v2: &str,
    k3: &str,
    v3: &str,
) -> String {
    template.replace(k1, v1).replace(k2, v2).replace(k3, v3)
}

pub fn playlist_count_label(lang: AppLanguage, count: usize) -> String {
    let s = t(lang);
    if count == 1 {
        s.common_one_playlist.to_string()
    } else {
        fmt1(s.common_playlists_tpl, "{count}", &count.to_string())
    }
}

pub fn video_count_label(lang: AppLanguage, count: usize) -> String {
    let s = t(lang);
    if count == 1 {
        s.common_one_video.to_string()
    } else {
        fmt1(s.common_videos_tpl, "{count}", &count.to_string())
    }
}

pub fn video_of_total_label(lang: AppLanguage, current_one_based: usize, total: usize) -> String {
    fmt2(
        t(lang).common_video_of_total_tpl,
        "{current}",
        &current_one_based.to_string(),
        "{total}",
        &total.to_string(),
    )
}

pub fn days_label(lang: AppLanguage, count: u64) -> String {
    let s = t(lang);
    if count == 1 {
        s.common_one_day.to_string()
    } else {
        fmt1(s.common_days_tpl, "{count}", &count.to_string())
    }
}

pub fn update_available_label(lang: AppLanguage, version: &str) -> String {
    fmt1(t(lang).updater_available_tpl, "{version}", version)
}

pub fn update_ready_size_label(lang: AppLanguage, size: &str) -> String {
    fmt1(t(lang).updater_ready_size_tpl, "{size}", size)
}

pub fn update_failed_label(lang: AppLanguage, error: &str) -> String {
    fmt1(t(lang).updater_failed_tpl, "{error}", error)
}

pub fn update_up_to_date_label(lang: AppLanguage, version: &str) -> String {
    fmt1(t(lang).options_update_up_to_date_tpl, "{version}", version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn locale_json_files_have_matching_keys_and_non_empty_values() {
        let en_raw = include_str!("../locales/en.json");
        let de_raw = include_str!("../locales/de.json");
        let en: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(en_raw).expect("valid en.json");
        let de: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(de_raw).expect("valid de.json");

        let en_keys: BTreeSet<&str> = en.keys().map(String::as_str).collect();
        let de_keys: BTreeSet<&str> = de.keys().map(String::as_str).collect();
        assert_eq!(en_keys, de_keys, "en.json and de.json keys must match 1:1");

        for (k, v) in &en {
            if k == "patchnotes" {
                continue;
            }
            let s = v.as_str().expect("string value in en.json");
            assert!(!s.trim().is_empty(), "empty value in en.json for key {k}");
        }
        for (k, v) in &de {
            if k == "patchnotes" {
                continue;
            }
            let s = v.as_str().expect("string value in de.json");
            assert!(!s.trim().is_empty(), "empty value in de.json for key {k}");
        }

        let en_notes = patchnotes(AppLanguage::En);
        let de_notes = patchnotes(AppLanguage::De);
        assert!(!en_notes.is_empty() && en_notes.len() <= 5);
        assert_eq!(en_notes.len(), de_notes.len());
        for (e, d) in en_notes.iter().zip(de_notes.iter()) {
            assert_eq!(e.tag, d.tag);
            assert!(!e.items.is_empty() && !d.items.is_empty());
        }
    }

    #[test]
    fn i18n_formatters_interpolate_cleanly_for_both_languages() {
        assert_eq!(playlist_count_label(AppLanguage::De, 1), "1 Playlist");
        assert_eq!(playlist_count_label(AppLanguage::De, 5), "5 Playlisten");
        assert_eq!(playlist_count_label(AppLanguage::En, 5), "5 Playlists");
        assert_eq!(video_of_total_label(AppLanguage::De, 3, 10), "Video 3 von 10");
        assert_eq!(video_of_total_label(AppLanguage::En, 3, 10), "Video 3 of 10");
        assert_eq!(update_available_label(AppLanguage::De, "1.2.0"), "Update v1.2.0 verfügbar");
        assert_eq!(update_available_label(AppLanguage::En, "1.2.0"), "Update v1.2.0 available");
    }
}
