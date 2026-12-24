use crate::config::{AppEntry, FolderGroup};
use crate::icon_engine::extract_app_icon;
use crate::ui::d2d::{
    draw_fluent_tooltip, draw_text, fill_rounded_rect, pt_in_rect, rect_f, rgba,
    stroke_rounded_rect, upload_bitmap, SharedD2d, Theme, UiIconCache,
};
use crate::ui::icons::UiIcon;
use crate::win32_util::{
    apply_win11_backdrop, compute_popup_rect, trim_working_set, window_dpi_scale,
};
use std::collections::HashMap;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F, D2D_SIZE_U};
use windows::Win32::Graphics::Direct2D::{
    ID2D1Bitmap, ID2D1HwndRenderTarget, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, InvalidateRect, PAINTSTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_BACK, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN,
    VK_RIGHT, VK_UP,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, GetCursorPos,
    KillTimer, LoadCursorW, RegisterClassW, SetForegroundWindow, SetTimer, SetWindowPos,
    ShowWindow, TrackPopupMenu, CS_HREDRAW, CS_VREDRAW, HWND_TOPMOST, IDC_ARROW, IDC_HAND,
    MF_SEPARATOR, MF_STRING, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, SW_SHOW, TPM_LEFTALIGN,
    TPM_RETURNCMD, TPM_TOPALIGN, WM_ACTIVATE, WM_CHAR, WM_DROPFILES, WM_ERASEBKGND, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER,
    WNDCLASSW, WS_CLIPSIBLINGS, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

const POPUP_CLASS: &str = "TaskfoldPopupWindow";
const TIMER_POPUP_TOOLTIP: usize = 1;
const POPUP_TOOLTIP_DELAY_MS: u32 = 380;

// 8dp/4dp Fluent 2 flyout geometry
const PAD: f32 = 12.0;
const HEADER_H: f32 = 32.0;
const TILE_W: f32 = 84.0;
const TILE_H: f32 = 82.0;
const TILE_GAP: f32 = 4.0;
const ICON_SZ: f32 = 36.0;

#[derive(Debug, Clone)]
pub enum PopupEvent {
    LaunchApp {
        group_id: String,
        app_index: usize,
        as_admin: bool,
    },
    LaunchAll {
        group_id: String,
    },
    OpenManager {
        group_id: String,
    },
    RevealApp {
        group_id: String,
        app_index: usize,
    },
    RemoveApp {
        group_id: String,
        app_index: usize,
    },
    MoveApp {
        group_id: String,
        app_index: usize,
        delta: isize,
    },
    DroppedFiles {
        group_id: String,
        paths: Vec<std::path::PathBuf>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverTarget {
    None,
    AddBtn,
    LaunchAllBtn,
    Tile(usize),
}

pub struct PopupWindow {
    pub hwnd: HWND,
    d2d: SharedD2d,
    rt: Option<ID2D1HwndRenderTarget>,
    bitmap_cache: HashMap<String, ID2D1Bitmap>,
    ui_icons: UiIconCache,

    pub visible: bool,
    pub group_id: String,
    group_name: String,
    columns: u32,
    apps: Vec<AppEntry>,
    filtered_indices: Vec<usize>,
    filter_query: String,

    theme: Theme,
    backdrop_ok: bool,
    width_dip: f32,
    height_dip: f32,
    scale: f32,

    hover: HoverTarget,
    pressed: HoverTarget,
    tooltip_ready: bool,
    selected_tile: Option<usize>,
    tracking_mouse: bool,
    suppress_deactivate: bool,
    last_hide_ms: u64,
    last_group_shown: String,

    btn_add_rect: D2D_RECT_F,
    btn_launch_all_rect: D2D_RECT_F,
    tile_rects: Vec<D2D_RECT_F>,
}

impl PopupWindow {
    pub fn create(
        d2d: SharedD2d,
        dark: bool,
        wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    ) -> Result<Self, String> {
        unsafe {
            let hinst = GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))?;
            let cls = HSTRING::from(POPUP_CLASS);
            let wc = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wnd_proc),
                hInstance: hinst.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);

            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                &cls,
                &HSTRING::from("Taskfold"),
                WS_POPUP | WS_CLIPSIBLINGS,
                0,
                0,
                340,
                200,
                None,
                None,
                hinst,
                None,
            )
            .map_err(|e| format!("CreateWindowExW(Popup) failed: {e}"))?;

            DragAcceptFiles(hwnd, true);

            Ok(Self {
                hwnd,
                d2d,
                rt: None,
                bitmap_cache: HashMap::new(),
                ui_icons: UiIconCache::new(),
                visible: false,
                group_id: String::new(),
                group_name: String::new(),
                columns: 4,
                apps: Vec::new(),
                filtered_indices: Vec::new(),
                filter_query: String::new(),
                theme: Theme::for_mode(dark),
                backdrop_ok: false,
                width_dip: 340.0,
                height_dip: 200.0,
                scale: 1.0,
                hover: HoverTarget::None,
                pressed: HoverTarget::None,
                tooltip_ready: false,
                selected_tile: None,
                tracking_mouse: false,
                suppress_deactivate: false,
                last_hide_ms: 0,
                last_group_shown: String::new(),
                btn_add_rect: D2D_RECT_F::default(),
                btn_launch_all_rect: D2D_RECT_F::default(),
                tile_rects: Vec::new(),
            })
        }
    }

    #[allow(dead_code)]
    pub fn invalidate_icon_cache(&mut self) {
        self.bitmap_cache.clear();
    }

    pub fn set_dark_mode(&mut self, dark: bool) {
        self.theme = Theme::for_mode(dark);
        self.backdrop_ok = apply_win11_backdrop(self.hwnd, true, dark);
        self.ui_icons.clear();
        if self.visible {
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, true);
            }
        }
    }

    pub fn show_group(&mut self, group: &FolderGroup, anchor: POINT, dark: bool) {
        let now = now_ms();
        if !self.visible
            && self.last_group_shown == group.id
            && now.saturating_sub(self.last_hide_ms) < 220
        {
            self.last_group_shown.clear();
            return;
        }
        if self.visible && self.group_id == group.id {
            self.hide();
            return;
        }

        self.set_dark_mode(dark);

        if self.group_id != group.id {
            self.bitmap_cache.clear();
        }
        self.group_id = group.id.clone();
        self.last_group_shown = group.id.clone();
        self.group_name = group.name.clone();
        self.columns = group.columns.clamp(2, 6);
        self.apps = group.apps.clone();
        self.filter_query.clear();
        self.hover = HoverTarget::None;
        self.pressed = HoverTarget::None;
        self.tooltip_ready = false;
        self.selected_tile = None;

        self.rebuild_filter_and_layout();
        self.scale = window_dpi_scale(self.hwnd);
        let w_px = (self.width_dip * self.scale).round() as i32;
        let h_px = (self.height_dip * self.scale).round() as i32;
        if self.rt.is_none() {
            if let Some(d2d) = self.d2d.get() {
                self.rt = d2d
                    .create_hwnd_target(self.hwnd, w_px.max(1) as u32, h_px.max(1) as u32)
                    .ok();
            }
        }
        self.ensure_icons_loaded();
        let margin_px = (12.0 * self.scale).round() as i32;
        let rect = compute_popup_rect(anchor, w_px, h_px, margin_px);

        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                rect.left,
                rect.top,
                w_px,
                h_px,
                SWP_SHOWWINDOW,
            );
            let new_scale = window_dpi_scale(self.hwnd);
            if (new_scale - self.scale).abs() > 0.01 {
                self.scale = new_scale;
                let w2 = (self.width_dip * self.scale).round() as i32;
                let h2 = (self.height_dip * self.scale).round() as i32;
                let r2 = compute_popup_rect(anchor, w2, h2, (12.0 * self.scale).round() as i32);
                let _ = SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    r2.left,
                    r2.top,
                    w2,
                    h2,
                    SWP_SHOWWINDOW,
                );
                self.resize_rt(w2 as u32, h2 as u32);
            } else {
                self.resize_rt(w_px as u32, h_px as u32);
            }

            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
            self.visible = true;
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    pub fn refresh_group(&mut self, group: &FolderGroup) {
        if !self.visible || self.group_id != group.id {
            return;
        }
        self.group_name = group.name.clone();
        self.columns = group.columns.clamp(2, 6);
        self.apps = group.apps.clone();
        self.rebuild_filter_and_layout();
        self.ensure_icons_loaded();

        let w_px = (self.width_dip * self.scale).round() as i32;
        let h_px = (self.height_dip * self.scale).round() as i32;
        unsafe {
            let mut cur = RECT::default();
            let _ = windows::Win32::UI::WindowsAndMessaging::GetWindowRect(self.hwnd, &mut cur);
            let new_top = (cur.bottom - h_px).max(8);
            let _ = SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                cur.left,
                new_top,
                w_px,
                h_px,
                SWP_NOACTIVATE,
            );
            self.resize_rt(w_px as u32, h_px as u32);
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    pub fn hide(&mut self) {
        if self.visible {
            self.visible = false;
            self.last_hide_ms = now_ms();
            self.hover = HoverTarget::None;
            self.pressed = HoverTarget::None;
            self.tooltip_ready = false;
            self.selected_tile = None;
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_POPUP_TOOLTIP);
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            trim_working_set();
        }
    }

    fn resize_rt(&mut self, w_px: u32, h_px: u32) {
        if let Some(rt) = &self.rt {
            unsafe {
                let _ = rt.Resize(&D2D_SIZE_U {
                    width: w_px.max(1),
                    height: h_px.max(1),
                });
                rt.SetDpi(96.0 * self.scale, 96.0 * self.scale);
            }
        }
    }

    fn ensure_icons_loaded(&mut self) {
        let Some(rt) = &self.rt else {
            return;
        };
        for app in &self.apps {
            let key = icon_cache_key(app);
            if let std::collections::hash_map::Entry::Vacant(e) = self.bitmap_cache.entry(key) {
                let img = extract_app_icon(&app.target, &app.custom_icon, 72);
                if let Some(bmp) = upload_bitmap(rt, &img) {
                    e.insert(bmp);
                }
            }
        }
    }

    fn rebuild_filter_and_layout(&mut self) {
        let q = self.filter_query.trim().to_lowercase();
        self.filtered_indices = self
            .apps
            .iter()
            .enumerate()
            .filter(|(_, a)| q.is_empty() || a.name.to_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect();

        let count = self.filtered_indices.len();
        let cols = if count == 0 {
            3
        } else {
            (count as u32).clamp(2, self.columns)
        };
        let rows = if count == 0 {
            1
        } else {
            (count as u32).div_ceil(cols)
        };

        let grid_w = cols as f32 * TILE_W + (cols.saturating_sub(1)) as f32 * TILE_GAP;
        let grid_h = if count == 0 {
            84.0
        } else {
            rows as f32 * TILE_H + (rows.saturating_sub(1)) as f32 * TILE_GAP
        };

        self.width_dip = (grid_w + PAD * 2.0).max(272.0);
        self.height_dip = PAD + HEADER_H + 8.0 + grid_h + PAD;

        let btn_sz = 28.0;
        let btn_y = PAD + (HEADER_H - btn_sz) * 0.5;
        self.btn_add_rect = rect_f(self.width_dip - PAD - btn_sz, btn_y, btn_sz, btn_sz);
        self.btn_launch_all_rect = rect_f(
            self.width_dip - PAD - btn_sz * 2.0 - 4.0,
            btn_y,
            btn_sz,
            btn_sz,
        );

        self.tile_rects.clear();
        let start_y = PAD + HEADER_H + 8.0;
        let actual_grid_w = cols as f32 * TILE_W + (cols.saturating_sub(1)) as f32 * TILE_GAP;
        let start_x = ((self.width_dip - actual_grid_w) * 0.5).max(PAD);

        for i in 0..count {
            let r = (i as u32) / cols;
            let c = (i as u32) % cols;
            let x = start_x + c as f32 * (TILE_W + TILE_GAP);
            let y = start_y + r as f32 * (TILE_H + TILE_GAP);
            self.tile_rects.push(rect_f(x, y, TILE_W, TILE_H));
        }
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
            self.ui_icons.clear();
            self.ensure_icons_loaded();
        }
        let Some(rt) = self.rt.clone() else {
            return;
        };

        unsafe {
            rt.BeginDraw();
            rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            // Calm neutral Acrylic tint + crisp 1px inner Fluent rim (opaque fallback if Acrylic unavailable)
            let surface_tint = if self.backdrop_ok {
                self.theme.flyout_tint
            } else if self.theme.dark {
                rgba(36, 36, 36, 0.98)
            } else {
                rgba(249, 249, 249, 0.98)
            };
            fill_rounded_rect(
                &rt,
                rect_f(0.0, 0.0, self.width_dip, self.height_dip),
                8.0,
                surface_tint,
            );
            stroke_rounded_rect(
                &rt,
                rect_f(0.5, 0.5, self.width_dip - 1.0, self.height_dip - 1.0),
                8.0,
                self.theme.flyout_rim,
                1.0,
            );

            // Header title (clean display font)
            let right_edge = if self.apps.is_empty() {
                self.btn_add_rect.left - 8.0
            } else {
                self.btn_launch_all_rect.left - 8.0
            };

            if self.filter_query.is_empty() {
                draw_text(
                    &rt,
                    &self.group_name,
                    &d2d.fmt_title,
                    rect_f(PAD + 4.0, PAD, (right_edge - PAD - 4.0).max(60.0), HEADER_H),
                    self.theme.text_primary,
                );
            } else {
                // Show clean compact search chip when filtering by keyboard
                let chip_r = rect_f(
                    PAD + 2.0,
                    PAD + 4.0,
                    (right_edge - PAD - 6.0).max(80.0),
                    24.0,
                );
                fill_rounded_rect(&rt, chip_r, 5.0, self.theme.input_focus_bg);
                fill_rounded_rect(
                    &rt,
                    rect_f(
                        chip_r.left + 1.0,
                        chip_r.bottom - 2.0,
                        (chip_r.right - chip_r.left - 2.0).max(0.0),
                        2.0,
                    ),
                    1.0,
                    self.theme.accent,
                );
                self.ui_icons.draw(
                    &rt,
                    UiIcon::Search,
                    self.theme.text_secondary,
                    rect_f(chip_r.left + 7.0, chip_r.top + 5.0, 13.0, 13.0),
                );
                draw_text(
                    &rt,
                    &self.filter_query,
                    &d2d.fmt_caption,
                    rect_f(
                        chip_r.left + 24.0,
                        chip_r.top,
                        (chip_r.right - chip_r.left - 30.0).max(30.0),
                        24.0,
                    ),
                    self.theme.text_primary,
                );
            }

            // Launch All icon button (transparent at rest, Fluent subtle hover/press)
            if !self.apps.is_empty() {
                if self.pressed == HoverTarget::LaunchAllBtn {
                    fill_rounded_rect(
                        &rt,
                        self.btn_launch_all_rect,
                        5.0,
                        self.theme.subtle_pressed,
                    );
                } else if self.hover == HoverTarget::LaunchAllBtn {
                    fill_rounded_rect(&rt, self.btn_launch_all_rect, 5.0, self.theme.subtle_hover);
                }
                let ic_col = if self.hover == HoverTarget::LaunchAllBtn {
                    self.theme.text_primary
                } else {
                    self.theme.text_secondary
                };
                self.ui_icons.draw(
                    &rt,
                    UiIcon::Play,
                    ic_col,
                    rect_f(
                        self.btn_launch_all_rect.left + 7.0,
                        self.btn_launch_all_rect.top + 7.0,
                        14.0,
                        14.0,
                    ),
                );
            }

            // Add / Edit folder icon button (transparent at rest)
            if self.pressed == HoverTarget::AddBtn {
                fill_rounded_rect(&rt, self.btn_add_rect, 5.0, self.theme.subtle_pressed);
            } else if self.hover == HoverTarget::AddBtn {
                fill_rounded_rect(&rt, self.btn_add_rect, 5.0, self.theme.subtle_hover);
            }
            let add_col = if self.hover == HoverTarget::AddBtn {
                self.theme.text_primary
            } else {
                self.theme.text_secondary
            };
            self.ui_icons.draw(
                &rt,
                UiIcon::Plus,
                add_col,
                rect_f(
                    self.btn_add_rect.left + 7.0,
                    self.btn_add_rect.top + 7.0,
                    14.0,
                    14.0,
                ),
            );

            // Hairline divider
            fill_rounded_rect(
                &rt,
                rect_f(
                    PAD + 2.0,
                    PAD + HEADER_H + 3.0,
                    self.width_dip - PAD * 2.0 - 4.0,
                    1.0,
                ),
                0.5,
                self.theme.divider,
            );

            // Empty state or App Grid
            if self.filtered_indices.is_empty() {
                let msg = if self.apps.is_empty() {
                    "Drop shortcuts here or click + to add"
                } else {
                    "No matching apps"
                };
                let empty_rect =
                    rect_f(PAD, PAD + HEADER_H + 8.0, self.width_dip - PAD * 2.0, 84.0);
                draw_text(
                    &rt,
                    msg,
                    &d2d.fmt_label_center,
                    empty_rect,
                    self.theme.text_secondary,
                );
            } else {
                for (vis_idx, &app_idx) in self.filtered_indices.iter().enumerate() {
                    let tile = self.tile_rects[vis_idx];
                    let is_pressed = self.pressed == HoverTarget::Tile(vis_idx);
                    let is_hovered = self.hover == HoverTarget::Tile(vis_idx);
                    let is_selected = self.selected_tile == Some(vis_idx);

                    if is_pressed {
                        fill_rounded_rect(&rt, tile, 6.0, self.theme.subtle_pressed);
                    } else if is_selected {
                        fill_rounded_rect(&rt, tile, 6.0, self.theme.accent_subtle);
                        stroke_rounded_rect(&rt, tile, 6.0, self.theme.accent, 1.25);
                    } else if is_hovered {
                        fill_rounded_rect(&rt, tile, 6.0, self.theme.subtle_hover);
                    }

                    let app = &self.apps[app_idx];
                    let key = icon_cache_key(app);
                    if let Some(bmp) = self.bitmap_cache.get(&key) {
                        let ix = tile.left + (TILE_W - ICON_SZ) * 0.5;
                        let iy = tile.top + 11.0;
                        let dst = rect_f(ix, iy, ICON_SZ, ICON_SZ);
                        rt.DrawBitmap(
                            bmp,
                            Some(&dst),
                            1.0,
                            D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                            None,
                        );
                    }

                    let label_rect = rect_f(tile.left + 4.0, tile.top + 53.0, TILE_W - 8.0, 24.0);
                    draw_text(
                        &rt,
                        &app.name,
                        &d2d.fmt_label_center,
                        label_rect,
                        self.theme.text_primary,
                    );
                }
            }

            // Fluent 2 hover tooltip for header buttons & tiles
            if self.tooltip_ready && self.pressed == HoverTarget::None {
                if let Some((tip_text, anchor)) = self.tooltip_for_hover(self.hover) {
                    draw_fluent_tooltip(
                        &rt,
                        &d2d,
                        &self.theme,
                        &tip_text,
                        anchor,
                        self.width_dip,
                        self.height_dip,
                    );
                }
            }

            if rt.EndDraw(None, None).is_err() {
                self.rt = None;
                self.bitmap_cache.clear();
                self.ui_icons.clear();
            }
        }
    }

    pub fn handle_message(
        &mut self,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> (Option<LRESULT>, Option<PopupEvent>) {
        match msg {
            WM_ERASEBKGND => (Some(LRESULT(1)), None),
            WM_PAINT => {
                unsafe {
                    let mut ps = PAINTSTRUCT::default();
                    let _ = BeginPaint(self.hwnd, &mut ps);
                    self.paint();
                    let _ = EndPaint(self.hwnd, &ps);
                }
                (Some(LRESULT(0)), None)
            }
            WM_ACTIVATE => {
                let active_state = (wparam.0 & 0xFFFF) as u32;
                if active_state == 0 && !self.suppress_deactivate {
                    self.hide();
                }
                (Some(LRESULT(0)), None)
            }
            WM_TIMER => {
                if wparam.0 == TIMER_POPUP_TOOLTIP {
                    unsafe {
                        let _ = KillTimer(self.hwnd, TIMER_POPUP_TOOLTIP);
                    }
                    if self.pressed == HoverTarget::None
                        && self.tooltip_for_hover(self.hover).is_some()
                    {
                        self.tooltip_ready = true;
                        unsafe {
                            let _ = InvalidateRect(self.hwnd, None, false);
                        }
                    }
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
                let next_hover = self.hit_test(x, y);
                if next_hover != self.hover {
                    self.hover = next_hover;
                    self.tooltip_ready = false;
                    unsafe {
                        let _ = KillTimer(self.hwnd, TIMER_POPUP_TOOLTIP);
                        if self.tooltip_for_hover(next_hover).is_some()
                            && self.pressed == HoverTarget::None
                        {
                            let _ = SetTimer(
                                self.hwnd,
                                TIMER_POPUP_TOOLTIP,
                                POPUP_TOOLTIP_DELAY_MS,
                                None,
                            );
                        }
                        let _ = InvalidateRect(self.hwnd, None, false);
                    }
                }
                (Some(LRESULT(0)), None)
            }
            WM_MOUSELEAVE => {
                self.tracking_mouse = false;
                if self.hover != HoverTarget::None
                    || self.pressed != HoverTarget::None
                    || self.tooltip_ready
                {
                    self.hover = HoverTarget::None;
                    self.pressed = HoverTarget::None;
                    self.tooltip_ready = false;
                    unsafe {
                        let _ = KillTimer(self.hwnd, TIMER_POPUP_TOOLTIP);
                        let _ = InvalidateRect(self.hwnd, None, false);
                    }
                }
                (Some(LRESULT(0)), None)
            }
            WM_SETCURSOR => {
                let cursor = if self.hover != HoverTarget::None {
                    IDC_HAND
                } else {
                    IDC_ARROW
                };
                unsafe {
                    if let Ok(h) = LoadCursorW(None, cursor) {
                        windows::Win32::UI::WindowsAndMessaging::SetCursor(h);
                    }
                }
                (Some(LRESULT(1)), None)
            }
            WM_LBUTTONDOWN => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32 / self.scale;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / self.scale;
                self.pressed = self.hit_test(x, y);
                self.tooltip_ready = false;
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_POPUP_TOOLTIP);
                    let _ = InvalidateRect(self.hwnd, None, false);
                }
                (Some(LRESULT(0)), None)
            }
            WM_LBUTTONUP => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32 / self.scale;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / self.scale;
                self.pressed = HoverTarget::None;
                let evt = match self.hit_test(x, y) {
                    HoverTarget::AddBtn => {
                        self.hide();
                        Some(PopupEvent::OpenManager {
                            group_id: self.group_id.clone(),
                        })
                    }
                    HoverTarget::LaunchAllBtn if !self.apps.is_empty() => {
                        self.hide();
                        Some(PopupEvent::LaunchAll {
                            group_id: self.group_id.clone(),
                        })
                    }
                    HoverTarget::Tile(vis_idx) => {
                        if let Some(&app_idx) = self.filtered_indices.get(vis_idx) {
                            self.hide();
                            Some(PopupEvent::LaunchApp {
                                group_id: self.group_id.clone(),
                                app_index: app_idx,
                                as_admin: false,
                            })
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                unsafe {
                    let _ = InvalidateRect(self.hwnd, None, false);
                }
                (Some(LRESULT(0)), evt)
            }
            WM_RBUTTONUP => {
                let x = (lparam.0 & 0xFFFF) as i16 as f32 / self.scale;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / self.scale;
                self.tooltip_ready = false;
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_POPUP_TOOLTIP);
                    let _ = InvalidateRect(self.hwnd, None, false);
                }
                if let HoverTarget::Tile(vis_idx) = self.hit_test(x, y) {
                    if let Some(&app_idx) = self.filtered_indices.get(vis_idx) {
                        let evt = self.show_tile_context_menu(app_idx);
                        return (Some(LRESULT(0)), evt);
                    }
                }
                (Some(LRESULT(0)), None)
            }
            WM_KEYDOWN => {
                let vk = wparam.0 as u16;
                let count = self.filtered_indices.len();
                let cols = if count == 0 {
                    1
                } else {
                    (count as u32).clamp(2, self.columns) as usize
                };

                let mut evt = None;
                if vk == VK_ESCAPE.0 {
                    if !self.filter_query.is_empty() {
                        self.filter_query.clear();
                        self.rebuild_filter_and_layout();
                        unsafe {
                            let _ = InvalidateRect(self.hwnd, None, false);
                        }
                    } else {
                        self.hide();
                    }
                } else if vk == VK_RETURN.0 && count > 0 {
                    let vis_idx = self.selected_tile.unwrap_or(0).min(count - 1);
                    let app_idx = self.filtered_indices[vis_idx];
                    self.hide();
                    evt = Some(PopupEvent::LaunchApp {
                        group_id: self.group_id.clone(),
                        app_index: app_idx,
                        as_admin: false,
                    });
                } else if vk == VK_BACK.0 {
                    if !self.filter_query.is_empty() {
                        self.filter_query.pop();
                        self.selected_tile = Some(0);
                        self.rebuild_filter_and_layout();
                        unsafe {
                            let _ = InvalidateRect(self.hwnd, None, false);
                        }
                    }
                } else if count > 0
                    && (vk == VK_LEFT.0 || vk == VK_RIGHT.0 || vk == VK_UP.0 || vk == VK_DOWN.0)
                {
                    let cur = self.selected_tile.unwrap_or(0) as isize;
                    let next = if vk == VK_LEFT.0 {
                        (cur - 1).max(0)
                    } else if vk == VK_RIGHT.0 {
                        (cur + 1).min(count as isize - 1)
                    } else if vk == VK_UP.0 {
                        (cur - cols as isize).max(0)
                    } else {
                        (cur + cols as isize).min(count as isize - 1)
                    };
                    self.selected_tile = Some(next as usize);
                    unsafe {
                        let _ = InvalidateRect(self.hwnd, None, false);
                    }
                }
                (Some(LRESULT(0)), evt)
            }
            WM_CHAR => {
                if let Some(ch) = char::from_u32(wparam.0 as u32) {
                    if !ch.is_control() {
                        self.filter_query.push(ch);
                        self.selected_tile = Some(0);
                        self.rebuild_filter_and_layout();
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
                if !paths.is_empty() {
                    return (
                        Some(LRESULT(0)),
                        Some(PopupEvent::DroppedFiles {
                            group_id: self.group_id.clone(),
                            paths,
                        }),
                    );
                }
                (Some(LRESULT(0)), None)
            }
            _ => (None, None),
        }
    }

    fn hit_test(&self, x: f32, y: f32) -> HoverTarget {
        if pt_in_rect(x, y, self.btn_add_rect) {
            return HoverTarget::AddBtn;
        }
        if !self.apps.is_empty() && pt_in_rect(x, y, self.btn_launch_all_rect) {
            return HoverTarget::LaunchAllBtn;
        }
        for (i, &r) in self.tile_rects.iter().enumerate() {
            if pt_in_rect(x, y, r) {
                return HoverTarget::Tile(i);
            }
        }
        HoverTarget::None
    }

    fn tooltip_for_hover(&self, target: HoverTarget) -> Option<(String, D2D_RECT_F)> {
        match target {
            HoverTarget::LaunchAllBtn if !self.apps.is_empty() => {
                Some(("Launch all apps".into(), self.btn_launch_all_rect))
            }
            HoverTarget::AddBtn => Some(("Manage folder".into(), self.btn_add_rect)),
            HoverTarget::Tile(vis_idx) => {
                let app_idx = *self.filtered_indices.get(vis_idx)?;
                let app = self.apps.get(app_idx)?;
                let rect = *self.tile_rects.get(vis_idx)?;
                Some((app.name.clone(), rect))
            }
            _ => None,
        }
    }

    fn show_tile_context_menu(&mut self, app_idx: usize) -> Option<PopupEvent> {
        self.suppress_deactivate = true;
        let cmd = unsafe {
            let Ok(hmenu) = CreatePopupMenu() else {
                self.suppress_deactivate = false;
                return None;
            };
            let _ = AppendMenuW(hmenu, MF_STRING, 1, &HSTRING::from("Launch"));
            let _ = AppendMenuW(hmenu, MF_STRING, 2, &HSTRING::from("Run as Administrator"));
            let _ = AppendMenuW(hmenu, MF_STRING, 3, &HSTRING::from("Open File Location"));
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
            if app_idx > 0 {
                let _ = AppendMenuW(hmenu, MF_STRING, 4, &HSTRING::from("Move Left"));
            }
            if app_idx + 1 < self.apps.len() {
                let _ = AppendMenuW(hmenu, MF_STRING, 5, &HSTRING::from("Move Right"));
            }
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(hmenu, MF_STRING, 6, &HSTRING::from("Remove from Folder"));

            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let res = TrackPopupMenu(
                hmenu,
                TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                None,
            );
            let _ = DestroyMenu(hmenu);
            res.0 as u32
        };
        self.suppress_deactivate = false;

        match cmd {
            1 => {
                self.hide();
                Some(PopupEvent::LaunchApp {
                    group_id: self.group_id.clone(),
                    app_index: app_idx,
                    as_admin: false,
                })
            }
            2 => {
                self.hide();
                Some(PopupEvent::LaunchApp {
                    group_id: self.group_id.clone(),
                    app_index: app_idx,
                    as_admin: true,
                })
            }
            3 => {
                self.hide();
                Some(PopupEvent::RevealApp {
                    group_id: self.group_id.clone(),
                    app_index: app_idx,
                })
            }
            4 => Some(PopupEvent::MoveApp {
                group_id: self.group_id.clone(),
                app_index: app_idx,
                delta: -1,
            }),
            5 => Some(PopupEvent::MoveApp {
                group_id: self.group_id.clone(),
                app_index: app_idx,
                delta: 1,
            }),
            6 => Some(PopupEvent::RemoveApp {
                group_id: self.group_id.clone(),
                app_index: app_idx,
            }),
            _ => None,
        }
    }
}

pub fn collect_dropped_files(hdrop: HDROP) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    unsafe {
        let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
        for i in 0..count {
            let len = DragQueryFileW(hdrop, i, None);
            if len > 0 {
                let mut buf = vec![0u16; (len + 1) as usize];
                DragQueryFileW(hdrop, i, Some(&mut buf));
                let s = String::from_utf16_lossy(&buf[..len as usize]);
                out.push(std::path::PathBuf::from(s));
            }
        }
        DragFinish(hdrop);
    }
    out
}

pub fn icon_cache_key(app: &AppEntry) -> String {
    if !app.custom_icon.is_empty() {
        format!("c:{}", app.custom_icon)
    } else {
        format!("t:{}", app.target)
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[allow(dead_code)]
pub unsafe extern "system" fn default_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}
