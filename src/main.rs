#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_scanner;
mod config;
mod icon_engine;
mod ipc;
mod shortcut;
mod tray;
mod ui;
mod win32_util;

use crate::app_scanner::{scan_installed_apps, DiscoveredApp};
use crate::config::{
    load_config, save_config, shortcuts_dir, AppConfig, AppEntry, FolderGroup, ThemeMode,
};
use crate::ipc::{
    acquire_single_instance, drain_commands, send_command, send_command_with_retry, start_server,
    IpcCommand, WM_TASKFOLD_IPC,
};
use crate::shortcut::{
    app_entry_from_dropped_path, cleanup_group_artifacts, rebuild_icon_and_shortcut,
    shortcut_path_for,
};
use crate::tray::{
    TrayIcon, CMD_TRAY_AUTOSTART, CMD_TRAY_EXIT, CMD_TRAY_MANAGE, CMD_TRAY_NEW_FOLDER,
    CMD_TRAY_OPEN_GROUP_BASE, CMD_TRAY_OPEN_SHORTCUTS, CMD_TRAY_TOGGLE_THEME, WM_TRAY_ICON,
};
use crate::ui::d2d::SharedD2d;
use crate::ui::manager::{browse_app_file, ManagerEvent, ManagerWindow};
use crate::ui::popup::{PopupEvent, PopupWindow};
use crate::win32_util::{
    get_cursor_pos, init_dpi_awareness, is_autostart_enabled, launch_target,
    open_folder_in_explorer, reveal_in_explorer, set_autostart_enabled, start_shell_file_drag,
    trim_working_set,
};

use std::cell::RefCell;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, PostMessageW, PostQuitMessage,
    RegisterClassW, TranslateMessage, HWND_MESSAGE, MSG, WM_APP, WM_LBUTTONDBLCLK, WM_LBUTTONUP,
    WM_RBUTTONUP, WNDCLASSW,
};

const WM_APPS_SCANNED: u32 = WM_APP + 301;

static SCANNED_APPS: OnceLock<Mutex<Option<Vec<DiscoveredApp>>>> = OnceLock::new();

struct AppController {
    cfg: AppConfig,
    _tray: Option<TrayIcon>,
    popup: PopupWindow,
    manager: ManagerWindow,
    host_hwnd: HWND,
    apps_scan_started: bool,
}

impl AppController {
    /// Lazily kicks off the background installed-apps scan only when the Manager window is opened,
    /// avoiding loading Shell/AppX DLLs when running silently as `--daemon` or opening a popup.
    fn show_manager(&mut self, select_id: Option<&str>) {
        if !self.apps_scan_started {
            self.apps_scan_started = true;
            let host_raw = self.host_hwnd.0 as isize;
            std::thread::spawn(move || {
                let apps = scan_installed_apps();
                let lock = SCANNED_APPS.get_or_init(|| Mutex::new(None));
                if let Ok(mut guard) = lock.lock() {
                    *guard = Some(apps);
                }
                unsafe {
                    let _ = PostMessageW(
                        HWND(host_raw as *mut _),
                        WM_APPS_SCANNED,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            });
        }
        let groups = self.cfg.groups.clone();
        let dark = self.cfg.theme.is_dark();
        self.manager.show(&groups, select_id, dark);
    }
}

thread_local! {
    static APP: RefCell<Option<AppController>> = const { RefCell::new(None) };
}

enum LaunchAction {
    OpenGroup(String),
    ShowManager,
    DaemonOnly,
}

fn parse_cli() -> LaunchAction {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--open" => {
                if let Some(id) = args.get(i + 1) {
                    return LaunchAction::OpenGroup(id.clone());
                }
            }
            "--daemon" => return LaunchAction::DaemonOnly,
            "--manage" => return LaunchAction::ShowManager,
            _ => {}
        }
        i += 1;
    }
    LaunchAction::ShowManager
}

fn main() {
    init_dpi_awareness();

    let action = parse_cli();

    // Fast path: if Taskfold daemon is already running, forward command over Named Pipe & exit in <5ms!
    let ipc_cmd = match &action {
        LaunchAction::OpenGroup(id) => {
            let pt = get_cursor_pos();
            Some(IpcCommand::OpenGroup {
                group_id: id.clone(),
                x: pt.x,
                y: pt.y,
            })
        }
        LaunchAction::ShowManager => Some(IpcCommand::ShowManager { group_id: None }),
        LaunchAction::DaemonOnly => None,
    };

    if let Some(ref cmd) = ipc_cmd {
        if send_command(cmd) {
            return;
        }
    }

    // Strict OS-level single-instance guard so two daemons / tray icons can NEVER spawn concurrently.
    let Some(_instance_guard) = acquire_single_instance() else {
        if let Some(ref cmd) = ipc_cmd {
            let _ = send_command_with_retry(cmd);
        }
        return;
    };

    // No daemon running yet, start the lightweight single-instance daemon.
    // OleInitialize initializes STA COM plus native OLE drag-and-drop (SHDoDragDrop to Taskbar/Desktop).
    unsafe {
        let _ = OleInitialize(None);
    }

    if let Err(err) = run_daemon(action) {
        eprintln!("Taskfold fatal error: {err}");
    }

    unsafe {
        OleUninitialize();
    }
}

