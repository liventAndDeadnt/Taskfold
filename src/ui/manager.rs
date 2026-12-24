use crate::app_scanner::{filter_apps, DiscoveredApp};
use crate::config::FolderGroup;
use crate::icon_engine::{extract_app_icon, render_folder_collage, BgraImage};
use crate::tray::create_taskfold_hicon;
use crate::ui::d2d::{
    draw_fluent_accent_bg, draw_fluent_button_bg, draw_fluent_input_bg, draw_fluent_tooltip,
    draw_scrollbar, draw_text, fill_rounded_rect, pt_in_rect, rect_f, rgba, stroke_rounded_rect,
    upload_bitmap, SharedD2d, Theme, UiIconCache,
};
use crate::ui::icons::UiIcon;
use crate::ui::popup::{collect_dropped_files, icon_cache_key};
use crate::win32_util::{apply_win11_backdrop, trim_working_set, window_dpi_scale};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F, D2D_SIZE_U};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1HwndRenderTarget, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_BACK,
    VK_CONTROL, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, GetClientRect, GetSystemMetrics, KillTimer, LoadCursorW, RegisterClassW,
    SendMessageW, SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, CS_HREDRAW, CS_VREDRAW,
    HWND_TOP, ICON_BIG, ICON_SMALL, IDC_ARROW, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, MINMAXINFO,
    SM_CXICON, SM_CXSCREEN, SM_CXSMICON, SM_CYSCREEN, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SW_HIDE, SW_RESTORE, SW_SHOW, WM_ACTIVATE, WM_CAPTURECHANGED, WM_CHAR,
    WM_CLOSE, WM_DROPFILES, WM_ERASEBKGND, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT, WM_SETCURSOR, WM_SETICON, WM_SIZE,
    WM_TIMER, WNDCLASSW, WS_EX_APPWINDOW, WS_OVERLAPPEDWINDOW,
};

const MANAGER_CLASS: &str = "TaskfoldManagerWindow";
const SIDEBAR_W: f32 = 240.0;
const TIMER_CARET: usize = 1;
const TIMER_TOOLTIP: usize = 2;
const CARET_BLINK_MS: u32 = 530;
const TOOLTIP_DELAY_MS: u32 = 420;
const DRAG_THRESHOLD_DIP: f32 = 6.0;

#[derive(Debug, Clone)]
pub enum ManagerEvent {
    CreateGroup,
    RenameGroup {
        group_id: String,
        new_name: String,
    },
    DeleteGroup {
        group_id: String,
    },
    ToggleGrid {
        group_id: String,
    },
    PinGroup {
        group_id: String,
    },
    DragGroupShortcut {
        group_id: String,
    },
    PreviewGroup {
        group_id: String,
    },
    OpenShortcutsFolder,
    SetTheme {
        dark: bool,
    },
    AddApp {
        group_id: String,
        name: String,
        target: String,
    },
    RemoveApp {
        group_id: String,
        app_index: usize,
    },
    ReorderApp {
        group_id: String,
        from_index: usize,
        to_index: usize,
    },
    DroppedFiles {
        group_id: String,
        paths: Vec<PathBuf>,
    },
    BrowseFiles {
        group_id: String,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FocusField {
    Search,
    Rename,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HitArea {
    None,
    NewFolderBtn,
    ThemeLightBtn,
    ThemeDarkBtn,
    OpenShortcutsBtn,
    SidebarGroup(usize),
    HeaderFolderIcon,
    RenameBox,
    PinBtn,
    PreviewBtn,
    GridToggleBtn,
    DeleteGroupBtn,
    DismissBannerBtn,
    FolderAppTile(usize),
    FolderAppRemove(usize),
    SearchBox,
    ClearSearchBtn,
    BrowseBtn,
    CatalogRow(usize),
}

enum PendingDrag {
    None,
    FolderShortcut {
        group_id: String,
        start_x: f32,
        start_y: f32,
    },
    AppReorder {
        app_index: usize,
        start_x: f32,
        start_y: f32,
    },
}

#[derive(Clone, Copy)]
struct AppDragState {
    from_index: usize,
    target_index: usize,
    cur_x: f32,
    cur_y: f32,
}

pub struct ManagerWindow {
    pub hwnd: HWND,
    d2d: SharedD2d,
    rt: Option<ID2D1HwndRenderTarget>,
    bitmap_cache: HashMap<String, ID2D1Bitmap>,
    collage_bitmaps: HashMap<String, ID2D1Bitmap>,
    ui_icons: UiIconCache,

    pub visible: bool,
    pub selected_group_id: String,
    groups: Vec<FolderGroup>,
    discovered_apps: Vec<DiscoveredApp>,
    catalog_ready: bool,

    search_query: String,
    rename_buf: String,
    focus: FocusField,
    status_banner: String,

    theme: Theme,
    backdrop_ok: bool,
    width_dip: f32,
    height_dip: f32,
    scale: f32,

    catalog_scroll: f32,
    catalog_content_h: f32,
    apps_scroll: f32,
    apps_content_h: f32,
    hover: HitArea,
    pressed: HitArea,
    tracking_mouse: bool,
    window_focused: bool,
    caret_visible: bool,
    tooltip_ready: bool,
    pending_drag: PendingDrag,
    dragging_app: Option<AppDragState>,
    apps_grid_cols: usize,

    // Cached layout rects
    r_new_btn: D2D_RECT_F,
    r_theme_light_btn: D2D_RECT_F,
    r_theme_dark_btn: D2D_RECT_F,
    r_shortcuts_btn: D2D_RECT_F,
    r_sidebar_items: Vec<D2D_RECT_F>,
    r_header_icon: D2D_RECT_F,
    r_rename_box: D2D_RECT_F,
    r_pin_btn: D2D_RECT_F,
    r_preview_btn: D2D_RECT_F,
    r_grid_btn: D2D_RECT_F,
    r_delete_btn: D2D_RECT_F,
    r_dismiss_banner_btn: D2D_RECT_F,
    r_apps_area: D2D_RECT_F,
    r_app_tiles: Vec<(usize, D2D_RECT_F)>,
    r_app_remove_btns: Vec<(usize, D2D_RECT_F)>,
    r_search_box: D2D_RECT_F,
    r_clear_search_btn: D2D_RECT_F,
    r_browse_btn: D2D_RECT_F,
    r_catalog_area: D2D_RECT_F,
    r_catalog_rows: Vec<(usize, D2D_RECT_F)>,
}

impl ManagerWindow {
    pub fn create(
        d2d: SharedD2d,
        dark: bool,
        wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    ) -> Result<Self, String> {
        unsafe {
            let hinst = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))?;
            let cls = HSTRING::from(MANAGER_CLASS);
            let big_sz = GetSystemMetrics(SM_CXICON).max(32) as u32;
            let small_sz = GetSystemMetrics(SM_CXSMICON).max(16) as u32;
            let hicon = create_taskfold_hicon(big_sz).unwrap_or_default();
            let hicon_sm = create_taskfold_hicon(small_sz).unwrap_or(hicon);
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinst.into(),
                hIcon: hicon,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);

            let sx = GetSystemMetrics(SM_CXSCREEN);
            let sy = GetSystemMetrics(SM_CYSCREEN);
            let init_w = 940i32.min((sx - 60).max(640));
            let init_h = 620i32.min((sy - 80).max(480));
            let x = ((sx - init_w) / 2).max(30);
            let y = ((sy - init_h) / 2).max(30);

            let hwnd = CreateWindowExW(
                WS_EX_APPWINDOW,
                &cls,
                &HSTRING::from("Taskfold"),
                WS_OVERLAPPEDWINDOW,
                x,
                y,
                init_w,
                init_h,
                None,
                None,
                hinst,
                None,
            )
            .map_err(|e| format!("CreateWindowExW(Manager) failed: {e}"))?;

            if !hicon.is_invalid() {
                let _ = SendMessageW(
                    hwnd,
                    WM_SETICON,
                    WPARAM(ICON_BIG as usize),
                    LPARAM(hicon.0 as isize),
                );
            }
            if !hicon_sm.is_invalid() {
                let _ = SendMessageW(
                    hwnd,
                    WM_SETICON,
                    WPARAM(ICON_SMALL as usize),
                    LPARAM(hicon_sm.0 as isize),
                );
            }

            // Scale initial window size to match monitor DPI so DIP layout has full breathing room on 125%/150%+ displays
            let scale = window_dpi_scale(hwnd);
            if scale > 1.01 {
                let scaled_w = ((940.0 * scale).round() as i32).min((sx - 60).max(640));
                let scaled_h = ((620.0 * scale).round() as i32).min((sy - 80).max(480));
                let nx = ((sx - scaled_w) / 2).max(30);
                let ny = ((sy - scaled_h) / 2).max(30);
                let _ = SetWindowPos(hwnd, None, nx, ny, scaled_w, scaled_h, SWP_NOZORDER);
            }

            DragAcceptFiles(hwnd, true);

            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let cw = (rc.right - rc.left).max(1) as u32;
            let ch = (rc.bottom - rc.top).max(1) as u32;

            Ok(Self {
                hwnd,
                d2d,
                rt: None,
                bitmap_cache: HashMap::new(),
                collage_bitmaps: HashMap::new(),
                ui_icons: UiIconCache::new(),
                visible: false,
                selected_group_id: String::new(),
                groups: Vec::new(),
                discovered_apps: Vec::new(),
                catalog_ready: false,
                search_query: String::new(),
                rename_buf: String::new(),
                focus: FocusField::Search,
                status_banner: String::new(),
                theme: Theme::for_mode(dark),
                backdrop_ok: false,
                width_dip: cw as f32 / scale,
                height_dip: ch as f32 / scale,
                scale,
                catalog_scroll: 0.0,
                catalog_content_h: 0.0,
                apps_scroll: 0.0,
                apps_content_h: 0.0,
                hover: HitArea::None,
                pressed: HitArea::None,
                tracking_mouse: false,
                window_focused: true,
                caret_visible: true,
                tooltip_ready: false,
                pending_drag: PendingDrag::None,
                dragging_app: None,
                apps_grid_cols: 1,
                r_new_btn: D2D_RECT_F::default(),
                r_theme_light_btn: D2D_RECT_F::default(),
                r_theme_dark_btn: D2D_RECT_F::default(),
                r_shortcuts_btn: D2D_RECT_F::default(),
                r_sidebar_items: Vec::new(),
                r_header_icon: D2D_RECT_F::default(),
                r_rename_box: D2D_RECT_F::default(),
                r_pin_btn: D2D_RECT_F::default(),
                r_preview_btn: D2D_RECT_F::default(),
                r_grid_btn: D2D_RECT_F::default(),
                r_delete_btn: D2D_RECT_F::default(),
                r_dismiss_banner_btn: D2D_RECT_F::default(),
                r_apps_area: D2D_RECT_F::default(),
                r_app_tiles: Vec::new(),
                r_app_remove_btns: Vec::new(),
                r_search_box: D2D_RECT_F::default(),
                r_clear_search_btn: D2D_RECT_F::default(),
                r_browse_btn: D2D_RECT_F::default(),
                r_catalog_area: D2D_RECT_F::default(),
                r_catalog_rows: Vec::new(),
            })
        }
    }

