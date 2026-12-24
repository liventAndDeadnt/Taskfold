use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, SHGetKnownFolderItem,
    KF_FLAG_DEFAULT, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
};

#[derive(Debug, Clone)]
pub struct DiscoveredApp {
    pub name: String,
    pub target: String,
    pub source: &'static str, // "App" | "Start Menu"
}

/// Scans Windows installed applications from `shell:AppsFolder` (includes Microsoft Store/UWP/MSIX
/// AND desktop apps) plus Start Menu `.lnk` folders as fallback, deduplicated and sorted alphabetically.
pub fn scan_installed_apps() -> Vec<DiscoveredApp> {
    let mut results = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();

    // 1. Scan shell:AppsFolder (captures UWP/Store apps like Windows Terminal, WhatsApp, etc. + installed Win32 apps)
    for app in scan_apps_folder() {
        let key = app.name.to_lowercase();
        if !key.is_empty() && !is_noise_entry(&key) && seen_names.insert(key) {
            results.push(app);
        }
    }

    // 2. Supplement with Start Menu `.lnk` files (in case any portable/custom shortcuts aren't indexed in AppsFolder)
    let mut roots = Vec::new();
    if let Ok(pd) = std::env::var("ProgramData") {
        roots.push(PathBuf::from(pd).join(r"Microsoft\Windows\Start Menu\Programs"));
    }
    if let Ok(ad) = std::env::var("APPDATA") {
        roots.push(PathBuf::from(ad).join(r"Microsoft\Windows\Start Menu\Programs"));
    }

    for root in roots {
        scan_start_menu_dir(&root, &mut results, &mut seen_names, 0);
    }

    results.sort_by_key(|a| a.name.to_lowercase());
    results
}

fn is_noise_entry(lower_name: &str) -> bool {
    lower_name.contains("uninstall")
        || lower_name.contains("readme")
        || lower_name.contains("documentation")
        || lower_name.contains("release notes")
        || lower_name.starts_with("taskfold")
}

fn scan_apps_folder() -> Vec<DiscoveredApp> {
    let mut out = Vec::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        if let Ok(folder) =
            SHGetKnownFolderItem::<_, IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)
        {
            if let Ok(enumerator) =
                folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems)
            {
                let mut items: [Option<IShellItem>; 1] = [None];
                let mut fetched = 0u32;
                while enumerator.Next(&mut items, Some(&mut fetched)).is_ok() && fetched > 0 {
                    if let Some(item) = items[0].take() {
                        let name = item
                            .GetDisplayName(SIGDN_NORMALDISPLAY)
                            .ok()
                            .and_then(|p| {
                                let s = p.to_string().ok();
                                windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
                                s
                            })
                            .unwrap_or_default();

                        let parsing = item
                            .GetDisplayName(SIGDN_PARENTRELATIVEPARSING)
                            .ok()
                            .and_then(|p| {
                                let s = p.to_string().ok();
                                windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
                                s
                            })
                            .unwrap_or_default();

                        if !name.is_empty() && !parsing.is_empty() {
                            out.push(DiscoveredApp {
                                name,
                                target: format!("shell:AppsFolder\\{}", parsing),
                                source: "App",
                            });
                        }
                    }
                    fetched = 0;
                }
            }
        }

        CoUninitialize();
    }
    out
}

fn scan_start_menu_dir(
    dir: &Path,
    results: &mut Vec<DiscoveredApp>,
    seen: &mut HashSet<String>,
    depth: u32,
) {
    if depth > 4 || !dir.is_dir() {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_start_menu_dir(&path, results, seen, depth + 1);
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("lnk"))
            == Some(true)
        {
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let key = name.to_lowercase();
            if !key.is_empty() && !is_noise_entry(&key) && seen.insert(key) {
                results.push(DiscoveredApp {
                    name,
                    target: path.to_string_lossy().to_string(),
                    source: "Start Menu",
                });
            }
        }
    }
}

/// Simple fast scoring search: prefix match > word-boundary match > substring match > subsequence match.
pub fn filter_apps<'a>(apps: &'a [DiscoveredApp], query: &str) -> Vec<&'a DiscoveredApp> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return apps.iter().collect();
    }

    let mut scored: Vec<(i32, &'a DiscoveredApp)> = apps
        .iter()
        .filter_map(|app| {
            let name = app.name.to_lowercase();
            if name.starts_with(&q) {
                Some((100, app))
            } else if name.split_whitespace().any(|w| w.starts_with(&q)) {
                Some((80, app))
            } else if name.contains(&q) {
                Some((60, app))
            } else if is_subsequence(&q, &name) {
                Some((30, app))
            } else {
                None
            }
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    scored.into_iter().map(|(_, app)| app).collect()
}

fn is_subsequence(needle: &str, haystack: &str) -> bool {
    let mut hay = haystack.chars();
    for nc in needle.chars() {
        if !hay.any(|hc| hc == nc) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_filter_apps_ranking() {
        let apps = vec![
            DiscoveredApp {
                name: "Visual Studio Code".into(),
                target: "a".into(),
                source: "App",
            },
            DiscoveredApp {
                name: "CodeBlocks".into(),
                target: "b".into(),
                source: "Start Menu",
            },
            DiscoveredApp {
                name: "Discord".into(),
                target: "c".into(),
                source: "App",
            },
        ];
        let res = filter_apps(&apps, "code");
        assert_eq!(res.len(), 2);
        assert_eq!(res[0].name, "CodeBlocks"); // prefix match ranks first
        assert_eq!(res[1].name, "Visual Studio Code"); // word-start match ranks second
    }
}
