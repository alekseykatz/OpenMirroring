//! Window preferences, kept in viewer.json. No keys of the phone are kept in it.
use std::path::PathBuf;

use serde_json::{Map, Value, json};

pub struct Config {
    path: PathBuf,
    values: Map<String, Value>,
}

impl Config {
    pub fn open(path: Option<PathBuf>) -> Self {
        let path = path.unwrap_or_else(|| crate::paths::data_dir().join("viewer.json"));
        let mut values = json!({
            "scale": 0.0, "muted": false, "on_top": false, "frame": true, "sides": true, "gpu": true,
            "centre": null, "phone": "", "model": "", "language": "auto", "keys": {}, "dimmed": null,
            "updates": true, "asked": 0, "unlock": false, "unlock_failed": 0, "only_pressed": false, "lock_with": false,
            "volume": 100, "tray": false
        });
        let values = values.as_object_mut().map(std::mem::take).unwrap_or_default();
        let mut config = Config { path, values };
        if let Ok(text) = std::fs::read_to_string(&config.path)
            && let Ok(Value::Object(saved)) = serde_json::from_str(&text)
        {
            for (key, value) in saved {
                if let Some(slot) = config.values.get_mut(&key) {
                    *slot = value;
                }
            }
        }
        config
    }

    pub fn get(&self, key: &str) -> &Value {
        self.values.get(key).unwrap_or(&Value::Null)
    }

    pub fn flag(&self, key: &str) -> bool {
        self.get(key).as_bool().unwrap_or(false)
    }

    pub fn number(&self, key: &str) -> f64 {
        self.get(key).as_f64().unwrap_or(0.0)
    }

    pub fn text(&self, key: &str) -> &str {
        self.get(key).as_str().unwrap_or("")
    }

    pub fn set(&mut self, key: &str, value: impl Into<Value>) {
        let value = value.into();
        if self.values.get(key) == Some(&value) {
            return;
        }
        self.values.insert(key.to_string(), value);
        let temp = self.path.with_extension("json.tmp");
        let text = Value::Object(self.values.clone()).to_string();
        if std::fs::write(&temp, text).and_then(|_| std::fs::rename(&temp, &self.path)).is_err() {
            crate::log!("config", "cannot save the preferences");
        }
    }
}
