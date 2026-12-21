//! The 11 UI locales, embedded.

use std::collections::HashMap;

pub const LANGS: &[(&str, &str)] = &[
    ("en", "English"),
    ("id", "Bahasa Indonesia"),
    ("es", "Español"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("zh", "中文"),
    ("ru", "Русский"),
    ("hi", "हिन्दी"),
    ("tl", "Tagalog"),
    ("ar", "العربية"),
    ("ckb", "کوردی"),
];

fn raw(lang: &str) -> &'static str {
    match lang {
        "id" => include_str!("../../assets/i18n/id.json"),
        "es" => include_str!("../../assets/i18n/es.json"),
        "ja" => include_str!("../../assets/i18n/ja.json"),
        "ko" => include_str!("../../assets/i18n/ko.json"),
        "zh" => include_str!("../../assets/i18n/zh.json"),
        "ru" => include_str!("../../assets/i18n/ru.json"),
        "hi" => include_str!("../../assets/i18n/hi.json"),
        "tl" => include_str!("../../assets/i18n/tl.json"),
        "ar" => include_str!("../../assets/i18n/ar.json"),
        "ckb" => include_str!("../../assets/i18n/ckb.json"),
        _ => include_str!("../../assets/i18n/en.json"),
    }
}

pub struct I18n {
    map: HashMap<String, String>,
    en: HashMap<String, String>,
    pub lang: String,
}

fn clean(s: &str) -> String {
    s.replace("<br>", "\n").replace("<br/>", "\n").replace("<b>", "").replace("</b>", "")
}

impl I18n {
    pub fn new(lang: &str) -> Self {
        // Non-string entries (step lists, loader phrases) are skipped.
        let load = |l: &str| -> HashMap<String, String> {
            let v: HashMap<String, serde_json::Value> = serde_json::from_str(raw(l)).unwrap_or_default();
            v.into_iter().filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string()))).collect()
        };
        I18n { map: load(lang), en: load("en"), lang: lang.into() }
    }
    /// Translation, else English, else `default` (for strings new in Donat).
    pub fn t(&self, key: &str, default: &str) -> String {
        self.map.get(key).or_else(|| self.en.get(key)).map(|s| clean(s)).unwrap_or_else(|| default.to_string())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn all_locales_parse() {
        for (l, _) in super::LANGS {
            let t = super::I18n::new(l);
            assert!(t.map.len() > 500, "{l}");
            assert!(!t.t("nav-home", "x").is_empty());
        }
    }
}
