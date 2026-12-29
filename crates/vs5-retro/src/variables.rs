//! Core options: the core declares them (`SET_VARIABLES`, "Description;
//! default|other|...") and reads them back (`GET_VARIABLE`). The player can
//! set any of them in `options\<core>.txt`, one `key=value` a line; a value
//! the core does not offer is ignored.

use std::{collections::HashMap, ffi::CString, path::Path};

#[derive(Default)]
pub struct Variables {
    values: HashMap<String, CString>,
    choices: HashMap<String, Vec<String>>,
    overrides: HashMap<String, String>,
}

impl Variables {
    pub fn with_overrides_from(file: &Path) -> Self {
        Self::with_defaults_and_file(&[], Some(file))
    }

    /// Loads built-in defaults first, then overlays any user `key=value`
    /// overrides from `options\<core>.txt`.
    pub fn with_defaults_and_file(defaults: &[(String, String)], file: Option<&Path>) -> Self {
        let mut v = Self::default();
        for (k, val) in defaults {
            v.overrides.insert(k.clone(), val.clone());
        }
        if let Some(file) = file {
            if let Ok(text) = std::fs::read_to_string(file) {
                for line in text.lines() {
                    let line = line.trim();
                    if line.starts_with('#') {
                        continue;
                    }
                    if let Some((k, val)) = line.split_once('=') {
                        v.overrides.insert(k.trim().to_string(), val.trim().trim_matches('"').to_string());
                    }
                }
            }
        }
        v
    }

    /// The core's declarations: each key takes the player's value when the
    /// core offers it, its default otherwise.
    pub fn declare(&mut self, list: &[(String, String)]) {
        for (key, decl) in list {
            let options: Vec<String> = decl.split_once(';').map(|(_, o)| o).unwrap_or(decl).trim().split('|').map(str::to_string).collect();
            let Some(default) = options.first().cloned() else { continue };
            let chosen = self.overrides.get(key).filter(|o| options.contains(o)).cloned().unwrap_or(default);
            if let Ok(c) = CString::new(chosen) {
                self.values.insert(key.clone(), c);
            }
            self.choices.insert(key.clone(), options);
        }
    }

    pub fn get(&self, key: &str) -> Option<&CString> {
        self.values.get(key)
    }

    /// The core changing one of its own (`SET_VARIABLE`).
    pub fn set(&mut self, key: &str, value: &str) -> bool {
        let known = self.choices.get(key).is_some_and(|c| c.iter().any(|o| o == value));
        if known {
            if let Ok(c) = CString::new(value) {
                self.values.insert(key.to_string(), c);
            }
        }
        known
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_overrides_and_unknown_values() {
        let dir = std::env::temp_dir().join(format!("vs5-vars-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("core.txt");
        std::fs::write(&file, "# mine\nregion = PAL\naspect=\"bogus\"\n").unwrap();
        let mut v = Variables::with_overrides_from(&file);
        v.declare(&[
            ("region".into(), "Region; Auto|NTSC|PAL".into()),
            ("aspect".into(), "Aspect ratio; 4:3|16:9".into()),
        ]);
        assert_eq!(v.get("region").unwrap().to_str().unwrap(), "PAL");
        assert_eq!(v.get("aspect").unwrap().to_str().unwrap(), "4:3");
        assert!(v.get("none").is_none());
        assert!(v.set("aspect", "16:9") && !v.set("aspect", "1:1"));
        assert_eq!(v.get("aspect").unwrap().to_str().unwrap(), "16:9");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
