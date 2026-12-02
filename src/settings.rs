use crate::store::Store;
use serde_json::{Value, json};

pub fn installed_font_families() -> Vec<String> {
    let mut families: Vec<String> = core_text::font_manager::copy_available_font_family_names()
        .iter()
        .map(|family| family.to_string())
        .filter(|family| !family.starts_with('.') && !family.is_empty())
        .collect();
    families.sort_by_key(|family| family.to_lowercase());
    families.dedup();
    families
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_fonts_and_custom_selection_round_trip() {
        let fonts = installed_font_families();
        assert!(!fonts.is_empty());
        let root = std::env::temp_dir().join(format!("verso-fonts-{}", uuid::Uuid::new_v4()));
        let store = Store::open_in(root.clone()).unwrap();
        let family = format!("local:{}", fonts[0]);
        ReaderSettings::save_from_json(&store, &json!({ "fontFamily": family })).unwrap();
        assert_eq!(ReaderSettings::load(&store).font_family, family);
        // Keep a missing font's preference so reinstalling it restores the choice.
        let missing = "local:Verso Missing Font";
        ReaderSettings::save_from_json(&store, &json!({ "fontFamily": missing })).unwrap();
        assert_eq!(ReaderSettings::load(&store).font_family, missing);
        for invalid in ["local:", "local:  ", "local:bad\nfont", "unknown"] {
            ReaderSettings::save_from_json(&store, &json!({ "fontFamily": invalid })).unwrap();
            assert_eq!(ReaderSettings::load(&store).font_family, missing);
        }
        ReaderSettings::save_from_json(&store, &json!({ "fontFamily": "original" })).unwrap();
        assert_eq!(ReaderSettings::load(&store).font_family, "original");
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
}

fn is_valid_font_family(family: &str) -> bool {
    matches!(family, "original" | "serif" | "sans-serif")
        || family.strip_prefix("local:").is_some_and(|name| {
            !name.trim().is_empty() && name.len() <= 512 && !name.chars().any(char::is_control)
        })
}

#[derive(Clone)]
pub struct ReaderSettings {
    pub font_size: f32,
    pub line_height: f32,
    pub content_width: f32,
    pub vertical_margin: f32,
    pub letter_spacing: f32,
    pub paragraph_spacing: f32,
    pub font_family: String,
    pub theme: String,
    pub spread: String,
}

pub fn is_valid_theme(theme: &str) -> bool {
    matches!(theme, "light" | "sepia" | "gray" | "dark")
}

pub fn theme_bg(theme: &str) -> u32 {
    match theme {
        "sepia" => 0xf8f1e3,
        "gray" => 0x49494c,
        "dark" => 0x161618,
        _ => 0xffffff,
    }
}

impl ReaderSettings {
    pub fn load(store: &Store) -> Self {
        let all = store.all_settings();
        let number = |key: &str, default: f32, min: f32, max: f32| {
            all.get(key)
                .and_then(|value| value.parse::<f32>().ok())
                .filter(|value| value.is_finite())
                .unwrap_or(default)
                .clamp(min, max)
        };
        Self {
            font_size: number("font_size", 18.0, 12.0, 32.0),
            line_height: number("line_height", 1.65, 1.2, 2.4),
            content_width: number("content_width", 760.0, 360.0, 1600.0),
            vertical_margin: number("vertical_margin", 26.0, 12.0, 140.0),
            letter_spacing: number("letter_spacing", 0.0, 0.0, 0.1),
            paragraph_spacing: number("paragraph_spacing", 1.0, 0.5, 2.4),
            font_family: all
                .get("font_family")
                .filter(|family| is_valid_font_family(family))
                .cloned()
                .unwrap_or_else(|| "original".to_owned()),
            theme: all
                .get("theme")
                .filter(|theme| is_valid_theme(theme))
                .cloned()
                .unwrap_or_else(|| "light".to_owned()),
            spread: all
                .get("spread")
                .filter(|spread| matches!(spread.as_str(), "auto" | "none"))
                .cloned()
                .unwrap_or_else(|| "auto".to_owned()),
        }
    }

    pub fn save_from_json(store: &Store, value: &Value) -> anyhow::Result<()> {
        let mut pairs: Vec<(&str, String)> = Vec::with_capacity(9);
        let mut push_num = |json_key: &str, db_key: &'static str, min: f64, max: f64| {
            if let Some(num) = value
                .get(json_key)
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite())
            {
                let clamped = num.clamp(min, max);
                pairs.push((db_key, format!("{clamped:.2}")));
            }
        };
        push_num("fontSize", "font_size", 12.0, 32.0);
        push_num("lineHeight", "line_height", 1.2, 2.4);
        push_num("contentWidth", "content_width", 360.0, 1600.0);
        push_num("verticalMargin", "vertical_margin", 12.0, 140.0);
        push_num("letterSpacing", "letter_spacing", 0.0, 0.1);
        push_num("paragraphSpacing", "paragraph_spacing", 0.5, 2.4);
        if let Some(family) = value
            .get("fontFamily")
            .and_then(Value::as_str)
            .filter(|f| is_valid_font_family(f))
        {
            pairs.push(("font_family", family.to_owned()));
        }
        if let Some(theme) = value
            .get("theme")
            .and_then(Value::as_str)
            .filter(|t| is_valid_theme(t))
        {
            pairs.push(("theme", theme.to_owned()));
        }
        if let Some(spread) = value
            .get("spread")
            .and_then(Value::as_str)
            .filter(|s| matches!(*s, "auto" | "none"))
        {
            pairs.push(("spread", spread.to_owned()));
        }
        store.save_settings_batch(&pairs)
    }

    pub fn json(&self) -> Value {
        json!({
            "fontSize": self.font_size,
            "lineHeight": self.line_height,
            "contentWidth": self.content_width,
            "verticalMargin": self.vertical_margin,
            "letterSpacing": self.letter_spacing,
            "paragraphSpacing": self.paragraph_spacing,
            "fontFamily": self.font_family,
            "theme": self.theme,
            "spread": self.spread,
        })
    }
}
