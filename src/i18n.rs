use crate::models::AppLanguage;

/// Zero-allocation compile-time static string selector for DE / EN.
#[inline]
pub const fn tr(lang: AppLanguage, de: &'static str, en: &'static str) -> &'static str {
    match lang {
        AppLanguage::De => de,
        AppLanguage::En => en,
    }
}

pub fn playlist_count_label(lang: AppLanguage, count: usize) -> String {
    match lang {
        AppLanguage::De => {
            if count == 1 {
                "1 Playlist".to_string()
            } else {
                format!("{} Playlisten", count)
            }
        }
        AppLanguage::En => {
            if count == 1 {
                "1 Playlist".to_string()
            } else {
                format!("{} Playlists", count)
            }
        }
    }
}

pub fn video_count_label(lang: AppLanguage, count: usize) -> String {
    match lang {
        AppLanguage::De => {
            if count == 1 {
                "1 Video".to_string()
            } else {
                format!("{} Videos", count)
            }
        }
        AppLanguage::En => {
            if count == 1 {
                "1 video".to_string()
            } else {
                format!("{} videos", count)
            }
        }
    }
}

pub fn video_of_total_label(lang: AppLanguage, current_one_based: usize, total: usize) -> String {
    match lang {
        AppLanguage::De => format!("Video {} von {}", current_one_based, total),
        AppLanguage::En => format!("Video {} of {}", current_one_based, total),
    }
}
