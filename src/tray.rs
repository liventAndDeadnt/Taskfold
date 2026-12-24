use crate::icon_engine::render_folder_collage;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, GetCursorPos,
    GetSystemMetrics, LoadImageW, SetForegroundWindow, TrackPopupMenu, HICON, ICONINFO, IMAGE_ICON,
    LR_DEFAULTCOLOR, MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, SM_CXSMICON,
    TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, WM_APP,
};

pub const APP_ICON_RES_ID: u16 = 1;

pub const WM_TRAY_ICON: u32 = WM_APP + 201;
const TRAY_UID: u32 = 1;

pub const CMD_TRAY_MANAGE: u32 = 4001;
pub const CMD_TRAY_NEW_FOLDER: u32 = 4002;
pub const CMD_TRAY_OPEN_SHORTCUTS: u32 = 4003;
pub const CMD_TRAY_AUTOSTART: u32 = 4004;
pub const CMD_TRAY_EXIT: u32 = 4005;
pub const CMD_TRAY_TOGGLE_THEME: u32 = 4006;
pub const CMD_TRAY_OPEN_GROUP_BASE: u32 = 4100;

pub struct TrayIcon {
    hwnd: HWND,
    hicon: HICON,
}

impl TrayIcon {
    pub fn create(hwnd: HWND) -> Option<Self> {
        let tray_sz = unsafe { GetSystemMetrics(SM_CXSMICON).max(16) as u32 };
        let hicon = create_taskfold_hicon(tray_sz)?;
        unsafe {
            let mut nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: TRAY_UID,
                uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
                uCallbackMessage: WM_TRAY_ICON,
                hIcon: hicon,
                ..Default::default()
            };

            let tip = "Taskfold";
            for (dst, src) in nid.szTip.iter_mut().zip(tip.encode_utf16()) {
                *dst = src;
            }

            if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                Some(Self { hwnd, hicon })
            } else {
                let _ = DestroyIcon(hicon);
                None
            }
        }
    }

    /// Shows native tray context menu and returns the chosen command ID (or 0 if dismissed).
    pub fn show_context_menu(
        &self,
        groups: &[crate::config::FolderGroup],
        autostart_on: bool,
        dark_mode: bool,
    ) -> u32 {
        unsafe {
            let Ok(hmenu) = CreatePopupMenu() else {
                return 0;
            };

            if !groups.is_empty() {
                for (i, g) in groups.iter().take(20).enumerate() {
                    let label = format!("Open \"{}\"", g.name);
                    let _ = AppendMenuW(
                        hmenu,
                        MF_STRING,
                        (CMD_TRAY_OPEN_GROUP_BASE as usize) + i,
                        &HSTRING::from(label),
                    );
                }
                let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
            }

            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_TRAY_MANAGE as usize,
                &HSTRING::from("Manage Folders..."),
            );
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_TRAY_NEW_FOLDER as usize,
                &HSTRING::from("New Folder..."),
            );
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_TRAY_OPEN_SHORTCUTS as usize,
                &HSTRING::from("Open Shortcuts Folder (Pin to Taskbar)"),
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
            let check_flag = if autostart_on {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING | MF_UNCHECKED
            };
            let _ = AppendMenuW(
                hmenu,
                check_flag,
                CMD_TRAY_AUTOSTART as usize,
                &HSTRING::from("Start with Windows"),
            );
            let theme_flag = if dark_mode {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING | MF_UNCHECKED
            };
            let _ = AppendMenuW(
                hmenu,
                theme_flag,
                CMD_TRAY_TOGGLE_THEME as usize,
                &HSTRING::from("Dark Mode"),
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_TRAY_EXIT as usize,
                &HSTRING::from("Exit Taskfold"),
            );

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.hwnd);

            let cmd = TrackPopupMenu(
                hmenu,
                TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(hmenu);
            cmd.0 as u32
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        unsafe {
            let nid = NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: TRAY_UID,
                ..Default::default()
            };
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            if !self.hicon.is_invalid() {
                let _ = DestroyIcon(self.hicon);
            }
        }
    }
}

/// Loads Taskfold's embedded transparent multi-resolution app logo (`assets/taskfold.ico`)
/// at the requested pixel size, falling back to a procedural icon if the resource isn't linked.
pub fn create_taskfold_hicon(size: u32) -> Option<HICON> {
    unsafe {
        if let Ok(hinst) = GetModuleHandleW(None) {
            if let Ok(handle) = LoadImageW(
                hinst,
                PCWSTR(APP_ICON_RES_ID as usize as *const u16),
                IMAGE_ICON,
                size as i32,
                size as i32,
                LR_DEFAULTCOLOR,
            ) {
                if !handle.is_invalid() {
                    return Some(HICON(handle.0));
                }
            }
        }
    }

    let master = render_folder_collage(&[], 2);
    let img = master.resize(size, size);

    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size as i32,
                biHeight: -(size as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let hbm_color: HBITMAP =
            CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        if bits.is_null() {
            let _ = DeleteObject(hbm_color);
            return None;
        }
        std::ptr::copy_nonoverlapping(img.data.as_ptr(), bits as *mut u8, img.data.len());

        let mask_bytes = vec![0u8; ((size * size) / 8).max(4) as usize];
        let hbm_mask = CreateBitmap(
            size as i32,
            size as i32,
            1,
            1,
            Some(mask_bytes.as_ptr() as _),
        );

        let ii = ICONINFO {
            fIcon: windows::Win32::Foundation::BOOL(1),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };
        let hicon = CreateIconIndirect(&ii).ok();
        let _ = DeleteObject(hbm_color);
        let _ = DeleteObject(hbm_mask);
        hicon
    }
}
