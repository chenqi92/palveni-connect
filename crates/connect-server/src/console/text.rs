//! Interface language. English by default; Chinese when the locale says so.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    En,
    Zh,
}

impl Lang {
    /// Reads `LC_ALL`, `LC_MESSAGES` and `LANG` in that order (the first one
    /// set decides): Chinese for `zh*`, English otherwise.
    pub fn from_env() -> Self {
        for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(value) = std::env::var(var)
                && !value.is_empty()
            {
                return Self::from_locale(&value);
            }
        }
        Self::En
    }

    pub fn from_locale(locale: &str) -> Self {
        if locale.to_ascii_lowercase().starts_with("zh") {
            Self::Zh
        } else {
            Self::En
        }
    }

    /// `en` or `zh` (also `zh-CN`, `zh_TW`…).
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.to_ascii_lowercase();
        if text == "en" || text.starts_with("en-") || text.starts_with("en_") {
            Some(Self::En)
        } else if text.starts_with("zh") {
            Some(Self::Zh)
        } else {
            None
        }
    }
}

/// Picks the string for `lang`.
pub fn tr(lang: Lang, en: &'static str, zh: &'static str) -> &'static str {
    match lang {
        Lang::En => en,
        Lang::Zh => zh,
    }
}

/// "3 min ago" / "3 分钟前".
pub fn ago(lang: Lang, now: u64, then: u64) -> String {
    let seconds = now.saturating_sub(then);
    match (lang, seconds) {
        (Lang::En, 0..60) => "just now".to_owned(),
        (Lang::En, 60..3600) => format!("{} min ago", seconds / 60),
        (Lang::En, 3600..86_400) => format!("{} h ago", seconds / 3600),
        (Lang::En, _) => format!("{} d ago", seconds / 86_400),
        (Lang::Zh, 0..60) => "刚刚".to_owned(),
        (Lang::Zh, 60..3600) => format!("{} 分钟前", seconds / 60),
        (Lang::Zh, 3600..86_400) => format!("{} 小时前", seconds / 3600),
        (Lang::Zh, _) => format!("{} 天前", seconds / 86_400),
    }
}

/// `YYYY-MM-DD HH:MM` in UTC.
pub fn date(timestamp: u64) -> String {
    let days = timestamp / 86_400;
    let minutes = (timestamp % 86_400) / 60;
    // Civil-from-days (Howard Hinnant), for days since 1970-01-01.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        minutes / 60,
        minutes % 60
    )
}
