use std::path::{Path, PathBuf};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{BOOL, HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMSBT_TRANSIENTWINDOW,
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{CoTaskMemFree, IDataObject};
use windows::Win32::System::Ole::{DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
};
use windows::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::HiDpi::{
    GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::{
    BHID_DataObject, DragAcceptFiles, FOLDERID_Desktop, IShellItem, SHCreateItemFromParsingName,
    SHDoDragDrop, SHGetKnownFolderPath, ShellExecuteW, KF_FLAG_DEFAULT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, SetWindowPos, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SW_SHOWNORMAL,
};

/// Enable Per-Monitor V2 DPI awareness so text and icons stay razor sharp on 100%-250% scaling.
pub fn init_dpi_awareness() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn window_dpi_scale(hwnd: HWND) -> f32 {
    unsafe {
        let dpi = GetDpiForWindow(hwnd);
        if dpi == 0 {
            1.0
        } else {
            dpi as f32 / 96.0
        }
    }
}

/// Returns true when Windows "Apps" theme is Dark mode.
pub fn is_system_dark_mode() -> bool {
    unsafe {
        let subkey = HSTRING::from(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let value = HSTRING::from("AppsUseLightTheme");
        let mut data: u32 = 0;
        let mut size: u32 = std::mem::size_of::<u32>() as u32;
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            &subkey,
            &value,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut data as *mut u32 as *mut _),
            Some(&mut size),
        );
        if status.is_ok() {
            data == 0
        } else {
            true
        }
    }
}

/// Reads the user's real Windows 11 system accent color (R, G, B) from DWM registry.
/// Falls back to a calm, neutral Windows blue if unavailable.
pub fn system_accent_rgb() -> (u8, u8, u8) {
    unsafe {
        let subkey = HSTRING::from(r"Software\Microsoft\Windows\DWM");
        let value = HSTRING::from("AccentColor");
        let mut abgr: u32 = 0;
        let mut size: u32 = std::mem::size_of::<u32>() as u32;
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            &subkey,
            &value,
            RRF_RT_REG_DWORD,
            None,
            Some(&mut abgr as *mut u32 as *mut _),
            Some(&mut size),
        );
        if status.is_ok() && abgr != 0 {
            let r = (abgr & 0xFF) as u8;
            let g = ((abgr >> 8) & 0xFF) as u8;
            let b = ((abgr >> 16) & 0xFF) as u8;
            return (r, g, b);
        }
    }
    (0, 103, 192)
}

/// Applies native Windows 11 rounded corners, Acrylic/Mica backdrop, and Dark/Light frame theme.
/// Returns true if the native Windows 11 system backdrop attribute was accepted.
pub fn apply_win11_backdrop(hwnd: HWND, acrylic: bool, dark: bool) -> bool {
    unsafe {
        let dark_val = BOOL(if dark { 1 } else { 0 });
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark_val as *const _ as *const _,
            std::mem::size_of::<BOOL>() as u32,
        );

        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const _,
            std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );

        let backdrop: DWM_SYSTEMBACKDROP_TYPE = if acrylic {
            DWMSBT_TRANSIENTWINDOW
        } else {
            DWMSBT_MAINWINDOW
        };
        let backdrop_ok = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop as *const _ as *const _,
            std::mem::size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
        )
        .is_ok();

        // Extend frame across entire client area so D2D transparent clear lets Acrylic/Mica shine through
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

        // Force DWM to refresh titlebar and backdrop immediately on live theme switches
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );

        backdrop_ok
    }
}

pub fn get_cursor_pos() -> POINT {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        pt
    }
}

/// Computes an ergonomic screen position for the popup anchored near the cursor / taskbar,
/// clamped cleanly inside the active monitor's work area.
pub fn compute_popup_rect(anchor: POINT, width_px: i32, height_px: i32, margin_px: i32) -> RECT {
    unsafe {
        let hmon = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (work, mon) = if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            (mi.rcWork, mi.rcMonitor)
        } else {
            (
                RECT {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1040,
                },
                RECT {
                    left: 0,
                    top: 0,
                    right: 1920,
                    bottom: 1080,
                },
            )
        };

        // Determine whether cursor is in the bottom taskbar, top taskbar, left/right taskbar, or anywhere on screen.
        let mut x = anchor.x - width_px / 2;
        let mut y;

        if anchor.y >= work.bottom - 4 {
            // Taskbar at bottom (most common in Windows 11)
            y = work.bottom - height_px - margin_px;
        } else if anchor.y <= work.top + 4 && work.top > mon.top {
            // Taskbar at top
            y = work.top + margin_px;
        } else if anchor.x <= work.left + 4 && work.left > mon.left {
            // Taskbar at left
            x = work.left + margin_px;
            y = anchor.y - height_px / 2;
        } else if anchor.x >= work.right - 4 && work.right < mon.right {
            // Taskbar at right
            x = work.right - width_px - margin_px;
            y = anchor.y - height_px / 2;
        } else {
            // Triggered elsewhere (e.g., auto-hide taskbar or desktop): open cleanly above cursor if room, else below
            if anchor.y - height_px - margin_px >= work.top {
                y = anchor.y - height_px - margin_px;
            } else {
                y = anchor.y + margin_px;
            }
        }

        // Clamp strictly within work area with margin
        let min_x = work.left + margin_px;
        let max_x = (work.right - width_px - margin_px).max(min_x);
        let min_y = work.top + margin_px;
        let max_y = (work.bottom - height_px - margin_px).max(min_y);

        x = x.clamp(min_x, max_x);
        y = y.clamp(min_y, max_y);

        RECT {
            left: x,
            top: y,
            right: x + width_px,
            bottom: y + height_px,
        }
    }
}

