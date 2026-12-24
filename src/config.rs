use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemeMode {
    pub fn is_dark(self) -> bool {
        match self {
            ThemeMode::System => crate::win32_util::is_system_dark_mode(),
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default)]
    pub groups: Vec<FolderGroup>,
}

fn default_version() -> u32 {
    1
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            version: 1,
            theme: ThemeMode::System,
            groups: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderGroup {
    pub id: String,
    pub name: String,
    #[serde(default = "default_columns")]
    pub columns: u32,
    #[serde(default = "default_icon_grid")]
    pub icon_grid: u32, // 2 = 2x2 collage, 3 = 3x3 collage
    #[serde(default)]
    pub icon_rev: u32,
    #[serde(default)]
    pub apps: Vec<AppEntry>,
}

fn default_columns() -> u32 {
    4
}

fn default_icon_grid() -> u32 {
    2
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppEntry {
    pub name: String,
    /// Path to .exe, .lnk, .url, directory, or `shell:AppsFolder\<AUMID>` for UWP/Store apps
    pub target: String,
    #[serde(default)]
    pub args: String,
    #[serde(default)]
    pub working_dir: String,
    /// Optional custom icon path; if empty, extracted from `target`
    #[serde(default)]
    pub custom_icon: String,
}

impl FolderGroup {
    pub fn new(name: impl Into<String>) -> Self {
        let name = name.into();
        let id = generate_id(&name);
        Self {
            id,
            name,
            columns: 4,
            icon_grid: 2,
            icon_rev: 1,
            apps: Vec::new(),
        }
    }

    pub fn icon_filename(&self) -> String {
        format!("{}_v{}.ico", self.id, self.icon_rev)
    }

    pub fn shortcut_filename(&self) -> String {
        let safe = sanitize_filename(&self.name);
        if safe.is_empty() {
            format!("{}.lnk", self.id)
        } else {
            format!("{}.lnk", safe)
        }
    }
}

/// Returns the root data directory (`%LOCALAPPDATA%\Taskfold`, or portable `./taskfold-data` if a `portable.flag` exists next to the executable).
pub fn data_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if dir.join("portable.flag").exists() {
                let p = dir.join("taskfold-data");
                let _ = fs::create_dir_all(&p);
                return p;
            }
        }
    }

    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("Taskfold");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn icons_dir() -> PathBuf {
    let dir = data_dir().join("icons");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn shortcuts_dir() -> PathBuf {
    let dir = data_dir().join("shortcuts");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn config_path() -> PathBuf {
    data_dir().join("groups.json")
}

pub fn load_config() -> AppConfig {
    let path = config_path();
    match fs::read_to_string(&path) {
        Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
        Err(_) => AppConfig::default(),
    }
}

pub fn save_config(cfg: &AppConfig) -> Result<(), String> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create_dir_all failed: {e}"))?;
    }
    let json = serde_json::to_string_pretty(cfg).map_err(|e| format!("serialize failed: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| format!("write tmp failed: {e}"))?;
    // Atomic-ish replace on Windows
    if path.exists() {
        let _ = fs::remove_file(&path);
    }
    fs::rename(&tmp, &path).map_err(|e| format!("rename failed: {e}"))?;
    Ok(())
}

pub fn generate_id(name: &str) -> String {
    let slug: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(20)
        .collect();

    let ticks = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() & 0xFFFFF)
        .unwrap_or(0);

    if slug.is_empty() {
        format!("folder-{:05x}", ticks)
    } else {
        format!("{}-{:05x}", slug, ticks)
    }
}

pub fn sanitize_filename(name: &str) -> String {
    let invalid = ['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
    name.trim()
        .chars()
        .map(|c| {
            if invalid.contains(&c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect::<String>()
        .trim_matches(|c| c == '.' || c == ' ')
        .to_string()
}

pub fn display_name_from_path(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("shell:AppsFolder\\") {
        return rest.to_string();
    }
    Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("App")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_filename() {
        assert_eq!(sanitize_filename("Dev: Tools / AI*"), "Dev_ Tools _ AI_");
        assert_eq!(sanitize_filename("  Games.  "), "Games");
    }

    #[test]
    fn test_group_creation_and_roundtrip() {
        let mut cfg = AppConfig::default();
        let mut g = FolderGroup::new("Work Apps");
        g.apps.push(AppEntry {
            name: "Notepad".into(),
            target: r"C:\Windows\notepad.exe".into(),
            args: String::new(),
            working_dir: String::new(),
            custom_icon: String::new(),
        });
        cfg.groups.push(g);
        let json = serde_json::to_string(&cfg).unwrap();
        let parsed: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.groups.len(), 1);
        assert_eq!(parsed.groups[0].name, "Work Apps");
        assert_eq!(parsed.groups[0].apps[0].name, "Notepad");
    }

    #[test]
    fn test_theme_mode_roundtrip_and_default() {
        let legacy_json = r#"{"version":1,"groups":[]}"#;
        let legacy: AppConfig = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(legacy.theme, ThemeMode::System);

        let mut cfg = AppConfig {
            theme: ThemeMode::Light,
            ..Default::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let parsed: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.theme, ThemeMode::Light);
        assert!(!parsed.theme.is_dark());

        cfg.theme = ThemeMode::Dark;
        let json = serde_json::to_string(&cfg).unwrap();
        let parsed: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.theme, ThemeMode::Dark);
        assert!(parsed.theme.is_dark());
    }
}