fn run_daemon(initial_action: LaunchAction) -> Result<(), String> {
    let mut cfg = load_config();
    // Create a friendly starter folder on very first launch so users immediately understand the flow
    if cfg.groups.is_empty() {
        let mut starter = FolderGroup::new("Quick Apps");
        let _ = rebuild_icon_and_shortcut(&mut starter);
        cfg.groups.push(starter);
        let _ = save_config(&cfg);
    }

    let host_hwnd = create_host_window()?;
    let tray = TrayIcon::create(host_hwnd);
    let d2d = SharedD2d::new();
    let initial_dark = cfg.theme.is_dark();
    let popup = PopupWindow::create(d2d.clone(), initial_dark, popup_wnd_proc)?;
    let manager = ManagerWindow::create(d2d, initial_dark, manager_wnd_proc)?;

    APP.with(|cell| {
        *cell.borrow_mut() = Some(AppController {
            cfg,
            _tray: tray,
            popup,
            manager,
            host_hwnd,
            apps_scan_started: false,
        });
    });

    // Start Named Pipe IPC server
    start_server(host_hwnd);

    // Execute initial CLI action
    match initial_action {
        LaunchAction::OpenGroup(id) => {
            let pt = get_cursor_pos();
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    let dark = app.cfg.theme.is_dark();
                    if let Some(g) = app.cfg.groups.iter().find(|g| g.id == id).cloned() {
                        app.popup.show_group(&g, pt, dark);
                    } else {
                        app.show_manager(None);
                    }
                }
            });
        }
        LaunchAction::ShowManager => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.show_manager(None);
                }
            });
        }
        LaunchAction::DaemonOnly => {
            trim_working_set();
        }
    }

    // Standard zero-CPU-idle Win32 message loop
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // Clean drop of tray icon and windows
    APP.with(|cell| {
        *cell.borrow_mut() = None;
    });

    Ok(())
}

fn create_host_window() -> Result<HWND, String> {
    unsafe {
        let hinst = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))?;
        let cls = HSTRING::from("TaskfoldHostWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(host_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(cls.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
        CreateWindowExW(
            Default::default(),
            &cls,
            &HSTRING::from("Taskfold Host"),
            Default::default(),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            None,
            hinst,
            None,
        )
        .map_err(|e| format!("CreateWindowExW(Host): {e}"))
    }
}

unsafe extern "system" fn host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TASKFOLD_IPC => {
            for cmd in drain_commands() {
                handle_ipc_command(cmd);
            }
            LRESULT(0)
        }
        WM_APPS_SCANNED => {
            let maybe_apps = SCANNED_APPS
                .get()
                .and_then(|m| m.lock().ok())
                .and_then(|mut g| g.take());
            if let Some(apps) = maybe_apps {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.manager.set_discovered_apps(apps);
                    }
                });
            }
            LRESULT(0)
        }
        WM_TRAY_ICON => {
            let evt = (lparam.0 & 0xFFFF) as u32;
            if evt == WM_LBUTTONUP || evt == WM_LBUTTONDBLCLK {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.show_manager(None);
                    }
                });
            } else if evt == WM_RBUTTONUP {
                // Grab groups snapshot & show menu without holding RefCell borrow across TrackPopupMenu
                let cmd = {
                    let (snapshot, dark_mode) = APP.with(|cell| {
                        cell.borrow()
                            .as_ref()
                            .map(|a| (a.cfg.groups.clone(), a.cfg.theme.is_dark()))
                            .unwrap_or_else(|| (Vec::new(), true))
                    });
                    let autostart = is_autostart_enabled();
                    APP.with(|cell| {
                        cell.borrow()
                            .as_ref()
                            .and_then(|a| a._tray.as_ref())
                            .map(|t| t.show_context_menu(&snapshot, autostart, dark_mode))
                            .unwrap_or(0)
                    })
                };
                handle_tray_command(cmd);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn handle_ipc_command(cmd: IpcCommand) {
    match cmd {
        IpcCommand::OpenGroup { group_id, x, y } => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    let dark = app.cfg.theme.is_dark();
                    if let Some(g) = app.cfg.groups.iter().find(|g| g.id == group_id).cloned() {
                        app.popup.show_group(&g, POINT { x, y }, dark);
                    }
                }
            });
        }
        IpcCommand::ShowManager { group_id } => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.show_manager(group_id.as_deref());
                }
            });
        }
        IpcCommand::Quit => unsafe {
            PostQuitMessage(0);
        },
    }
}

