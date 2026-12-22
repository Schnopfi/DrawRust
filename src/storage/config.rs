use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::TextFont;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    pub workspace_root: PathBuf,
    #[serde(default)]
    pub last_page: Option<PathBuf>,
    #[serde(default = "default_true")]
    pub sidebar_open: bool,
    #[serde(default)]
    pub dark_mode: bool,
    #[serde(default = "default_true")]
    pub scribble_to_erase: bool,
    #[serde(default)]
    pub text_font: TextFont,
    #[serde(default)]
    pub excalidraw_images_dir: Option<PathBuf>,
}

fn default_true() -> bool {
    true
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            workspace_root: default_workspace_root(),
            last_page: None,
            sidebar_open: true,
            dark_mode: false,
            scribble_to_erase: true,
            text_font: TextFont::Sans,
            excalidraw_images_dir: None,
        }
    }
}

pub fn default_config_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(app_data) = std::env::var_os("APPDATA") {
            return PathBuf::from(app_data).join("drawrust").join("config.json");
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("drawrust").join("config.json");
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            if !home.is_empty() {
                return PathBuf::from(home)
                    .join(".config")
                    .join("drawrust")
                    .join("config.json");
            }
        }
    }

    PathBuf::from(".drawrust_config.json")
}

pub fn default_workspace_root() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            return PathBuf::from(profile).join("DrawRustNotebooks");
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        if let Some(home) = std::env::var_os("HOME") {
            if !home.is_empty() {
                return PathBuf::from(home).join("DrawRustNotebooks");
            }
        }
    }

    PathBuf::from("notebooks")
}

impl AppConfig {
    pub fn load_or_default() -> Self {
        Self::load_from(&default_config_path())
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(bytes) = fs::read(path) else {
            return Self::default();
        };
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&default_config_path())
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Config-Ordner konnte nicht erstellt werden: {e}"))?;
            }
        }

        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|e| format!("Config-Serialisierung fehlgeschlagen: {e}"))?;

        let mut tmp_name = path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_else(|| "config.json".into());
        tmp_name.push(".tmp");
        let tmp_path = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
            _ => PathBuf::from(tmp_name),
        };

        {
            let mut file = File::create(&tmp_path)
                .map_err(|e| format!("Temp-Config konnte nicht erstellt werden: {e}"))?;
            file.write_all(&bytes)
                .map_err(|e| format!("Config schreiben fehlgeschlagen: {e}"))?;
            file.sync_all()
                .map_err(|e| format!("Config sync fehlgeschlagen: {e}"))?;
        }

        if let Err(e) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("Config umbenennen fehlgeschlagen: {e}"));
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_atomic() {
        let dir = std::env::temp_dir().join(format!("drawrust_cfg_test_{}", uuid::Uuid::new_v4()));
        let cfg_path = dir.join("config.json");

        let cfg = AppConfig {
            workspace_root: dir.join("notebooks"),
            last_page: Some(dir.join("notebooks/Std/Sec/Page.draw")),
            sidebar_open: false,
            dark_mode: true,
            scribble_to_erase: false,
            text_font: TextFont::CascadiaCode,
            excalidraw_images_dir: Some(dir.join("attachments")),
        };

        cfg.save_to(&cfg_path).expect("save config should succeed");
        let loaded = AppConfig::load_from(&cfg_path);
        assert_eq!(loaded, cfg);

        let _ = fs::remove_dir_all(&dir);
    }
}
