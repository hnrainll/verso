use crate::store::Store;
use serde_json::{Value, json};

/// A missing book key inherits; "original" is an explicit publisher-style choice.
pub struct ReadingPreferences;

impl ReadingPreferences {
    pub fn factory() -> Value {
        json!({"fontFamily":"original", "textSize":{"mode":"scale","value":100},
            "lineHeight":"original", "letterSpacing":"original", "paragraphSpacing":"original",
            "pageColors":"theme", "contentWidth":760, "verticalMargin":26, "spread":"double", "theme":"light"})
    }

    fn valid(key: &str, value: &Value, defaults: bool) -> bool {
        let number = |min: f64, max: f64| {
            value
                .as_f64()
                .is_some_and(|v| v.is_finite() && (min..=max).contains(&v))
        };
        match key {
            "fontFamily" => value.as_str().is_some_and(is_valid_font_family),
            "textSize" => value.as_object().is_some_and(|v| {
                let mode = v.get("mode").and_then(Value::as_str);
                let range = match mode {
                    Some("scale") => 50.0..=250.0,
                    Some("absolute") => 12.0..=40.0,
                    _ => return false,
                };
                v.len() == 2
                    && v.get("value")
                        .and_then(Value::as_f64)
                        .is_some_and(|n| n.is_finite() && range.contains(&n))
            }),
            "lineHeight" => value == "original" || number(1.0, 3.0),
            "letterSpacing" => value == "original" || number(0.0, 0.2),
            "paragraphSpacing" => value == "original" || number(0.0, 3.0),
            "pageColors" => matches!(value.as_str(), Some("original" | "theme")),
            "contentWidth" => number(360.0, 1600.0),
            "verticalMargin" => number(12.0, 140.0),
            "spread" => matches!(value.as_str(), Some("auto" | "none" | "double")),
            "theme" => defaults && value.as_str().is_some_and(is_valid_theme),
            _ => false,
        }
    }

    fn normalize(key: &str, value: &Value) -> Value {
        if key == "spread" && value == "auto" {
            json!("double")
        } else {
            value.clone()
        }
    }

    fn sanitize(value: &Value, defaults: bool) -> Value {
        let mut result = serde_json::Map::new();
        if let Some(map) = value.as_object() {
            for (key, value) in map {
                if Self::valid(key, value, defaults) {
                    result.insert(key.clone(), Self::normalize(key, value));
                }
            }
        }
        Value::Object(result)
    }

    pub fn defaults(store: &Store) -> Value {
        let mut result = Self::factory();
        if let Some(saved) = store
            .setting("reading_defaults_v2")
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        {
            result
                .as_object_mut()
                .unwrap()
                .extend(Self::sanitize(&saved, true).as_object().unwrap().clone());
        } else {
            // Migrate the old effective behavior, including original mode's inactive controls.
            let old = ReaderSettings::load(store);
            result["theme"] = json!(old.theme);
            result["contentWidth"] = json!(old.content_width);
            result["verticalMargin"] = json!(old.vertical_margin);
            result["spread"] = json!(old.spread);
            result["fontFamily"] = json!(old.font_family);
            if old.font_family != "original" {
                result["textSize"] = json!({"mode":"absolute","value":old.font_size});
                result["lineHeight"] = json!(old.line_height);
                result["letterSpacing"] = json!(old.letter_spacing);
                result["paragraphSpacing"] = json!(old.paragraph_spacing);
            }
        }
        result
    }

    pub fn overrides(store: &Store, book_id: i64) -> anyhow::Result<Value> {
        Ok(store
            .book_settings(book_id)?
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .map(|value| Self::sanitize(&value, false))
            .unwrap_or_else(|| json!({})))
    }

    pub fn snapshot(store: &Store, book_id: i64) -> anyhow::Result<Value> {
        let defaults = Self::defaults(store);
        let overrides = Self::overrides(store, book_id)?;
        let mut effective = defaults.clone();
        effective
            .as_object_mut()
            .unwrap()
            .extend(overrides.as_object().unwrap().clone());
        Ok(json!({"defaults":defaults,"overrides":overrides,"effective":effective}))
    }