fn handle_tray_command(cmd: u32) {
    if cmd == 0 {
        return;
    }
    if (CMD_TRAY_OPEN_GROUP_BASE..CMD_TRAY_OPEN_GROUP_BASE + 100).contains(&cmd) {
        let idx = (cmd - CMD_TRAY_OPEN_GROUP_BASE) as usize;
        let pt = get_cursor_pos();
        APP.with(|cell| {
            if let Some(app) = cell.borrow_mut().as_mut() {
                let dark = app.cfg.theme.is_dark();
                if let Some(g) = app.cfg.groups.get(idx).cloned() {
                    app.popup.show_group(&g, pt, dark);
                }
            }
        });
        return;
    }

    match cmd {
        CMD_TRAY_MANAGE => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.show_manager(None);
                }
            });
        }
        CMD_TRAY_NEW_FOLDER => {
            let new_id = create_new_folder();
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.show_manager(Some(&new_id));
                }
            });
        }
        CMD_TRAY_OPEN_SHORTCUTS => {
            open_folder_in_explorer(&shortcuts_dir());
        }
        CMD_TRAY_AUTOSTART => {
            let next = !is_autostart_enabled();
            set_autostart_enabled(next);
        }
        CMD_TRAY_TOGGLE_THEME => {
            let next_dark = APP.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|a| !a.cfg.theme.is_dark())
                    .unwrap_or(true)
            });
            set_theme_mode(next_dark);
        }
        CMD_TRAY_EXIT => unsafe {
            PostQuitMessage(0);
        },
        _ => {}
    }
}

unsafe extern "system" fn popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let (handled, evt) = APP.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut() {
            if let Some(app) = guard.as_mut() {
                if app.popup.hwnd == hwnd {
                    return app.popup.handle_message(msg, wparam, lparam);
                }
            }
        }
        (None, None)
    });

    if let Some(e) = evt {
        handle_popup_event(e);
    }

    handled.unwrap_or_else(|| DefWindowProcW(hwnd, msg, wparam, lparam))
}

unsafe extern "system" fn manager_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let (handled, evt) = APP.with(|cell| {
        if let Ok(mut guard) = cell.try_borrow_mut() {
            if let Some(app) = guard.as_mut() {
                if app.manager.hwnd == hwnd {
                    return app.manager.handle_message(msg, wparam, lparam);
                }
            }
        }
        (None, None)
    });

    if let Some(e) = evt {
        handle_manager_event(e);
    }

    handled.unwrap_or_else(|| DefWindowProcW(hwnd, msg, wparam, lparam))
}

fn handle_popup_event(evt: PopupEvent) {
    match evt {
        PopupEvent::LaunchApp {
            group_id,
            app_index,
            as_admin,
        } => {
            let entry = APP.with(|cell| {
                cell.borrow().as_ref().and_then(|a| {
                    a.cfg
                        .groups
                        .iter()
                        .find(|g| g.id == group_id)
                        .and_then(|g| g.apps.get(app_index))
                        .cloned()
                })
            });
            if let Some(e) = entry {
                launch_target(&e.target, &e.args, &e.working_dir, as_admin);
            }
        }
        PopupEvent::LaunchAll { group_id } => {
            let entries: Vec<AppEntry> = APP.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .and_then(|a| a.cfg.groups.iter().find(|g| g.id == group_id))
                    .map(|g| g.apps.clone())
                    .unwrap_or_default()
            });
            for e in entries {
                launch_target(&e.target, &e.args, &e.working_dir, false);
            }
        }
        PopupEvent::OpenManager { group_id } => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    app.show_manager(Some(&group_id));
                }
            });
        }
        PopupEvent::RevealApp {
            group_id,
            app_index,
        } => {
            let target = APP.with(|cell| {
                cell.borrow().as_ref().and_then(|a| {
                    a.cfg
                        .groups
                        .iter()
                        .find(|g| g.id == group_id)
                        .and_then(|g| g.apps.get(app_index))
                        .map(|e| e.target.clone())
                })
            });
            if let Some(t) = target {
                if !t.starts_with("shell:") {
                    reveal_in_explorer(Path::new(&t));
                }
            }
        }
        PopupEvent::RemoveApp {
            group_id,
            app_index,
        } => {
            mutate_group(&group_id, |g| {
                if app_index < g.apps.len() {
                    g.apps.remove(app_index);
                }
            });
        }
        PopupEvent::MoveApp {
            group_id,
            app_index,
            delta,
        } => {
            mutate_group(&group_id, |g| {
                let target_idx = app_index as isize + delta;
                if target_idx >= 0 && (target_idx as usize) < g.apps.len() {
                    g.apps.swap(app_index, target_idx as usize);
                }
            });
        }
        PopupEvent::DroppedFiles { group_id, paths } => {
            let own_shortcuts = shortcuts_dir();
            mutate_group(&group_id, |g| {
                for p in &paths {
                    if p.starts_with(&own_shortcuts) {
                        continue;
                    }
                    let entry = app_entry_from_dropped_path(p);
                    if !g
                        .apps
                        .iter()
                        .any(|a| a.target.eq_ignore_ascii_case(&entry.target))
                    {
                        g.apps.push(entry);
                    }
                }
            });
        }
    }
}