/// Launches an executable, shortcut (.lnk), URL, folder, or `shell:AppsFolder\<AUMID>` UWP app.
pub fn launch_target(target: &str, args: &str, working_dir: &str, as_admin: bool) -> bool {
    unsafe {
        let verb = if as_admin {
            HSTRING::from("runas")
        } else {
            HSTRING::from("open")
        };

        let (file_h, params_h, dir_h) = if target.starts_with("shell:") {
            // UWP / Store apps launch cleanly via explorer.exe shell:AppsFolder\...
            (
                HSTRING::from("explorer.exe"),
                HSTRING::from(target),
                HSTRING::new(),
            )
        } else {
            let inferred_dir = if !working_dir.is_empty() {
                working_dir.to_string()
            } else {
                Path::new(target)
                    .parent()
                    .and_then(|p| p.to_str())
                    .unwrap_or("")
                    .to_string()
            };
            (
                HSTRING::from(target),
                HSTRING::from(args),
                HSTRING::from(inferred_dir),
            )
        };

        let params_ptr = if params_h.is_empty() {
            PCWSTR::null()
        } else {
            PCWSTR(params_h.as_ptr())
        };
        let dir_ptr = if dir_h.is_empty() {
            PCWSTR::null()
        } else {
            PCWSTR(dir_h.as_ptr())
        };

        let res = ShellExecuteW(
            HWND::default(),
            &verb,
            &file_h,
            params_ptr,
            dir_ptr,
            SW_SHOWNORMAL,
        );
        (res.0 as isize) > 32
    }
}

/// Opens Windows Explorer with the given file highlighted/selected.
pub fn reveal_in_explorer(path: &Path) {
    let arg = format!("/select,\"{}\"", path.display());
    unsafe {
        let _ = ShellExecuteW(
            HWND::default(),
            &HSTRING::from("open"),
            &HSTRING::from("explorer.exe"),
            &HSTRING::from(arg),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Opens a directory in Windows Explorer.
pub fn open_folder_in_explorer(path: &Path) {
    unsafe {
        let _ = ShellExecuteW(
            HWND::default(),
            &HSTRING::from("open"),
            &HSTRING::from(path.as_os_str()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

/// Starts a native Windows Shell OLE drag-and-drop operation for a `.lnk` shortcut file.
/// Allows users to drag a folder directly onto the Windows 11 Taskbar ("Pin to Taskbar")
/// or Desktop ("Copy to Desktop") with the real folder collage drag image & shell badge.
/// Returns `true` if the shortcut was dropped onto a target (not cancelled).
pub fn start_shell_file_drag(owner_hwnd: HWND, file_path: &Path) -> bool {
    unsafe {
        let path_h = HSTRING::from(file_path.as_os_str());
        let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&path_h, None) else {
            return false;
        };
        let Ok(data_obj) = item.BindToHandler::<_, IDataObject>(None, &BHID_DataObject) else {
            return false;
        };

        // Temporarily disable file drops onto our own window so dragging out doesn't show "+ Copy" over Taskfold itself
        DragAcceptFiles(owner_hwnd, false);
        let res = SHDoDragDrop(
            owner_hwnd,
            &data_obj,
            None,
            DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_LINK.0),
        );
        DragAcceptFiles(owner_hwnd, true);

        match res {
            Ok(effect) => effect != DROPEFFECT_NONE,
            Err(_) => false,
        }
    }
}

/// Hints Windows to trim unused resident pages from this process's working set while idle in background.
pub fn trim_working_set() {
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

/// Returns the current user's Desktop directory via Known Folders API.
pub fn desktop_dir() -> Option<PathBuf> {
    unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let s = raw.to_string().ok();
        CoTaskMemFree(Some(raw.0 as *const _));
        s.map(PathBuf::from)
    }
}

const RUN_REG_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE_NAME: &str = "Taskfold";

pub fn is_autostart_enabled() -> bool {
    unsafe {
        let subkey = HSTRING::from(RUN_REG_KEY);
        let value = HSTRING::from(RUN_VALUE_NAME);
        let mut size: u32 = 0;
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            &subkey,
            &value,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        );
        status.is_ok() && size > 2
    }
}

pub fn set_autostart_enabled(enable: bool) -> bool {
    unsafe {
        let subkey = HSTRING::from(RUN_REG_KEY);
        let value = HSTRING::from(RUN_VALUE_NAME);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &subkey,
            0,
            KEY_WRITE | KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }

        let ok = if enable {
            if let Ok(exe) = std::env::current_exe() {
                let cmd = format!("\"{}\" --daemon", exe.display());
                let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
                let bytes = std::slice::from_raw_parts(
                    wide.as_ptr() as *const u8,
                    wide.len() * std::mem::size_of::<u16>(),
                );
                RegSetValueExW(hkey, &value, 0, REG_SZ, Some(bytes)).is_ok()
            } else {
                false
            }
        } else {
            RegDeleteValueW(hkey, &value).is_ok()
        };

        let _ = RegCloseKey(hkey);
        ok
    }
}