    pub fn save_patch(store: &Store, book_id: Option<i64>, patch: &Value) -> anyhow::Result<()> {
        let mut values = match book_id {
            Some(id) => Self::overrides(store, id)?,
            None => Self::defaults(store),
        };
        if let Some(map) = patch.as_object() {
            for (key, value) in map {
                if book_id.is_some() && value.is_null() {
                    values.as_object_mut().unwrap().remove(key);
                } else if Self::valid(key, value, book_id.is_none()) {
                    values[key] = Self::normalize(key, value);
                }
            }
        }
        match book_id {
            Some(id) => store.save_book_settings(id, &values.to_string()),
            None => store.save_settings_batch(&[
                ("reading_defaults_v2", values.to_string()),
                (
                    "theme",
                    values["theme"].as_str().unwrap_or("light").to_owned(),
                ),
            ]),
        }
    }
}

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
                .filter(|spread| matches!(spread.as_str(), "auto" | "none" | "double"))
                .map(|spread| {
                    if spread == "auto" {
                        "double".to_owned()
                    } else {
                        spread.clone()
                    }
                })
                .unwrap_or_else(|| "double".to_owned()),
        }
    }
}

#[cfg(test)]
mod preference_tests {
    use super::*;
    use crate::book::BookMeta;

    #[test]
    fn double_page_default_normalizes_legacy_auto_and_preserves_single_page() {
        let root = std::env::temp_dir().join(format!("verso-layout-{}", uuid::Uuid::new_v4()));
        let store = Store::open_in(root.clone()).unwrap();
        assert_eq!(ReadingPreferences::defaults(&store)["spread"], "double");
        store.save_setting("spread", "none").unwrap();
        assert_eq!(ReadingPreferences::defaults(&store)["spread"], "none");
        store.save_setting("spread", "auto").unwrap();
        assert_eq!(ReadingPreferences::defaults(&store)["spread"], "double");
        store
            .save_setting("reading_defaults_v2", r#"{"spread":"auto"}"#)
            .unwrap();
        assert_eq!(ReadingPreferences::defaults(&store)["spread"], "double");
        let path = root.join("book.epub");
        std::fs::write(&path, b"layout book").unwrap();
        let book = BookMeta {
            title: "Book".into(),
            author: String::new(),
            cover: None,
        };
        let entry = store.record_open(&path, b"layout book", &book).unwrap();
        store
            .save_book_settings(entry.id, r#"{"spread":"auto"}"#)
            .unwrap();
        assert_eq!(
            ReadingPreferences::snapshot(&store, entry.id).unwrap()["effective"]["spread"],
            "double"
        );
        ReadingPreferences::save_patch(&store, Some(entry.id), &json!({"spread":"none"})).unwrap();
        ReadingPreferences::save_patch(&store, None, &json!({"spread":"double"})).unwrap();
        assert_eq!(
            ReadingPreferences::snapshot(&store, entry.id).unwrap()["effective"]["spread"],
            "none"
        );
        assert_eq!(ReadingPreferences::defaults(&store)["spread"], "double");
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn defaults_overrides_publisher_choice_and_reopen_are_independent() {
        let root = std::env::temp_dir().join(format!("verso-preferences-{}", uuid::Uuid::new_v4()));
        let store = Store::open_in(root.clone()).unwrap();
        let book = BookMeta {
            title: "Book".into(),
            author: String::new(),
            cover: None,
        };
        let path = root.join("one.epub");
        std::fs::write(&path, b"one").unwrap();
        let first = store.record_open(&path, b"one", &book).unwrap();
        let second_path = root.join("two.epub");
        std::fs::write(&second_path, b"two").unwrap();
        let second = store.record_open(&second_path, b"two", &book).unwrap();
        ReadingPreferences::save_patch(
            &store,
            None,
            &json!({"fontFamily":"sans-serif","lineHeight":1.65}),
        )
        .unwrap();
        ReadingPreferences::save_patch(&store, Some(first.id), &json!({"fontFamily":"original"}))
            .unwrap();
        ReadingPreferences::save_patch(
            &store,
            None,
            &json!({"fontFamily":"serif","lineHeight":1.8}),
        )
        .unwrap();
        let first_state = ReadingPreferences::snapshot(&store, first.id).unwrap();
        assert_eq!(first_state["effective"]["fontFamily"], "original");
        assert_eq!(first_state["effective"]["lineHeight"], 1.8);
        assert_eq!(
            ReadingPreferences::snapshot(&store, second.id).unwrap()["effective"]["fontFamily"],
            "serif"
        );
        // Explicitly selecting the same value pins it; only null restores inheritance.
        ReadingPreferences::save_patch(&store, Some(first.id), &json!({"lineHeight":1.8})).unwrap();
        ReadingPreferences::save_patch(&store, None, &json!({"lineHeight":2.0})).unwrap();
        assert_eq!(
            ReadingPreferences::snapshot(&store, first.id).unwrap()["effective"]["lineHeight"],
            1.8
        );
        ReadingPreferences::save_patch(&store, Some(first.id), &json!({"lineHeight":null}))
            .unwrap();
        assert_eq!(
            ReadingPreferences::snapshot(&store, first.id).unwrap()["effective"]["lineHeight"],
            2.0
        );
        // Invalid settings cannot leak across scopes or overwrite a valid preference.
        ReadingPreferences::save_patch(&store, Some(first.id), &json!({"theme":"dark","fontFamily":"local:","lineHeight":999,"textSize":{"mode":"scale","value":0}})).unwrap();
        assert_eq!(
            ReadingPreferences::overrides(&store, first.id).unwrap(),
            json!({"fontFamily":"original"})
        );
        let fonts = installed_font_families();
        assert!(!fonts.is_empty());
        ReadingPreferences::save_patch(
            &store,
            Some(second.id),
            &json!({"fontFamily":format!("local:{}",fonts[0])}),
        )
        .unwrap();
        let moved = root.join("moved.epub");
        std::fs::rename(&path, &moved).unwrap();
        assert_eq!(
            store.record_open(&moved, b"one", &book).unwrap().id,
            first.id
        );
        let id = first.id;
        drop(store);
        let store = Store::open_in(root.clone()).unwrap();
        assert_eq!(
            ReadingPreferences::snapshot(&store, id).unwrap()["effective"]["fontFamily"],
            "original"
        );
        ReadingPreferences::save_patch(&store, Some(id), &json!({"fontFamily":null})).unwrap();
        assert_eq!(
            ReadingPreferences::snapshot(&store, id).unwrap()["effective"]["fontFamily"],
            "serif"
        );
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn migrates_only_effective_legacy_settings_and_preserves_defaults_after_restart() {
        let root = std::env::temp_dir().join(format!("verso-migration-{}", uuid::Uuid::new_v4()));
        let store = Store::open_in(root.clone()).unwrap();
        store
            .save_settings_batch(&[
                ("font_family", "original".into()),
                ("font_size", "28".into()),
                ("line_height", "2.1".into()),
            ])
            .unwrap();
        let defaults = ReadingPreferences::defaults(&store);
        assert_eq!(defaults["textSize"], json!({"mode":"scale","value":100}));
        assert_eq!(defaults["lineHeight"], "original");
        store.save_setting("font_family", "serif").unwrap();
        let defaults = ReadingPreferences::defaults(&store);
        assert_eq!(
            defaults["textSize"],
            json!({"mode":"absolute","value":28.0})
        );
        assert!((defaults["lineHeight"].as_f64().unwrap() - 2.1).abs() < 0.001);
        ReadingPreferences::save_patch(&store, None, &json!({"lineHeight":"original"})).unwrap();
        store.save_setting("font_family", "original").unwrap();
        assert_eq!(ReadingPreferences::defaults(&store)["fontFamily"], "serif");
        assert_eq!(
            ReadingPreferences::defaults(&store)["lineHeight"],
            "original"
        );
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
}