fn handle_manager_event(evt: ManagerEvent) {
    match evt {
        ManagerEvent::CreateGroup => {
            let new_id = create_new_folder();
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    let groups = app.cfg.groups.clone();
                    app.manager.sync_groups(&groups, Some(&new_id));
                    app.manager
                        .set_status("Folder created. Rename it above or pick apps below.");
                }
            });
        }
        ManagerEvent::RenameGroup { group_id, new_name } => {
            // Remove old .lnk filename before renaming so no stale shortcut remains
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if let Some(g) = app.cfg.groups.iter().find(|g| g.id == group_id) {
                        let _ = std::fs::remove_file(shortcut_path_for(g));
                    }
                }
            });
            mutate_group(&group_id, |g| {
                g.name = new_name;
            });
        }
        ManagerEvent::DeleteGroup { group_id } => {
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if let Some(pos) = app.cfg.groups.iter().position(|g| g.id == group_id) {
                        let removed = app.cfg.groups.remove(pos);
                        cleanup_group_artifacts(&removed);
                        let _ = save_config(&app.cfg);
                        if app.popup.group_id == group_id {
                            app.popup.hide();
                        }
                        let groups = app.cfg.groups.clone();
                        app.manager.sync_groups(&groups, None);
                        app.manager
                            .set_status(format!("Deleted folder \"{}\"", removed.name));
                    }
                }
            });
        }
        ManagerEvent::ToggleGrid { group_id } => {
            mutate_group(&group_id, |g| {
                g.icon_grid = if g.icon_grid >= 3 { 2 } else { 3 };
            });
        }
        ManagerEvent::PinGroup { group_id } => {
            let mut lnk_out = None;
            mutate_group(&group_id, |_| {});
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    if let Some(g) = app.cfg.groups.iter().find(|g| g.id == group_id) {
                        lnk_out = Some(shortcut_path_for(g));
                        app.manager.set_status(
                            "Tip: You can also drag this button or the folder icon directly onto the Taskbar or Desktop!",
                        );
                    }
                }
            });
            if let Some(lnk) = lnk_out {
                reveal_in_explorer(&lnk);
            }
        }
        ManagerEvent::DragGroupShortcut { group_id } => {
            // Ensure shortcut & icon exist and are up to date before starting OLE drag
            mutate_group(&group_id, |_| {});
            let drag_info = APP.with(|cell| {
                cell.borrow().as_ref().and_then(|app| {
                    let g = app.cfg.groups.iter().find(|g| g.id == group_id)?;
                    Some((app.manager.hwnd, shortcut_path_for(g), g.name.clone()))
                })
            });
            if let Some((owner_hwnd, lnk_path, group_name)) = drag_info {
                // Runs with APP RefCell unborrowed so the modal OLE drag loop can paint freely
                let dropped = start_shell_file_drag(owner_hwnd, &lnk_path);
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.manager.finish_external_drag();
                        if dropped {
                            app.manager.set_status(format!(
                                "Dropped \"{}\"! Your taskbar & desktop shortcut will stay synced automatically.",
                                group_name
                            ));
                        }
                    }
                });
            }
        }
        ManagerEvent::PreviewGroup { group_id } => {
            let pt = get_cursor_pos();
            APP.with(|cell| {
                if let Some(app) = cell.borrow_mut().as_mut() {
                    let dark = app.cfg.theme.is_dark();
                    if let Some(g) = app.cfg.groups.iter().find(|g| g.id == group_id).cloned() {
                        app.popup.show_group(&g, pt, dark);
                    }
                }
            });
        }
        ManagerEvent::OpenShortcutsFolder => {
            open_folder_in_explorer(&shortcuts_dir());
        }
        ManagerEvent::SetTheme { dark } => {
            set_theme_mode(dark);
        }
        ManagerEvent::AddApp {
            group_id,
            name,
            target,
        } => {
            let mut added_name = String::new();
            mutate_group(&group_id, |g| {
                if !g
                    .apps
                    .iter()
                    .any(|a| a.target.eq_ignore_ascii_case(&target))
                {
                    g.apps.push(AppEntry {
                        name: name.clone(),
                        target: target.clone(),
                        args: String::new(),
                        working_dir: String::new(),
                        custom_icon: String::new(),
                    });
                    added_name = name;
                }
            });
            if !added_name.is_empty() {
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.manager.set_status(format!(
                            "Added \"{}\" & refreshed folder icon",
                            added_name
                        ));
                    }
                });
            }
        }
        ManagerEvent::RemoveApp {
            group_id,
            app_index,
        } => {
            mutate_group(&group_id, |g| {
                if app_index < g.apps.len() {
                    g.apps.remove(app_index);
                }
            });
        }
        ManagerEvent::ReorderApp {
            group_id,
            from_index,
            to_index,
        } => {
            mutate_group(&group_id, |g| {
                if from_index < g.apps.len() && to_index < g.apps.len() && from_index != to_index {
                    let item = g.apps.remove(from_index);
                    g.apps.insert(to_index, item);
                }
            });
        }
        ManagerEvent::DroppedFiles { group_id, paths } => {
            let own_shortcuts = shortcuts_dir();
            let valid_paths: Vec<_> = paths
                .into_iter()
                .filter(|p| !p.starts_with(&own_shortcuts))
                .collect();
            let count = valid_paths.len();
            if count > 0 {
                mutate_group(&group_id, |g| {
                    for p in &valid_paths {
                        let entry = app_entry_from_dropped_path(p);
                        if !g
                            .apps
                            .iter()
                            .any(|a| a.target.eq_ignore_ascii_case(&entry.target))
                        {
                            g.apps.push(entry);
                        }
                    }
                });
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.manager
                            .set_status(format!("Added {} item(s) via drag & drop", count));
                    }
                });
            }
        }
        ManagerEvent::BrowseFiles { group_id } => {
            let owner = APP.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|a| a.manager.hwnd)
                    .unwrap_or_default()
            });
            // Modal file dialog runs with RefCell unborrowed!
            if let Some(path) = browse_app_file(owner) {
                let entry = app_entry_from_dropped_path(&path);
                let name = entry.name.clone();
                mutate_group(&group_id, |g| {
                    if !g
                        .apps
                        .iter()
                        .any(|a| a.target.eq_ignore_ascii_case(&entry.target))
                    {
                        g.apps.push(entry);
                    }
                });
                APP.with(|cell| {
                    if let Some(app) = cell.borrow_mut().as_mut() {
                        app.manager.set_status(format!("Added \"{}\"", name));
                    }
                });
            }
        }
    }
}

fn set_theme_mode(dark: bool) {
    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            app.cfg.theme = if dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            };
            let _ = save_config(&app.cfg);
            app.manager.set_dark_mode(dark);
            app.popup.set_dark_mode(dark);
        }
    });
}

fn create_new_folder() -> String {
    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            let n = app.cfg.groups.len() + 1;
            let mut g = FolderGroup::new(format!("Folder {}", n));
            let id = g.id.clone();
            let _ = rebuild_icon_and_shortcut(&mut g);
            app.cfg.groups.push(g);
            let _ = save_config(&app.cfg);
            id
        } else {
            String::new()
        }
    })
}

fn mutate_group<F: FnOnce(&mut FolderGroup)>(group_id: &str, f: F) {
    APP.with(|cell| {
        if let Some(app) = cell.borrow_mut().as_mut() {
            if let Some(g) = app.cfg.groups.iter_mut().find(|g| g.id == group_id) {
                f(g);
                let _ = rebuild_icon_and_shortcut(g);
                let updated = g.clone();
                let _ = save_config(&app.cfg);
                let groups = app.cfg.groups.clone();
                app.manager.sync_groups(&groups, Some(&updated.id));
                app.popup.refresh_group(&updated);
            }
        }
    });
}