    pub fn set_discovered_apps(&mut self, apps: Vec<DiscoveredApp>) {
        self.discovered_apps = apps;
        self.catalog_ready = true;
        if self.visible {
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, false);
            }
        }
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status_banner = msg.into();
        if self.visible {
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, false);
            }
        }
    }

    pub fn sync_groups(&mut self, groups: &[FolderGroup], select_id: Option<&str>) {
        self.groups = groups.to_vec();
        self.collage_bitmaps.clear();

        if let Some(id) = select_id {
            self.selected_group_id = id.to_string();
        }
        if !self.groups.iter().any(|g| g.id == self.selected_group_id) {
            self.selected_group_id = self
                .groups
                .first()
                .map(|g| g.id.clone())
                .unwrap_or_default();
        }

        if let Some(g) = self.active_group() {
            self.rename_buf = g.name.clone();
        } else {
            self.rename_buf.clear();
        }

        if self.visible {
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, false);
            }
        }
    }

    pub fn set_dark_mode(&mut self, dark: bool) {
        self.theme = Theme::for_mode(dark);
        self.backdrop_ok = apply_win11_backdrop(self.hwnd, false, dark);
        self.ui_icons.clear();
        if self.visible {
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, true);
            }
        }
    }

    pub fn show(&mut self, groups: &[FolderGroup], select_id: Option<&str>, dark: bool) {
        self.set_dark_mode(dark);

        self.sync_groups(groups, select_id);
        self.focus = FocusField::Search;
        self.pressed = HitArea::None;
        self.pending_drag = PendingDrag::None;
        self.dragging_app = None;
        self.tooltip_ready = false;
        self.window_focused = true;
        self.caret_visible = true;
        self.visible = true;
        unsafe {
            let _ = SetTimer(self.hwnd, TIMER_CARET, CARET_BLINK_MS, None);
            let _ = ShowWindow(self.hwnd, SW_RESTORE);
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE,
            );
            let _ = SetForegroundWindow(self.hwnd);
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    pub fn hide(&mut self) {
        self.visible = false;
        self.pressed = HitArea::None;
        self.pending_drag = PendingDrag::None;
        self.dragging_app = None;
        self.tooltip_ready = false;
        self.tracking_mouse = false;
        // Release GPU render target and icon caches while hidden so background daemon stays ultra-lean
        self.rt = None;
        self.bitmap_cache.clear();
        self.bitmap_cache.shrink_to_fit();
        self.collage_bitmaps.clear();
        self.collage_bitmaps.shrink_to_fit();
        self.ui_icons.clear();
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_CARET);
            let _ = KillTimer(self.hwnd, TIMER_TOOLTIP);
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
        trim_working_set();
    }

    pub fn finish_external_drag(&mut self) {
        self.pending_drag = PendingDrag::None;
        self.pressed = HitArea::None;
        self.hover = HitArea::None;
        self.tooltip_ready = false;
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_TOOLTIP);
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn reset_caret_blink(&mut self) {
        self.caret_visible = true;
        if self.visible {
            unsafe {
                let _ = SetTimer(self.hwnd, TIMER_CARET, CARET_BLINK_MS, None);
            }
        }
    }

    fn active_group(&self) -> Option<&FolderGroup> {
        self.groups.iter().find(|g| g.id == self.selected_group_id)
    }

    fn get_or_load_icon(&mut self, key: &str, target: &str, custom: &str) -> Option<ID2D1Bitmap> {
        if let Some(bmp) = self.bitmap_cache.get(key) {
            return Some(bmp.clone());
        }
        if let Some(rt) = &self.rt {
            let img = extract_app_icon(target, custom, 64);
            if let Some(bmp) = upload_bitmap(rt, &img) {
                self.bitmap_cache.insert(key.to_string(), bmp.clone());
                return Some(bmp);
            }
        }
        None
    }

    fn get_or_build_collage(&mut self, group: &FolderGroup) -> Option<ID2D1Bitmap> {
        let key = format!("{}_v{}_{}", group.id, group.icon_rev, group.apps.len());
        if let Some(bmp) = self.collage_bitmaps.get(&key) {
            return Some(bmp.clone());
        }
        let max_n = (group.icon_grid.clamp(2, 3) * group.icon_grid.clamp(2, 3)) as usize;
        let icons: Vec<BgraImage> = group
            .apps
            .iter()
            .take(max_n)
            .map(|a| extract_app_icon(&a.target, &a.custom_icon, 64))
            .collect();
        let collage = render_folder_collage(&icons, group.icon_grid).resize(96, 96);
        if let Some(rt) = &self.rt {
            if let Some(bmp) = upload_bitmap(rt, &collage) {
                self.collage_bitmaps.insert(key, bmp.clone());
                return Some(bmp);
            }
        }
        None
    }

    pub fn paint(&mut self) {
        let Some(d2d) = self.d2d.get().cloned() else {
            return;
        };
        if self.rt.is_none() {
            let w_px = (self.width_dip * self.scale).round().max(1.0) as u32;
            let h_px = (self.height_dip * self.scale).round().max(1.0) as u32;
            self.rt = d2d.create_hwnd_target(self.hwnd, w_px, h_px).ok();
            if let Some(ref r) = self.rt {
                unsafe {
                    r.SetDpi(96.0 * self.scale, 96.0 * self.scale);
                }
            }
            self.bitmap_cache.clear();
            self.collage_bitmaps.clear();
            self.ui_icons.clear();
        }
        let Some(rt) = self.rt.clone() else {
            return;
        };

        let groups_snapshot = self.groups.clone();
        for g in &groups_snapshot {
            let _ = self.get_or_build_collage(g);
        }
        if let Some(g) = self.active_group().cloned() {
            for a in &g.apps {
                let k = icon_cache_key(a);
                let _ = self.get_or_load_icon(&k, &a.target, &a.custom_icon);
            }
        }

        let filtered_catalog: Vec<(usize, DiscoveredApp)> = {
            let refs = filter_apps(&self.discovered_apps, &self.search_query);
            refs.into_iter()
                .take(120)
                .enumerate()
                .map(|(i, a)| (i, a.clone()))
                .collect()
        };

        let row_h = 36.0f32;
        self.catalog_content_h = filtered_catalog.len() as f32 * row_h + 8.0;
        let first_vis = (self.catalog_scroll / row_h).floor().max(0.0) as usize;
        let last_vis = (first_vis + 16).min(filtered_catalog.len());
        for (_, app) in &filtered_catalog[first_vis..last_vis] {
            let k = format!("t:{}", app.target);
            let _ = self.get_or_load_icon(&k, &app.target, "");
        }

        let w = self.width_dip;
        let h = self.height_dip;

        // Reset hit-test caches
        self.r_sidebar_items.clear();
        self.r_app_tiles.clear();
        self.r_app_remove_btns.clear();
        self.r_catalog_rows.clear();
        self.r_dismiss_banner_btn = D2D_RECT_F::default();
        self.r_clear_search_btn = D2D_RECT_F::default();

        unsafe {
            rt.BeginDraw();
            // Clear to pure transparent so Windows 11 Mica material flows cleanly across the NavigationView pane.
            // If native Mica is unavailable (older OS), paint a clean solid Fluent base color.
            if self.backdrop_ok {
                rt.Clear(Some(&D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                }));
            } else {
                let fallback = if self.theme.dark {
                    rgba(32, 32, 32, 1.0)
                } else {
                    rgba(243, 243, 243, 1.0)
                };
                rt.Clear(Some(&fallback));
            }

            // ==========================================================
            // LEFT NAVIGATION PANE (Direct on Mica, WinUI 3 style)
            // ==========================================================
            draw_text(
                &rt,
                "Folders",
                &d2d.fmt_section,
                rect_f(16.0, 14.0, 110.0, 28.0),
                self.theme.text_secondary,
            );

            // Compact "+ New" Fluent button
            self.r_new_btn = rect_f(SIDEBAR_W - 84.0, 14.0, 72.0, 28.0);
            draw_fluent_button_bg(
                &rt,
                self.r_new_btn,
                &self.theme,
                self.hover == HitArea::NewFolderBtn,
                self.pressed == HitArea::NewFolderBtn,
            );
            self.ui_icons.draw(
                &rt,
                UiIcon::Plus,
                self.theme.text_primary,
                rect_f(
                    self.r_new_btn.left + 11.0,
                    self.r_new_btn.top + 7.5,
                    13.0,
                    13.0,
                ),
            );
            draw_text(
                &rt,
                "New",
                &d2d.fmt_btn,
                rect_f(self.r_new_btn.left + 22.0, self.r_new_btn.top, 44.0, 28.0),
                self.theme.text_primary,
            );

            // Sidebar items (36px height, 4px gap, 3pxx16px accent pill on selected item)
            let sidebar_list_clip = rect_f(0.0, 50.0, SIDEBAR_W, (h - 98.0 - 50.0).max(40.0));
            rt.PushAxisAlignedClip(&sidebar_list_clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            let mut sy = 52.0;
            for (idx, g) in self.groups.iter().enumerate() {
                let row_r = rect_f(10.0, sy, SIDEBAR_W - 20.0, 36.0);
                if row_r.top < sidebar_list_clip.bottom {
                    let is_sel = g.id == self.selected_group_id;
                    let is_hov = self.hover == HitArea::SidebarGroup(idx);
                    let is_prs = self.pressed == HitArea::SidebarGroup(idx);

                    if is_prs {
                        fill_rounded_rect(&rt, row_r, 5.0, self.theme.subtle_pressed);
                    } else if is_sel {
                        fill_rounded_rect(&rt, row_r, 5.0, self.theme.nav_selected);
                    } else if is_hov {
                        fill_rounded_rect(&rt, row_r, 5.0, self.theme.subtle_hover);
                    }

                    if is_sel {
                        fill_rounded_rect(
                            &rt,
                            rect_f(row_r.left, row_r.top + 10.0, 3.0, 16.0),
                            1.5,
                            self.theme.accent,
                        );
                    }

                    let ckey = format!("{}_v{}_{}", g.id, g.icon_rev, g.apps.len());
                    if let Some(bmp) = self.collage_bitmaps.get(&ckey) {
                        rt.DrawBitmap(
                            bmp,
                            Some(&rect_f(row_r.left + 12.0, row_r.top + 8.0, 20.0, 20.0)),
                            1.0,
                            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                            None,
                        );
                    }

                    draw_text(
                        &rt,
                        &g.name,
                        &d2d.fmt_body,
                        rect_f(
                            row_r.left + 40.0,
                            row_r.top,
                            (row_r.right - row_r.left - 72.0).max(40.0),
                            36.0,
                        ),
                        self.theme.text_primary,
                    );
                    draw_text(
                        &rt,
                        &format!("{}", g.apps.len()),
                        &d2d.fmt_caption_right,
                        rect_f(row_r.right - 34.0, row_r.top, 24.0, 36.0),
                        self.theme.text_tertiary,
                    );

                    let hit_r = rect_f(
                        row_r.left,
                        row_r.top,
                        row_r.right - row_r.left,
                        (sidebar_list_clip.bottom - row_r.top).clamp(0.0, 36.0),
                    );
                    self.r_sidebar_items.push(hit_r);
                }
                sy += 40.0;
            }
            rt.PopAxisAlignedClip();

            // Sidebar footer divider
            fill_rounded_rect(
                &rt,
                rect_f(14.0, h - 94.0, SIDEBAR_W - 28.0, 1.0),
                0.5,
                self.theme.divider,
            );

            // Sidebar footer: Light / Dark mode segmented switcher
            let seg_track = rect_f(10.0, h - 84.0, SIDEBAR_W - 20.0, 32.0);
            fill_rounded_rect(&rt, seg_track, 6.0, self.theme.nav_selected);
            stroke_rounded_rect(&rt, seg_track, 6.0, self.theme.control_stroke, 1.0);

            let seg_pad = 3.0;
            let seg_gap = 3.0;
            let seg_w = ((seg_track.right - seg_track.left) - seg_pad * 2.0 - seg_gap) * 0.5;
            let seg_h = (seg_track.bottom - seg_track.top) - seg_pad * 2.0;
            self.r_theme_light_btn = rect_f(
                seg_track.left + seg_pad,
                seg_track.top + seg_pad,
                seg_w,
                seg_h,
            );
            self.r_theme_dark_btn = rect_f(
                self.r_theme_light_btn.right + seg_gap,
                seg_track.top + seg_pad,
                seg_w,
                seg_h,
            );

            // Light segment
            let light_active = !self.theme.dark;
            if light_active {
                draw_fluent_button_bg(
                    &rt,
                    self.r_theme_light_btn,
                    &self.theme,
                    false,
                    self.pressed == HitArea::ThemeLightBtn,
                );
            } else if self.pressed == HitArea::ThemeLightBtn {
                fill_rounded_rect(&rt, self.r_theme_light_btn, 5.0, self.theme.subtle_pressed);
            } else if self.hover == HitArea::ThemeLightBtn {
                fill_rounded_rect(&rt, self.r_theme_light_btn, 5.0, self.theme.subtle_hover);
            }
            let light_col = if light_active || self.hover == HitArea::ThemeLightBtn {
                self.theme.text_primary
            } else {
                self.theme.text_secondary
            };
            self.ui_icons.draw(
                &rt,
                UiIcon::Sun,
                light_col,
                rect_f(
                    self.r_theme_light_btn.left + 25.0,
                    self.r_theme_light_btn.top + 6.5,
                    13.0,
                    13.0,
                ),
            );
            draw_text(
                &rt,
                "Light",
                &d2d.fmt_btn,
                rect_f(
                    self.r_theme_light_btn.left + 38.0,
                    self.r_theme_light_btn.top,
                    46.0,
                    seg_h,
                ),
                light_col,
            );

            // Dark segment
            let dark_active = self.theme.dark;
            if dark_active {
                draw_fluent_button_bg(
                    &rt,
                    self.r_theme_dark_btn,
                    &self.theme,
                    false,
                    self.pressed == HitArea::ThemeDarkBtn,
                );
            } else if self.pressed == HitArea::ThemeDarkBtn {
                fill_rounded_rect(&rt, self.r_theme_dark_btn, 5.0, self.theme.subtle_pressed);
            } else if self.hover == HitArea::ThemeDarkBtn {
                fill_rounded_rect(&rt, self.r_theme_dark_btn, 5.0, self.theme.subtle_hover);
            }
            let dark_col = if dark_active || self.hover == HitArea::ThemeDarkBtn {
                self.theme.text_primary
            } else {
                self.theme.text_secondary
            };
            self.ui_icons.draw(
                &rt,
                UiIcon::Moon,
                dark_col,
                rect_f(
                    self.r_theme_dark_btn.left + 25.0,
                    self.r_theme_dark_btn.top + 6.5,
                    13.0,
                    13.0,
                ),
            );
            draw_text(
                &rt,
                "Dark",
                &d2d.fmt_btn,
                rect_f(
                    self.r_theme_dark_btn.left + 38.0,
                    self.r_theme_dark_btn.top,
                    46.0,
                    seg_h,
                ),
                dark_col,
            );

            // Sidebar footer button: Shortcuts folder
            self.r_shortcuts_btn = rect_f(10.0, h - 44.0, SIDEBAR_W - 20.0, 34.0);
            if self.pressed == HitArea::OpenShortcutsBtn {
                fill_rounded_rect(&rt, self.r_shortcuts_btn, 5.0, self.theme.subtle_pressed);
            } else if self.hover == HitArea::OpenShortcutsBtn {
                fill_rounded_rect(&rt, self.r_shortcuts_btn, 5.0, self.theme.subtle_hover);
            }
            self.ui_icons.draw(
                &rt,
                UiIcon::Folder,
                self.theme.text_secondary,
                rect_f(
                    self.r_shortcuts_btn.left + 12.0,
                    self.r_shortcuts_btn.top + 9.5,
                    15.0,
                    15.0,
                ),
            );
            draw_text(
                &rt,
                "Shortcuts folder",
                &d2d.fmt_body,
                rect_f(
                    self.r_shortcuts_btn.left + 35.0,
                    self.r_shortcuts_btn.top,
                    self.r_shortcuts_btn.right - self.r_shortcuts_btn.left - 44.0,
                    34.0,
                ),
                self.theme.text_secondary,
            );

            // ==========================================================
            // RIGHT CONTENT LAYER (Single unified WinUI 3 content surface)
            // ==========================================================
            let layer_r = rect_f(
                SIDEBAR_W,
                8.0,
                (w - SIDEBAR_W - 8.0).max(320.0),
                (h - 16.0).max(200.0),
            );
            fill_rounded_rect(&rt, layer_r, 8.0, self.theme.layer_bg);
            stroke_rounded_rect(&rt, layer_r, 8.0, self.theme.layer_stroke, 1.0);

            let rx = layer_r.left + 20.0;
            let rw = (layer_r.right - layer_r.left - 40.0).max(280.0);

            if let Some(active) = self
                .groups
                .iter()
                .find(|g| g.id == self.selected_group_id)
                .cloned()
            {
                let top_y = layer_r.top + 18.0;

                // Collage preview icon (44x44) — draggable straight to Taskbar or Desktop!
                self.r_header_icon = rect_f(rx - 3.0, top_y - 3.0, 50.0, 50.0);
                if self.pressed == HitArea::HeaderFolderIcon {
                    fill_rounded_rect(&rt, self.r_header_icon, 8.0, self.theme.subtle_pressed);
                } else if self.hover == HitArea::HeaderFolderIcon {
                    fill_rounded_rect(&rt, self.r_header_icon, 8.0, self.theme.subtle_hover);
                    stroke_rounded_rect(
                        &rt,
                        self.r_header_icon,
                        8.0,
                        self.theme.control_stroke,
                        1.0,
                    );
                }
                let ckey = format!("{}_v{}_{}", active.id, active.icon_rev, active.apps.len());
                if let Some(bmp) = self.collage_bitmaps.get(&ckey) {
                    rt.DrawBitmap(
                        bmp,
                        Some(&rect_f(rx, top_y, 44.0, 44.0)),
                        1.0,
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        None,
                    );
                }

                // Responsive header layout:
                // Use single-row layout when there is at least 160 DIP for the folder name;
                // otherwise wrap action buttons cleanly onto a second row so "Pin to taskbar"
                // can never overlap the folder title at any window width or DPI scale.
                const TOOLBAR_W: f32 = 126.0 + 6.0 + 88.0 + 6.0 + 32.0 + 6.0 + 32.0;
                let name_x = rx + 56.0;
                let single_row_name_w = (rx + rw - TOOLBAR_W - 12.0) - name_x;
                let stacked_header = single_row_name_w < 160.0;

                let (name_w, header_bottom_y) = if stacked_header {
                    let btn_y = top_y + 52.0;
                    self.r_pin_btn = rect_f(rx, btn_y, 126.0, 32.0);
                    self.r_preview_btn = rect_f(rx + 132.0, btn_y, 88.0, 32.0);
                    self.r_grid_btn = rect_f(rx + 226.0, btn_y, 32.0, 32.0);
                    self.r_delete_btn = rect_f((rx + rw - 32.0).max(rx + 264.0), btn_y, 32.0, 32.0);
                    ((rx + rw - name_x).max(80.0), btn_y + 42.0)
                } else {
                    let btn_y = top_y + 6.0;
                    let mut bx = rx + rw;
                    // Delete icon button (subtle, turns soft red only on hover)
                    self.r_delete_btn = rect_f(bx - 32.0, btn_y, 32.0, 32.0);
                    bx -= 38.0;
                    // Grid 2x2 / 3x3 icon button
                    self.r_grid_btn = rect_f(bx - 32.0, btn_y, 32.0, 32.0);
                    bx -= 38.0;
                    // Preview button
                    self.r_preview_btn = rect_f(bx - 88.0, btn_y, 88.0, 32.0);
                    bx -= 94.0;
                    // Primary action: Pin to taskbar
                    self.r_pin_btn = rect_f(bx - 126.0, btn_y, 126.0, 32.0);
                    let nw = (self.r_pin_btn.left - 12.0 - name_x).max(0.0);
                    (nw, top_y + 56.0)
                };

                // Inline editable folder name field (strictly bounded so it never collides with toolbar buttons)
                self.r_rename_box = rect_f(name_x, top_y + 5.0, name_w, 34.0);
                if self.focus == FocusField::Rename || self.hover == HitArea::RenameBox {
                    draw_fluent_input_bg(
                        &rt,
                        self.r_rename_box,
                        &self.theme,
                        self.focus == FocusField::Rename,
                        self.hover == HitArea::RenameBox,
                    );
                }
                let rename_text_x = self.r_rename_box.left + 8.0;
                let rename_text_w = (name_w - 14.0).max(0.0);
                draw_text(
                    &rt,
                    &self.rename_buf,
                    &d2d.fmt_page_title,
                    rect_f(rename_text_x, self.r_rename_box.top, rename_text_w, 34.0),
                    self.theme.text_primary,
                );
                if self.focus == FocusField::Rename && self.window_focused && self.caret_visible {
                    let tw = d2d.measure_text_width(
                        &self.rename_buf,
                        &d2d.fmt_page_title,
                        rename_text_w,
                        34.0,
                    );
                    let cx = (rename_text_x + tw + 1.0).min(self.r_rename_box.right - 6.0);
                    fill_rounded_rect(
                        &rt,
                        rect_f(cx, self.r_rename_box.top + 6.0, 1.5, 22.0),
                        0.75,
                        self.theme.text_primary,
                    );
                }

                // Draw Pin to taskbar (Primary Fluent Accent Button)
                draw_fluent_accent_bg(
                    &rt,
                    self.r_pin_btn,
                    &self.theme,
                    self.hover == HitArea::PinBtn,
                    self.pressed == HitArea::PinBtn,
                );
                self.ui_icons.draw(
                    &rt,
                    UiIcon::Pin,
                    self.theme.accent_text,
                    rect_f(
                        self.r_pin_btn.left + 11.0,
                        self.r_pin_btn.top + 9.0,
                        14.0,
                        14.0,
                    ),
                );
                draw_text(
                    &rt,
                    "Pin to taskbar",
                    &d2d.fmt_btn,
                    rect_f(self.r_pin_btn.left + 26.0, self.r_pin_btn.top, 92.0, 32.0),
                    self.theme.accent_text,
                );

                // Draw Preview button
                draw_fluent_button_bg(
                    &rt,
                    self.r_preview_btn,
                    &self.theme,
                    self.hover == HitArea::PreviewBtn,
                    self.pressed == HitArea::PreviewBtn,
                );
                self.ui_icons.draw(
                    &rt,
                    UiIcon::Preview,
                    self.theme.text_primary,
                    rect_f(
                        self.r_preview_btn.left + 10.0,
                        self.r_preview_btn.top + 9.0,
                        14.0,
                        14.0,
                    ),
                );
                draw_text(
                    &rt,
                    "Preview",
                    &d2d.fmt_btn,
                    rect_f(
                        self.r_preview_btn.left + 24.0,
                        self.r_preview_btn.top,
                        56.0,
                        32.0,
                    ),
                    self.theme.text_primary,
                );

                // Draw Grid 2x2 / 3x3 toggle icon button
                draw_fluent_button_bg(
                    &rt,
                    self.r_grid_btn,
                    &self.theme,
                    self.hover == HitArea::GridToggleBtn,
                    self.pressed == HitArea::GridToggleBtn,
                );
                let grid_icon = if active.icon_grid >= 3 {
                    UiIcon::Grid3
                } else {
                    UiIcon::Grid2
                };
                self.ui_icons.draw(
                    &rt,
                    grid_icon,
                    self.theme.text_primary,
                    rect_f(
                        self.r_grid_btn.left + 8.5,
                        self.r_grid_btn.top + 8.5,
                        15.0,
                        15.0,
                    ),
                );

                // Draw Delete icon button (quiet at rest, soft danger on hover)
                if self.hover == HitArea::DeleteGroupBtn || self.pressed == HitArea::DeleteGroupBtn
                {
                    fill_rounded_rect(&rt, self.r_delete_btn, 5.0, self.theme.danger_hover_bg);
                }
                let del_col = if self.hover == HitArea::DeleteGroupBtn {
                    self.theme.danger_fg
                } else {
                    self.theme.text_secondary
                };
                self.ui_icons.draw(
                    &rt,
                    UiIcon::Trash,
                    del_col,
                    rect_f(
                        self.r_delete_btn.left + 8.5,
                        self.r_delete_btn.top + 8.5,
                        15.0,
                        15.0,
                    ),
                );

                // Hairline divider under header
                let mut cur_y = header_bottom_y;
                fill_rounded_rect(&rt, rect_f(rx, cur_y, rw, 1.0), 0.5, self.theme.divider);
                cur_y += 12.0;

                // Optional WinUI 3 InfoBar banner (dismissible)
                if !self.status_banner.is_empty() {
                    let bar_r = rect_f(rx, cur_y, rw, 32.0);
                    fill_rounded_rect(&rt, bar_r, 5.0, self.theme.card_bg);
                    stroke_rounded_rect(&rt, bar_r, 5.0, self.theme.card_stroke, 1.0);
                    fill_rounded_rect(
                        &rt,
                        rect_f(bar_r.left, bar_r.top + 6.0, 3.0, 20.0),
                        1.5,
                        self.theme.accent,
                    );
                    draw_text(
                        &rt,
                        &self.status_banner,
                        &d2d.fmt_caption,
                        rect_f(bar_r.left + 12.0, bar_r.top, (rw - 44.0).max(60.0), 32.0),
                        self.theme.text_primary,
                    );
                    self.r_dismiss_banner_btn =
                        rect_f(bar_r.right - 28.0, bar_r.top + 4.0, 24.0, 24.0);
                    if self.hover == HitArea::DismissBannerBtn {
                        fill_rounded_rect(
                            &rt,
                            self.r_dismiss_banner_btn,
                            4.0,
                            self.theme.subtle_hover,
                        );
                    }
                    self.ui_icons.draw(
                        &rt,
                        UiIcon::Close,
                        self.theme.text_secondary,
                        rect_f(
                            self.r_dismiss_banner_btn.left + 6.5,
                            self.r_dismiss_banner_btn.top + 6.5,
                            11.0,
                            11.0,
                        ),
                    );
                    cur_y += 42.0;
                }

                // ---- SECTION 1: Apps in folder ----
                draw_text(
                    &rt,
                    &format!("Apps in folder ({})", active.apps.len()),
                    &d2d.fmt_section,
                    rect_f(rx, cur_y, 170.0, 20.0),
                    self.theme.text_primary,
                );
                let hint = if active.apps.len() > 1 {
                    "Drag tiles to reorder • Drop .exe or .lnk to add"
                } else {
                    "Drop .exe or .lnk files to add"
                };
                draw_text(
                    &rt,
                    hint,
                    &d2d.fmt_caption_right,
                    rect_f(rx + 170.0, cur_y, (rw - 170.0).max(80.0), 20.0),
                    self.theme.text_tertiary,
                );
                cur_y += 26.0;

                let tile_w = 78.0;
                let tile_h = 88.0;
                let gap = 6.0;
                let cols = ((rw - 24.0) / (tile_w + gap)).floor().max(1.0) as usize;
                self.apps_grid_cols = cols;
                let rows = if active.apps.is_empty() {
                    0
                } else {
                    active.apps.len().div_ceil(cols)
                };
                let apps_box_h = if rows >= 2 && h >= 580.0 {
                    196.0
                } else {
                    114.0
                };
                self.r_apps_area = rect_f(rx, cur_y, rw, apps_box_h);
                fill_rounded_rect(&rt, self.r_apps_area, 6.0, self.theme.card_bg);
                stroke_rounded_rect(&rt, self.r_apps_area, 6.0, self.theme.card_stroke, 1.0);

                if active.apps.is_empty() {
                    self.apps_content_h = 0.0;
                    draw_text(
                        &rt,
                        "No apps yet. Select an app below or drop shortcuts here.",
                        &d2d.fmt_label_center,
                        self.r_apps_area,
                        self.theme.text_secondary,
                    );
                } else {
                    rt.PushAxisAlignedClip(&self.r_apps_area, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    self.apps_content_h = rows as f32 * (tile_h + gap) + 16.0;
                    let max_apps_scroll = (self.apps_content_h - apps_box_h).max(0.0);
                    self.apps_scroll = self.apps_scroll.clamp(0.0, max_apps_scroll);

                    for (i, app) in active.apps.iter().enumerate() {
                        let r = i / cols;
                        let c = i % cols;
                        let tx = rx + 10.0 + c as f32 * (tile_w + gap);
                        let ty = cur_y + 10.0 + r as f32 * (tile_h + gap) - self.apps_scroll;
                        if ty + tile_h < cur_y || ty > cur_y + apps_box_h {
                            continue;
                        }
                        let tr = rect_f(tx, ty, tile_w, tile_h);
                        let is_drag_source = self
                            .dragging_app
                            .map(|d| d.from_index == i)
                            .unwrap_or(false);
                        let tile_hovered = self.dragging_app.is_none()
                            && (self.hover == HitArea::FolderAppTile(i)
                                || self.hover == HitArea::FolderAppRemove(i));
                        if is_drag_source {
                            fill_rounded_rect(&rt, tr, 6.0, self.theme.subtle_pressed);
                            stroke_rounded_rect(&rt, tr, 6.0, self.theme.divider, 1.0);
                        } else if tile_hovered {
                            fill_rounded_rect(&rt, tr, 6.0, self.theme.subtle_hover);
                        }

                        let k = icon_cache_key(app);
                        if let Some(bmp) = self.bitmap_cache.get(&k) {
                            let opacity = if is_drag_source { 0.35 } else { 1.0 };
                            rt.DrawBitmap(
                                bmp,
                                Some(&rect_f(tx + (tile_w - 34.0) * 0.5, ty + 14.0, 34.0, 34.0)),
                                opacity,
                                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                                None,
                            );
                        }
                        draw_text(
                            &rt,
                            &app.name,
                            &d2d.fmt_label_center,
                            rect_f(tx + 4.0, ty + 54.0, tile_w - 8.0, 26.0),
                            if is_drag_source {
                                self.theme.text_tertiary
                            } else {
                                self.theme.text_primary
                            },
                        );

                        // Insertion indicator bar during drag-and-drop reorder
                        if let Some(drag) = self.dragging_app {
                            if drag.target_index == i && drag.target_index != drag.from_index {
                                let bar_x = if drag.target_index > drag.from_index {
                                    tr.right + gap * 0.5 - 1.25
                                } else {
                                    tr.left - gap * 0.5 - 1.25
                                };
                                fill_rounded_rect(
                                    &rt,
                                    rect_f(bar_x, tr.top + 8.0, 2.5, tile_h - 16.0),
                                    1.25,
                                    self.theme.accent,
                                );
                            }
                        }

                        // Quiet remove button: revealed cleanly only on tile hover (hidden while dragging)
                        let rm_r = rect_f(tx + tile_w - 22.0, ty + 3.0, 19.0, 19.0);
                        if tile_hovered {
                            let rm_hov = self.hover == HitArea::FolderAppRemove(i);
                            fill_rounded_rect(
                                &rt,
                                rm_r,
                                4.0,
                                if rm_hov {
                                    self.theme.danger_hover_bg
                                } else {
                                    self.theme.control_bg
                                },
                            );
                            self.ui_icons.draw(
                                &rt,
                                UiIcon::Close,
                                if rm_hov {
                                    self.theme.danger_fg
                                } else {
                                    self.theme.text_secondary
                                },
                                rect_f(rm_r.left + 4.5, rm_r.top + 4.5, 10.0, 10.0),
                            );
                        }
                        self.r_app_tiles.push((i, tr));
                        self.r_app_remove_btns.push((i, rm_r));
                    }
                    rt.PopAxisAlignedClip();
                    draw_scrollbar(
                        &rt,
                        self.r_apps_area,
                        self.apps_content_h,
                        self.apps_scroll,
                        &self.theme,
                    );
                }

                cur_y += apps_box_h + 16.0;

                // ---- SECTION 2: Add apps ----
                draw_text(
                    &rt,
                    "Add apps",
                    &d2d.fmt_section,
                    rect_f(rx, cur_y, 160.0, 20.0),
                    self.theme.text_primary,
                );
                cur_y += 26.0;

                // Fluent 2 Search Box + Browse button
                let browse_w = 104.0;
                self.r_search_box = rect_f(rx, cur_y, rw - browse_w - 8.0, 32.0);
                self.r_browse_btn = rect_f(rx + rw - browse_w, cur_y, browse_w, 32.0);

                draw_fluent_input_bg(
                    &rt,
                    self.r_search_box,
                    &self.theme,
                    self.focus == FocusField::Search,
                    self.hover == HitArea::SearchBox,
                );
                self.ui_icons.draw(
                    &rt,
                    UiIcon::Search,
                    self.theme.text_secondary,
                    rect_f(
                        self.r_search_box.left + 10.0,
                        self.r_search_box.top + 9.0,
                        14.0,
                        14.0,
                    ),
                );

                let search_text_x = self.r_search_box.left + 32.0;
                let search_text_w =
                    (self.r_search_box.right - self.r_search_box.left - 62.0).max(40.0);
                let search_text = if self.search_query.is_empty() {
                    "Search installed apps"
                } else {
                    self.search_query.as_str()
                };
                draw_text(
                    &rt,
                    search_text,
                    &d2d.fmt_body,
                    rect_f(search_text_x, self.r_search_box.top, search_text_w, 32.0),
                    if self.search_query.is_empty() {
                        self.theme.text_tertiary
                    } else {
                        self.theme.text_primary
                    },
                );
                // Crisp blinking text caret (shown even when search box is empty!)
                if self.focus == FocusField::Search && self.window_focused && self.caret_visible {
                    let tw = d2d.measure_text_width(
                        &self.search_query,
                        &d2d.fmt_body,
                        search_text_w,
                        32.0,
                    );
                    let caret_x = (search_text_x + tw).min(search_text_x + search_text_w);
                    fill_rounded_rect(
                        &rt,
                        rect_f(caret_x, self.r_search_box.top + 7.0, 1.5, 18.0),
                        0.75,
                        self.theme.text_primary,
                    );
                }

                if !self.search_query.is_empty() {
                    self.r_clear_search_btn = rect_f(
                        self.r_search_box.right - 26.0,
                        self.r_search_box.top + 4.0,
                        22.0,
                        22.0,
                    );
                    if self.hover == HitArea::ClearSearchBtn {
                        fill_rounded_rect(
                            &rt,
                            self.r_clear_search_btn,
                            4.0,
                            self.theme.subtle_hover,
                        );
                    }
                    self.ui_icons.draw(
                        &rt,
                        UiIcon::Close,
                        self.theme.text_secondary,
                        rect_f(
                            self.r_clear_search_btn.left + 5.5,
                            self.r_clear_search_btn.top + 5.5,
                            11.0,
                            11.0,
                        ),
                    );
                }

                // Browse button
                draw_fluent_button_bg(
                    &rt,
                    self.r_browse_btn,
                    &self.theme,
                    self.hover == HitArea::BrowseBtn,
                    self.pressed == HitArea::BrowseBtn,
                );
                draw_text(
                    &rt,
                    "Browse...",
                    &d2d.fmt_btn,
                    self.r_browse_btn,
                    self.theme.text_primary,
                );

                cur_y += 40.0;

                // Clean borderless list surface (no heavy card-in-card frame!)
                let cat_h = (layer_r.bottom - cur_y - 12.0).max(80.0);
                self.r_catalog_area = rect_f(rx, cur_y, rw, cat_h);
                fill_rounded_rect(&rt, rect_f(rx, cur_y, rw, 1.0), 0.5, self.theme.divider);

                if !self.catalog_ready {
                    draw_text(
                        &rt,
                        "Scanning installed apps...",
                        &d2d.fmt_label_center,
                        self.r_catalog_area,
                        self.theme.text_secondary,
                    );
                } else if filtered_catalog.is_empty() {
                    draw_text(
                        &rt,
                        "No apps match your search",
                        &d2d.fmt_label_center,
                        self.r_catalog_area,
                        self.theme.text_secondary,
                    );
                } else {
                    let existing_targets: HashSet<String> = active
                        .apps
                        .iter()
                        .map(|a| a.target.to_lowercase())
                        .collect();

                    rt.PushAxisAlignedClip(&self.r_catalog_area, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

                    for (row_idx, app) in &filtered_catalog {
                        let ry = cur_y + 4.0 + (*row_idx as f32) * row_h - self.catalog_scroll;
                        if ry + row_h < cur_y || ry > cur_y + cat_h {
                            continue;
                        }
                        let rr = rect_f(rx, ry, rw - 10.0, row_h - 2.0);
                        let is_hov = self.hover == HitArea::CatalogRow(*row_idx);
                        let is_prs = self.pressed == HitArea::CatalogRow(*row_idx);
                        let already = existing_targets.contains(&app.target.to_lowercase());

                        if is_prs && !already {
                            fill_rounded_rect(&rt, rr, 5.0, self.theme.subtle_pressed);
                        } else if is_hov {
                            fill_rounded_rect(&rt, rr, 5.0, self.theme.subtle_hover);
                        }

                        let k = format!("t:{}", app.target);
                        if let Some(bmp) = self.bitmap_cache.get(&k) {
                            rt.DrawBitmap(
                                bmp,
                                Some(&rect_f(rr.left + 8.0, rr.top + 7.0, 20.0, 20.0)),
                                1.0,
                                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                                None,
                            );
                        }

                        draw_text(
                            &rt,
                            &app.name,
                            &d2d.fmt_body,
                            rect_f(
                                rr.left + 36.0,
                                rr.top,
                                (rr.right - rr.left - 190.0).max(80.0),
                                rr.bottom - rr.top,
                            ),
                            self.theme.text_primary,
                        );
                        draw_text(
                            &rt,
                            app.source,
                            &d2d.fmt_caption_right,
                            rect_f(rr.right - 150.0, rr.top, 68.0, rr.bottom - rr.top),
                            self.theme.text_tertiary,
                        );

                        if already {
                            self.ui_icons.draw(
                                &rt,
                                UiIcon::Check,
                                self.theme.text_tertiary,
                                rect_f(rr.right - 66.0, rr.top + 11.0, 12.0, 12.0),
                            );
                            draw_text(
                                &rt,
                                "Added",
                                &d2d.fmt_caption,
                                rect_f(rr.right - 50.0, rr.top, 44.0, rr.bottom - rr.top),
                                self.theme.text_tertiary,
                            );
                        } else {
                            let pill = rect_f(rr.right - 64.0, rr.top + 5.0, 56.0, 24.0);
                            if is_hov {
                                draw_fluent_accent_bg(&rt, pill, &self.theme, false, is_prs);
                            } else {
                                draw_fluent_button_bg(&rt, pill, &self.theme, false, false);
                            }
                            draw_text(
                                &rt,
                                "Add",
                                &d2d.fmt_label_center,
                                pill,
                                if is_hov {
                                    self.theme.accent_text
                                } else {
                                    self.theme.text_primary
                                },
                            );
                        }

                        self.r_catalog_rows.push((*row_idx, rr));
                    }

                    rt.PopAxisAlignedClip();
                    draw_scrollbar(
                        &rt,
                        self.r_catalog_area,
                        self.catalog_content_h,
                        self.catalog_scroll,
                        &self.theme,
                    );
                }
            } else {
                draw_text(
                    &rt,
                    "Click New on the left to create your first taskbar folder.",
                    &d2d.fmt_label_center,
                    layer_r,
                    self.theme.text_secondary,
                );
            }

            // Floating tile ghost when drag-reordering an app inside "Apps in folder"
            if let Some(drag) = self.dragging_app {
                if let Some(active) = self.active_group() {
                    if let Some(app) = active.apps.get(drag.from_index) {
                        let gw = 78.0;
                        let gh = 88.0;
                        let gx = drag.cur_x - gw * 0.5;
                        let gy = drag.cur_y - gh * 0.5;
                        let gr = rect_f(gx, gy, gw, gh);
                        fill_rounded_rect(
                            &rt,
                            rect_f(gx + 1.0, gy + 4.0, gw, gh),
                            7.0,
                            rgba(0, 0, 0, if self.theme.dark { 0.36 } else { 0.16 }),
                        );
                        let ghost_bg = if self.theme.dark {
                            rgba(48, 48, 48, 0.94)
                        } else {
                            rgba(255, 255, 255, 0.96)
                        };
                        fill_rounded_rect(&rt, gr, 6.0, ghost_bg);
                        stroke_rounded_rect(&rt, gr, 6.0, self.theme.accent, 1.25);

                        let k = icon_cache_key(app);
                        if let Some(bmp) = self.bitmap_cache.get(&k) {
                            rt.DrawBitmap(
                                bmp,
                                Some(&rect_f(gx + (gw - 34.0) * 0.5, gy + 14.0, 34.0, 34.0)),
                                1.0,
                                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                                None,
                            );
                        }
                        draw_text(
                            &rt,
                            &app.name,
                            &d2d.fmt_label_center,
                            rect_f(gx + 4.0, gy + 54.0, gw - 8.0, 26.0),
                            self.theme.text_primary,
                        );
                    }
                }
            }

            // Fluent 2 hover tooltip on buttons & interactive controls
            if self.tooltip_ready && self.dragging_app.is_none() && self.pressed == HitArea::None {
                if let Some((tip_text, anchor)) = self.tooltip_for_hit(self.hover) {
                    draw_fluent_tooltip(&rt, &d2d, &self.theme, &tip_text, anchor, w, h);
                }
            }

            if rt.EndDraw(None, None).is_err() {
                self.rt = None;
                self.bitmap_cache.clear();
                self.collage_bitmaps.clear();
                self.ui_icons.clear();
            }
        }
    }

    pub fn handle_message(
        &mut self,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> (Option<LRESULT>, Option<ManagerEvent>) {
        match msg {
            WM_CLOSE => {
                self.hide();
                (Some(LRESULT(0)), None)
            }
            WM_ACTIVATE => {
                let active_state = (wparam.0 & 0xFFFF) as u32;
                self.window_focused = active_state != 0;
                if self.window_focused {
                    self.reset_caret_blink();
                } else {
                    self.tooltip_ready = false;
                    unsafe {
                        let _ = KillTimer(self.hwnd, TIMER_TOOLTIP);
                    }
                }
                unsafe {
                    let _ = InvalidateRect(self.hwnd, None, false);
                }
                (Some(LRESULT(0)), None)
            }
            WM_TIMER => {
                match wparam.0 {
                    TIMER_CARET => {
                        if self.visible && self.window_focused {
                            self.caret_visible = !self.caret_visible;
                            unsafe {
                                let _ = InvalidateRect(self.hwnd, None, false);
                            }
                        }
                    }
                    TIMER_TOOLTIP => {
                        unsafe {
                            let _ = KillTimer(self.hwnd, TIMER_TOOLTIP);
                        }
                        if self.dragging_app.is_none()
                            && self.pressed == HitArea::None
                            && self.tooltip_for_hit(self.hover).is_some()
                        {
                            self.tooltip_ready = true;
                            unsafe {
                                let _ = InvalidateRect(self.hwnd, None, false);
                            }
                        }
                    }
                    _ => {}
                }
                (Some(LRESULT(0)), None)
            }
            WM_CAPTURECHANGED => {
                if self.dragging_app.take().is_some() {
                    unsafe {
                        let _ = InvalidateRect(self.hwnd, None, false);
                    }
                }
                self.pending_drag = PendingDrag::None;
                (Some(LRESULT(0)), None)
            }
            WM_GETMINMAXINFO => {
                unsafe {
                    let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                    mmi.ptMinTrackSize.x = (620.0 * self.scale).round() as i32;
                    mmi.ptMinTrackSize.y = (480.0 * self.scale).round() as i32;
                }
                (Some(LRESULT(0)), None)
            }
            WM_ERASEBKGND => (Some(LRESULT(1)), None),
            WM_SIZE => {
                let cw = (lparam.0 & 0xFFFF) as u32;
                let ch = ((lparam.0 >> 16) & 0xFFFF) as u32;
                if cw > 0 && ch > 0 {
                    self.scale = window_dpi_scale(self.hwnd);
                    self.width_dip = cw as f32 / self.scale;
                    self.height_dip = ch as f32 / self.scale;
                    if let Some(rt) = &self.rt {
                        unsafe {
                            let _ = rt.Resize(&D2D_SIZE_U {
                                width: cw,
                                height: ch,
                            });
                            rt.SetDpi(96.0 * self.scale, 96.0 * self.scale);
                        }
                    }
                    unsafe {
                        let _ = InvalidateRect(self.hwnd, None, false);
                    }
                }
                (Some(LRESULT(0)), None)
            }
            WM_PAINT => {
                unsafe {
                    let mut ps = PAINTSTRUCT::default();
                    let _ = BeginPaint(self.hwnd, &mut ps);
                    self.paint();
                    let _ = EndPaint(self.hwnd, &ps);
                }
                (Some(LRESULT(0)), None)
            }
            WM_MOUSEMOVE => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32 / self.scale;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / self.scale;

                if !self.tracking_mouse {
                    unsafe {
                        let mut tme = TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: self.hwnd,
                            dwHoverTime: 0,
                        };
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    self.tracking_mouse = true;
                }

                // Active app-tile reorder drag
                if self.dragging_app.is_some() {
                    let target = self.compute_app_drop_index(x, y);
                    if let Some(ref mut drag) = self.dragging_app {
                        drag.cur_x = x;
                        drag.cur_y = y;
                        drag.target_index = target;
                    }
                    unsafe {
                        let _ = InvalidateRect(self.hwnd, None, false);
                    }
                    return (Some(LRESULT(0)), None);
                }

                // Check pending drag thresholds (folder -> Taskbar/Desktop, or app tile -> reorder)
                let lbutton_down = (wparam.0 & 0x0001) != 0;
                if !lbutton_down {
                    self.pending_drag = PendingDrag::None;
                } else {
                    let triggered_folder = match &self.pending_drag {
                        PendingDrag::FolderShortcut {
                            group_id,
                            start_x,
                            start_y,
                        } if (x - *start_x).hypot(y - *start_y) >= DRAG_THRESHOLD_DIP => {
                            Some(group_id.clone())
                        }
                        _ => None,
                    };
                    if let Some(group_id) = triggered_folder {
                        self.pending_drag = PendingDrag::None;
                        self.pressed = HitArea::None;
                        self.tooltip_ready = false;
                        unsafe {
                            let _ = KillTimer(self.hwnd, TIMER_TOOLTIP);
                        }
                        return (
                            Some(LRESULT(0)),
                            Some(ManagerEvent::DragGroupShortcut { group_id }),
                        );
                    }

                    let triggered_app = match self.pending_drag {
                        PendingDrag::AppReorder {
                            app_index,
                            start_x,
                            start_y,
                        } if (x - start_x).hypot(y - start_y) >= DRAG_THRESHOLD_DIP => {
                            Some(app_index)
                        }
                        _ => None,
                    };
                    if let Some(app_index) = triggered_app {
                        self.pending_drag = PendingDrag::None;
                        self.pressed = HitArea::None;
                        self.tooltip_ready = false;
                        let target = self.compute_app_drop_index(x, y);
                        self.dragging_app = Some(AppDragState {
                            from_index: app_index,
                            target_index: target,
                            cur_x: x,
                            cur_y: y,
                        });
                        unsafe {
                            let _ = KillTimer(self.hwnd, TIMER_TOOLTIP);
                            SetCapture(self.hwnd);
                            let _ = InvalidateRect(self.hwnd, None, false);
                        }
                        return (Some(LRESULT(0)), None);
                    }
                }

                let next = self.hit_test(x, y);
                if next != self.hover {
                    self.hover = next;
                    self.tooltip_ready = false;
                    unsafe {
                        let _ = KillTimer(self.hwnd, TIMER_TOOLTIP);
                        if self.tooltip_for_hit(next).is_some() && self.pressed == HitArea::None {
                            let _ = SetTimer(self.hwnd, TIMER_TOOLTIP, TOOLTIP_DELAY_MS, None);
                        }
                        let _ = InvalidateRect(self.hwnd, None, false);
                    }
                }
                (Some(LRESULT(0)), None)
            }
            WM_MOUSELEAVE => {
                self.tracking_mouse = false;
                if self.dragging_app.is_none()
                    && (self.hover != HitArea::None || self.tooltip_ready)
                {
                    self.hover = HitArea::None;
                    self.tooltip_ready = false;
                    unsafe {
                        let _ = KillTimer(self.hwnd, TIMER_TOOLTIP);
                        let _ = InvalidateRect(self.hwnd, None, false);
                    }
                }
                (Some(LRESULT(0)), None)
            }
            WM_SETCURSOR => {
                if (lparam.0 & 0xFFFF) == 1 {
                    let cur = if self.dragging_app.is_some() {
                        IDC_SIZEALL
                    } else {
                        match self.hover {
                            HitArea::None => IDC_ARROW,
                            HitArea::SearchBox | HitArea::RenameBox => IDC_IBEAM,
                            HitArea::FolderAppTile(_) => IDC_SIZEALL,
                            _ => IDC_HAND,
                        }
                    };
                    unsafe {
                        if let Ok(h) = LoadCursorW(None, cur) {
                            windows::Win32::UI::WindowsAndMessaging::SetCursor(h);
                        }
                    }
                    return (Some(LRESULT(1)), None);
                }
                (None, None)
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
                let mut pt = windows::Win32::Foundation::POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                unsafe {
                    let _ = windows::Win32::Graphics::Gdi::ScreenToClient(self.hwnd, &mut pt);
                }
                let cx = pt.x as f32 / self.scale;
                let cy = pt.y as f32 / self.scale;

                if pt_in_rect(cx, cy, self.r_apps_area) {
                    let max_s = (self.apps_content_h
                        - (self.r_apps_area.bottom - self.r_apps_area.top))
                        .max(0.0);
                    self.apps_scroll = (self.apps_scroll - delta * 42.0).clamp(0.0, max_s);
                } else {
                    let max_s = (self.catalog_content_h
                        - (self.r_catalog_area.bottom - self.r_catalog_area.top))
                        .max(0.0);
                    self.catalog_scroll = (self.catalog_scroll - delta * 54.0).clamp(0.0, max_s);
                }
                unsafe {
                    let _ = InvalidateRect(self.hwnd, None, false);
                }
                (Some(LRESULT(0)), None)
            }
            WM_LBUTTONDOWN => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32 / self.scale;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / self.scale;
                let area = self.hit_test(x, y);
                self.pressed = area;
                self.tooltip_ready = false;
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_TOOLTIP);
                }

                self.pending_drag = match area {
                    HitArea::SidebarGroup(idx) => {
                        if let Some(g) = self.groups.get(idx) {
                            PendingDrag::FolderShortcut {
                                group_id: g.id.clone(),
                                start_x: x,
                                start_y: y,
                            }
                        } else {
                            PendingDrag::None
                        }
                    }
                    HitArea::HeaderFolderIcon | HitArea::PinBtn
                        if !self.selected_group_id.is_empty() =>
                    {
                        PendingDrag::FolderShortcut {
                            group_id: self.selected_group_id.clone(),
                            start_x: x,
                            start_y: y,
                        }
                    }
                    HitArea::FolderAppTile(app_idx)
                        if self
                            .active_group()
                            .map(|g| g.apps.len() > 1)
                            .unwrap_or(false) =>
                    {
                        PendingDrag::AppReorder {
                            app_index: app_idx,
                            start_x: x,
                            start_y: y,
                        }
                    }
                    _ => PendingDrag::None,
                };

                unsafe {
                    let _ = InvalidateRect(self.hwnd, None, false);
                }
                (Some(LRESULT(0)), None)
            }
            WM_LBUTTONUP => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32 / self.scale;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / self.scale;
                self.pending_drag = PendingDrag::None;
                self.pressed = HitArea::None;

                // Complete active app reorder drag
                if let Some(drag) = self.dragging_app.take() {
                    unsafe {
                        let _ = ReleaseCapture();
                        let _ = InvalidateRect(self.hwnd, None, false);
                    }
                    let evt = if drag.from_index != drag.target_index
                        && !self.selected_group_id.is_empty()
                    {
                        Some(ManagerEvent::ReorderApp {
                            group_id: self.selected_group_id.clone(),
                            from_index: drag.from_index,
                            to_index: drag.target_index,
                        })
                    } else {
                        None
                    };
                    return (Some(LRESULT(0)), evt);
                }

                let area = self.hit_test(x, y);

                let mut evt = None;
                if self.focus == FocusField::Rename && area != HitArea::RenameBox {
                    evt = self.commit_rename_if_changed();
                }

                match area {
                    HitArea::NewFolderBtn => {
                        self.focus = FocusField::Rename;
                        self.reset_caret_blink();
                        evt = Some(ManagerEvent::CreateGroup);
                    }
                    HitArea::ThemeLightBtn => {
                        evt = Some(ManagerEvent::SetTheme { dark: false });
                    }
                    HitArea::ThemeDarkBtn => {
                        evt = Some(ManagerEvent::SetTheme { dark: true });
                    }
                    HitArea::OpenShortcutsBtn => {
                        evt = Some(ManagerEvent::OpenShortcutsFolder);
                    }
                    HitArea::SidebarGroup(idx) => {
                        if let Some(g) = self.groups.get(idx) {
                            self.selected_group_id = g.id.clone();
                            self.rename_buf = g.name.clone();
                            self.apps_scroll = 0.0;
                            self.status_banner.clear();
                            self.focus = FocusField::Search;
                            self.reset_caret_blink();
                        }
                    }
                    HitArea::HeaderFolderIcon => {
                        self.status_banner =
                            "Drag this folder icon (or any folder on the left) directly onto the Taskbar or Desktop!"
                                .to_string();
                    }
                    HitArea::RenameBox => {
                        self.focus = FocusField::Rename;
                        self.reset_caret_blink();
                    }
                    HitArea::SearchBox => {
                        self.focus = FocusField::Search;
                        self.reset_caret_blink();
                    }
                    HitArea::ClearSearchBtn => {
                        self.search_query.clear();
                        self.catalog_scroll = 0.0;
                        self.focus = FocusField::Search;
                        self.reset_caret_blink();
                    }
                    HitArea::DismissBannerBtn => {
                        self.status_banner.clear();
                    }
                    HitArea::PinBtn if !self.selected_group_id.is_empty() => {
                        evt = Some(ManagerEvent::PinGroup {
                            group_id: self.selected_group_id.clone(),
                        });
                    }
                    HitArea::PreviewBtn if !self.selected_group_id.is_empty() => {
                        evt = Some(ManagerEvent::PreviewGroup {
                            group_id: self.selected_group_id.clone(),
                        });
                    }
                    HitArea::GridToggleBtn if !self.selected_group_id.is_empty() => {
                        evt = Some(ManagerEvent::ToggleGrid {
                            group_id: self.selected_group_id.clone(),
                        });
                    }
                    HitArea::DeleteGroupBtn if !self.selected_group_id.is_empty() => {
                        evt = Some(ManagerEvent::DeleteGroup {
                            group_id: self.selected_group_id.clone(),
                        });
                    }
                    HitArea::FolderAppRemove(app_idx) if !self.selected_group_id.is_empty() => {
                        evt = Some(ManagerEvent::RemoveApp {
                            group_id: self.selected_group_id.clone(),
                            app_index: app_idx,
                        });
                    }
                    HitArea::BrowseBtn if !self.selected_group_id.is_empty() => {
                        evt = Some(ManagerEvent::BrowseFiles {
                            group_id: self.selected_group_id.clone(),
                        });
                    }
                    HitArea::CatalogRow(row_idx) if !self.selected_group_id.is_empty() => {
                        let filtered = filter_apps(&self.discovered_apps, &self.search_query);
                        if let Some(app) = filtered.get(row_idx) {
                            evt = Some(ManagerEvent::AddApp {
                                group_id: self.selected_group_id.clone(),
                                name: app.name.clone(),
                                target: app.target.clone(),
                            });
                        }
                    }
                    _ => {}
                }

                unsafe {
                    let _ = InvalidateRect(self.hwnd, None, false);
                }
                (Some(LRESULT(0)), evt)
            }
            WM_KEYDOWN => {
                let vk = wparam.0 as u16;
                let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
                let mut evt = None;

                if ctrl && vk == b'F' as u16 {
                    self.focus = FocusField::Search;
                    self.reset_caret_blink();
                } else if vk == VK_BACK.0 {
                    match self.focus {
                        FocusField::Search => {
                            self.search_query.pop();
                            self.catalog_scroll = 0.0;
                        }
                        FocusField::Rename => {
                            self.rename_buf.pop();
                        }
                    }
                    self.reset_caret_blink();
                } else if vk == VK_RETURN.0 {
                    if self.focus == FocusField::Rename {
                        evt = self.commit_rename_if_changed();
                        self.focus = FocusField::Search;
                        self.reset_caret_blink();
                    }
                } else if vk == VK_ESCAPE.0 {
                    if self.dragging_app.take().is_some() {
                        unsafe {
                            let _ = ReleaseCapture();
                        }
                    } else if self.focus == FocusField::Rename {
                        if let Some(g) = self.active_group() {
                            self.rename_buf = g.name.clone();
                        }
                        self.focus = FocusField::Search;
                        self.reset_caret_blink();
                    } else if !self.search_query.is_empty() {
                        self.search_query.clear();
                        self.catalog_scroll = 0.0;
                        self.reset_caret_blink();
                    }
                }

                unsafe {
                    let _ = InvalidateRect(self.hwnd, None, false);
                }
                (Some(LRESULT(0)), evt)
            }
            WM_CHAR => {
                if let Some(ch) = char::from_u32(wparam.0 as u32) {
                    if !ch.is_control() {
                        match self.focus {
                            FocusField::Search => {
                                self.search_query.push(ch);
                                self.catalog_scroll = 0.0;
                            }
                            FocusField::Rename => {
                                if self.rename_buf.len() < 40 {
                                    self.rename_buf.push(ch);
                                }
                            }
                        }
                        self.reset_caret_blink();
                        unsafe {
                            let _ = InvalidateRect(self.hwnd, None, false);
                        }
                    }
                }
                (Some(LRESULT(0)), None)
            }
            WM_DROPFILES => {
                let hdrop = HDROP(wparam.0 as *mut _);
                let paths = collect_dropped_files(hdrop);
                if !paths.is_empty() && !self.selected_group_id.is_empty() {
                    return (
                        Some(LRESULT(0)),
                        Some(ManagerEvent::DroppedFiles {
                            group_id: self.selected_group_id.clone(),
                            paths,
                        }),
                    );
                }
                (Some(LRESULT(0)), None)
            }
            _ => (None, None),
        }
    }

    fn commit_rename_if_changed(&self) -> Option<ManagerEvent> {
        let trimmed = self.rename_buf.trim();
        if trimmed.is_empty() || self.selected_group_id.is_empty() {
            return None;
        }
        if let Some(g) = self.active_group() {
            if g.name != trimmed {
                return Some(ManagerEvent::RenameGroup {
                    group_id: self.selected_group_id.clone(),
                    new_name: trimmed.to_string(),
                });
            }
        }
        None
    }

    fn hit_test(&self, x: f32, y: f32) -> HitArea {
        if pt_in_rect(x, y, self.r_new_btn) {
            return HitArea::NewFolderBtn;
        }
        if pt_in_rect(x, y, self.r_theme_light_btn) {
            return HitArea::ThemeLightBtn;
        }
        if pt_in_rect(x, y, self.r_theme_dark_btn) {
            return HitArea::ThemeDarkBtn;
        }
        if pt_in_rect(x, y, self.r_shortcuts_btn) {
            return HitArea::OpenShortcutsBtn;
        }
        for (i, &r) in self.r_sidebar_items.iter().enumerate() {
            if pt_in_rect(x, y, r) {
                return HitArea::SidebarGroup(i);
            }
        }
        if !self.selected_group_id.is_empty() && pt_in_rect(x, y, self.r_header_icon) {
            return HitArea::HeaderFolderIcon;
        }
        if pt_in_rect(x, y, self.r_rename_box) {
            return HitArea::RenameBox;
        }
        if pt_in_rect(x, y, self.r_pin_btn) {
            return HitArea::PinBtn;
        }
        if pt_in_rect(x, y, self.r_preview_btn) {
            return HitArea::PreviewBtn;
        }
        if pt_in_rect(x, y, self.r_grid_btn) {
            return HitArea::GridToggleBtn;
        }
        if pt_in_rect(x, y, self.r_delete_btn) {
            return HitArea::DeleteGroupBtn;
        }
        if !self.status_banner.is_empty() && pt_in_rect(x, y, self.r_dismiss_banner_btn) {
            return HitArea::DismissBannerBtn;
        }
        for &(app_idx, r) in &self.r_app_remove_btns {
            if pt_in_rect(x, y, r) {
                return HitArea::FolderAppRemove(app_idx);
            }
        }
        for &(app_idx, r) in &self.r_app_tiles {
            if pt_in_rect(x, y, r) {
                return HitArea::FolderAppTile(app_idx);
            }
        }
        if !self.search_query.is_empty() && pt_in_rect(x, y, self.r_clear_search_btn) {
            return HitArea::ClearSearchBtn;
        }
        if pt_in_rect(x, y, self.r_search_box) {
            return HitArea::SearchBox;
        }
        if pt_in_rect(x, y, self.r_browse_btn) {
            return HitArea::BrowseBtn;
        }
        for &(row_idx, r) in &self.r_catalog_rows {
            if pt_in_rect(x, y, r) {
                return HitArea::CatalogRow(row_idx);
            }
        }
        HitArea::None
    }

    fn compute_app_drop_index(&self, x: f32, y: f32) -> usize {
        let count = self.active_group().map(|g| g.apps.len()).unwrap_or(0);
        if count <= 1 {
            return 0;
        }
        let tile_w = 78.0;
        let tile_h = 88.0;
        let gap = 6.0;
        let cols = self.apps_grid_cols.max(1);
        let rel_x = x - (self.r_apps_area.left + 10.0);
        let rel_y = (y - (self.r_apps_area.top + 10.0)) + self.apps_scroll;
        let row = (rel_y / (tile_h + gap)).floor().max(0.0) as usize;
        let col = (rel_x / (tile_w + gap))
            .floor()
            .clamp(0.0, (cols - 1) as f32) as usize;
        (row * cols + col).min(count - 1)
    }

    fn tooltip_for_hit(&self, area: HitArea) -> Option<(String, D2D_RECT_F)> {
        match area {
            HitArea::NewFolderBtn => Some(("Create a new folder".into(), self.r_new_btn)),
            HitArea::ThemeLightBtn => Some(("Switch to Light mode".into(), self.r_theme_light_btn)),
            HitArea::ThemeDarkBtn => Some(("Switch to Dark mode".into(), self.r_theme_dark_btn)),
            HitArea::OpenShortcutsBtn => Some((
                "Open folder containing .lnk shortcuts".into(),
                self.r_shortcuts_btn,
            )),
            HitArea::SidebarGroup(idx) => self.r_sidebar_items.get(idx).map(|&r| {
                (
                    "Click to select • Drag to Taskbar or Desktop to pin".into(),
                    r,
                )
            }),
            HitArea::HeaderFolderIcon => Some((
                "Drag to Taskbar or Desktop to pin".into(),
                self.r_header_icon,
            )),
            HitArea::RenameBox => Some(("Click to rename folder".into(), self.r_rename_box)),
            HitArea::PinBtn => Some((
                "Drag to Taskbar or Desktop, or click to reveal shortcut".into(),
                self.r_pin_btn,
            )),
            HitArea::PreviewBtn => Some(("Preview folder popup".into(), self.r_preview_btn)),
            HitArea::GridToggleBtn => {
                let grid = self.active_group().map(|g| g.icon_grid).unwrap_or(2);
                let msg = if grid >= 3 {
                    "Switch icon collage to 2×2 (currently 3×3)"
                } else {
                    "Switch icon collage to 3×3 (currently 2×2)"
                };
                Some((msg.into(), self.r_grid_btn))
            }
            HitArea::DeleteGroupBtn => Some(("Delete folder".into(), self.r_delete_btn)),
            HitArea::DismissBannerBtn => {
                Some(("Dismiss message".into(), self.r_dismiss_banner_btn))
            }
            HitArea::FolderAppRemove(app_idx) => self
                .r_app_remove_btns
                .iter()
                .find(|&&(i, _)| i == app_idx)
                .map(|&(_, r)| ("Remove from folder".into(), r)),
            HitArea::FolderAppTile(app_idx) => {
                let name = self
                    .active_group()
                    .and_then(|g| g.apps.get(app_idx))
                    .map(|a| a.name.as_str())
                    .unwrap_or("App");
                let can_reorder = self
                    .active_group()
                    .map(|g| g.apps.len() > 1)
                    .unwrap_or(false);
                let label = if can_reorder {
                    format!("{} — Drag to reorder", name)
                } else {
                    name.to_string()
                };
                self.r_app_tiles
                    .iter()
                    .find(|&&(i, _)| i == app_idx)
                    .map(|&(_, r)| (label, r))
            }
            HitArea::ClearSearchBtn => Some(("Clear search".into(), self.r_clear_search_btn)),
            HitArea::BrowseBtn => Some((
                "Browse for .exe, .lnk, or file to add".into(),
                self.r_browse_btn,
            )),
            _ => None,
        }
    }
}

/// Opens a native Windows File Open dialog to pick `.exe`, `.lnk`, `.url`, or any file.
pub fn browse_app_file(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let mut buf = vec![0u16; 1024];
        let filter: Vec<u16> = "Apps & Shortcuts (*.exe;*.lnk;*.url;*.bat)\0*.exe;*.lnk;*.url;*.bat\0All Files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
        let title = HSTRING::from("Select App or Shortcut");

        let mut ofn = OPENFILENAMEW {
            lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: owner,
            lpstrFilter: PCWSTR(filter.as_ptr()),
            lpstrFile: PWSTR(buf.as_mut_ptr()),
            nMaxFile: buf.len() as u32,
            lpstrTitle: PCWSTR(title.as_ptr()),
            Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
            ..Default::default()
        };

        if GetOpenFileNameW(&mut ofn).as_bool() {
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            if len > 0 {
                return Some(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
            }
        }
        None
    }
}
