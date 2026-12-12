//! Settings repository: the whole [`Settings`] object stored as one JSON row,
//! merged over defaults so new fields get sensible values after upgrades.

use fp_core::dto::{Settings, SettingsPatch};
use rusqlite::{params, OptionalExtension};

use crate::{Store, StoreResult};

const KEY: &str = "app";

impl Store {
    /// Current settings, or `defaults` if none were saved yet.
    pub fn settings_get(&self, defaults: &Settings) -> StoreResult<Settings> {
        let raw: Option<String> = self
            .conn()
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![KEY],
                |r| r.get(0),
            )
            .optional()?;
        let Some(raw) = raw else {
            return Ok(defaults.clone());
        };

        // Merge stored JSON over defaults so missing (new) fields fall back.
        let mut merged = serde_json::to_value(defaults)?;
        let stored: serde_json::Value = serde_json::from_str(&raw)?;
        if let (Some(m), Some(s)) = (merged.as_object_mut(), stored.as_object()) {
            for (k, v) in s {
                m.insert(k.clone(), v.clone());
            }
        }
        Ok(serde_json::from_value(merged)?)
    }

    /// Apply `patch` and persist; returns the updated settings.
    pub fn settings_update(
        &self,
        defaults: &Settings,
        patch: SettingsPatch,
    ) -> StoreResult<Settings> {
        let mut s = self.settings_get(defaults)?;
        s.apply(patch);
        let raw = serde_json::to_string(&s)?;
        self.conn().execute(
            "INSERT INTO settings(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![KEY, raw],
        )?;
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use fp_core::dto::{PathDisplayMode, Settings, SettingsPatch};

    use crate::Store;

    #[test]
    fn defaults_then_patch_round_trip() {
        let store = Store::open_in_memory().unwrap();
        let defaults = Settings::defaults("Test Mac");
        assert_eq!(store.settings_get(&defaults).unwrap(), defaults);

        let patch = SettingsPatch {
            path_display_mode: Some(PathDisplayMode::Full),
            discoverable: Some(false),
            ..Default::default()
        };
        let updated = store.settings_update(&defaults, patch).unwrap();
        assert_eq!(updated.path_display_mode, PathDisplayMode::Full);
        assert!(!updated.discoverable);
        assert_eq!(updated.device_name, "Test Mac");
        assert_eq!(store.settings_get(&defaults).unwrap(), updated);
    }
}
