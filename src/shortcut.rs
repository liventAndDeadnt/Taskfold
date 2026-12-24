use crate::config::{icons_dir, shortcuts_dir, FolderGroup};
use std::fs;
use std::path::{Path, PathBuf};
use windows::core::{Interface, GUID, HSTRING, PROPVARIANT};
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, PROPERTYKEY};
use windows::Win32::UI::Shell::{
    IShellLinkW, SHChangeNotify, ShellLink, SHCNE_ASSOCCHANGED, SHCNF_IDLIST,
};

/// `PKEY_AppUserModel_ID` = {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, 5
const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3),
    pid: 5,
};

pub fn group_aumid(group_id: &str) -> String {
    format!("Taskfold.Group.{}", group_id)
}

pub fn shortcut_path_for(group: &FolderGroup) -> PathBuf {
    shortcuts_dir().join(group.shortcut_filename())
}

/// Creates or updates the `.lnk` shortcut for a folder group with a unique `AppUserModelID`
/// so Windows Taskbar treats each folder as an independent pinnable icon.
pub fn sync_group_shortcut(group: &FolderGroup, ico_path: &Path) -> Result<PathBuf, String> {
    let exe_path = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
    let lnk_path = shortcut_path_for(group);
    let args = format!("--open \"{}\"", group.id);
    let aumid = group_aumid(&group.id);

    write_shortcut(&lnk_path, &exe_path, &args, &group.name, ico_path, &aumid)?;

    // Bonus: If the user already pinned this folder to the Windows Taskbar or dragged it to the Desktop,
    // refresh those shortcut copies' icon & arguments in place so they stay up to date automatically!
    let _ = refresh_external_shortcut_copies(
        &group.id,
        &exe_path,
        &args,
        &group.name,
        ico_path,
        &aumid,
    );

    // Notify Windows Shell to refresh icon overlays/cache
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }

    Ok(lnk_path)
}

/// Ensures both the `.ico` and `.lnk` for a group exist and are up to date.
pub fn rebuild_icon_and_shortcut(group: &mut FolderGroup) -> Result<PathBuf, String> {
    let ico_path = crate::icon_engine::rebuild_group_icon(group)?;
    sync_group_shortcut(group, &ico_path)
}

/// Deletes shortcut and icon files belonging to a removed group.
pub fn cleanup_group_artifacts(group: &FolderGroup) {
    let lnk = shortcut_path_for(group);
    let _ = fs::remove_file(lnk);

    let dir = icons_dir();
    let prefix = format!("{}_v", group.id);
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if name.starts_with(&prefix) && name.ends_with(".ico") {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
}

fn write_shortcut(
    lnk_path: &Path,
    exe_path: &Path,
    args: &str,
    description: &str,
    ico_path: &Path,
    aumid: &str,
) -> Result<(), String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("CoCreateInstance(ShellLink) failed: {e}"))?;

        link.SetPath(&HSTRING::from(exe_path.as_os_str()))
            .map_err(|e| format!("SetPath failed: {e}"))?;
        link.SetArguments(&HSTRING::from(args))
            .map_err(|e| format!("SetArguments failed: {e}"))?;
        link.SetDescription(&HSTRING::from(description))
            .map_err(|e| format!("SetDescription failed: {e}"))?;
        link.SetIconLocation(&HSTRING::from(ico_path.as_os_str()), 0)
            .map_err(|e| format!("SetIconLocation failed: {e}"))?;

        if let Some(parent) = exe_path.parent() {
            let _ = link.SetWorkingDirectory(&HSTRING::from(parent.as_os_str()));
        }

        // Assign unique AppUserModelID so Windows Taskbar never merges separate Taskfold folders
        let store: IPropertyStore = link
            .cast()
            .map_err(|e| format!("cast IPropertyStore failed: {e}"))?;
        let val = PROPVARIANT::from(aumid);
        store
            .SetValue(&PKEY_APP_USER_MODEL_ID, &val)
            .map_err(|e| format!("SetValue AUMID failed: {e}"))?;
        store
            .Commit()
            .map_err(|e| format!("IPropertyStore Commit failed: {e}"))?;

        let persist: IPersistFile = link
            .cast()
            .map_err(|e| format!("cast IPersistFile failed: {e}"))?;
        persist
            .Save(&HSTRING::from(lnk_path.as_os_str()), true)
            .map_err(|e| format!("IPersistFile Save failed: {e}"))?;

        Ok(())
    }
}

/// Checks Windows' User Pinned TaskBar folder and the user's Desktop for any `.lnk`
/// targeting `--open "<group_id>"` and updates its icon location in place.
fn refresh_external_shortcut_copies(
    group_id: &str,
    exe_path: &Path,
    args: &str,
    description: &str,
    ico_path: &Path,
    aumid: &str,
) -> Result<(), String> {
    let mut dirs = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        dirs.push(
            PathBuf::from(appdata)
                .join("Microsoft")
                .join("Internet Explorer")
                .join("Quick Launch")
                .join("User Pinned")
                .join("TaskBar"),
        );
    }
    if let Some(desktop) = crate::win32_util::desktop_dir() {
        dirs.push(desktop);
    }

    let needle = format!("--open \"{}\"", group_id);
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path
                    .extension()
                    .and_then(|s| s.to_str())
                    .map(|s| s.eq_ignore_ascii_case("lnk"))
                    == Some(true)
                {
                    if let Some(existing_args) = read_shortcut_args(&path) {
                        if existing_args.contains(&needle) {
                            let _ =
                                write_shortcut(&path, exe_path, args, description, ico_path, aumid);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn read_shortcut_args(lnk_path: &Path) -> Option<String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let persist: IPersistFile = link.cast().ok()?;
        persist
            .Load(
                &HSTRING::from(lnk_path.as_os_str()),
                windows::Win32::System::Com::STGM(0),
            )
            .ok()?;
        let mut buf = [0u16; 512];
        link.GetArguments(&mut buf).ok()?;
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

/// Helper for resolving a dropped `.lnk` file's display name (keeps the `.lnk` itself as target
/// because Windows `.lnk` files often carry required arguments & icons, e.g., Electron/PWAs/Discord).
pub fn app_entry_from_dropped_path(path: &Path) -> crate::config::AppEntry {
    let target = path.to_string_lossy().to_string();
    let name = crate::config::display_name_from_path(&target);
    crate::config::AppEntry {
        name,
        target,
        args: String::new(),
        working_dir: String::new(),
        custom_icon: String::new(),
    }
}
