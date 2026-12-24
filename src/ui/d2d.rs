use crate::icon_engine::BgraImage;
use crate::ui::icons::{render_ui_icon, UiIcon};
use crate::win32_util::system_accent_rgb;
use std::cell::OnceCell;
use std::collections::HashMap;
use std::rc::Rc;
use windows::core::{Interface, HSTRING};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1Factory, ID2D1HwndRenderTarget,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_HWND_RENDER_TARGET_PROPERTIES,
    D2D1_PRESENT_OPTIONS_NONE, D2D1_RENDER_TARGET_PROPERTIES, D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS,
    DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

/// Authentic Windows 11 Fluent 2 design tokens adapted dynamically to system Dark/Light mode
/// and the user's real Windows DWM Accent Color.
#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub flyout_tint: D2D1_COLOR_F,
    pub flyout_rim: D2D1_COLOR_F,
    pub layer_bg: D2D1_COLOR_F,
    pub layer_stroke: D2D1_COLOR_F,
    pub card_bg: D2D1_COLOR_F,
    pub card_stroke: D2D1_COLOR_F,
    pub control_bg: D2D1_COLOR_F,
    pub control_hover: D2D1_COLOR_F,
    pub control_pressed: D2D1_COLOR_F,
    pub control_stroke: D2D1_COLOR_F,
    pub control_bevel: D2D1_COLOR_F,
    pub subtle_hover: D2D1_COLOR_F,
    pub subtle_pressed: D2D1_COLOR_F,
    pub nav_selected: D2D1_COLOR_F,
    pub input_bg: D2D1_COLOR_F,
    pub input_focus_bg: D2D1_COLOR_F,
    pub input_stroke: D2D1_COLOR_F,
    pub input_bottom_rest: D2D1_COLOR_F,
    pub divider: D2D1_COLOR_F,
    pub scrollbar_thumb: D2D1_COLOR_F,
    pub text_primary: D2D1_COLOR_F,
    pub text_secondary: D2D1_COLOR_F,
    pub text_tertiary: D2D1_COLOR_F,
    pub accent: D2D1_COLOR_F,
    pub accent_hover: D2D1_COLOR_F,
    pub accent_pressed: D2D1_COLOR_F,
    pub accent_subtle: D2D1_COLOR_F,
    pub accent_text: D2D1_COLOR_F,
    pub danger_fg: D2D1_COLOR_F,
    pub danger_hover_bg: D2D1_COLOR_F,
}

impl Theme {
    pub fn for_mode(dark: bool) -> Self {
        let (ar, ag, ab) = system_accent_rgb();
        let (accent, accent_hover, accent_pressed, accent_text) =
            derive_fluent_accent(ar, ag, ab, dark);

        if dark {
            Self {
                dark: true,
                // Official WinUI 3 Dark Fluent 2 tokens
                flyout_tint: rgba(32, 32, 32, 0.36),
                flyout_rim: rgba(255, 255, 255, 0.085),
                layer_bg: rgba(44, 44, 44, 0.42),
                layer_stroke: rgba(255, 255, 255, 0.065),
                card_bg: rgba(255, 255, 255, 0.051),
                card_stroke: rgba(255, 255, 255, 0.075),
                control_bg: rgba(255, 255, 255, 0.060),
                control_hover: rgba(255, 255, 255, 0.084),
                control_pressed: rgba(255, 255, 255, 0.032),
                control_stroke: rgba(255, 255, 255, 0.070),
                control_bevel: rgba(255, 255, 255, 0.095),
                subtle_hover: rgba(255, 255, 255, 0.060),
                subtle_pressed: rgba(255, 255, 255, 0.042),
                nav_selected: rgba(255, 255, 255, 0.065),
                input_bg: rgba(255, 255, 255, 0.060),
                input_focus_bg: rgba(24, 24, 24, 0.72),
                input_stroke: rgba(255, 255, 255, 0.080),
                input_bottom_rest: rgba(255, 255, 255, 0.54),
                divider: rgba(255, 255, 255, 0.084),
                scrollbar_thumb: rgba(255, 255, 255, 0.28),
                text_primary: rgba(255, 255, 255, 0.96),
                text_secondary: rgba(255, 255, 255, 0.78),
                text_tertiary: rgba(255, 255, 255, 0.54),
                accent,
                accent_hover,
                accent_pressed,
                accent_subtle: D2D1_COLOR_F {
                    r: accent.r,
                    g: accent.g,
                    b: accent.b,
                    a: 0.14,
                },
                accent_text,
                danger_fg: rgba(255, 153, 164, 0.96),
                danger_hover_bg: rgba(196, 43, 28, 0.22),
            }
        } else {
            Self {
                dark: false,
                // Official WinUI 3 Light Fluent 2 tokens
                flyout_tint: rgba(252, 252, 252, 0.58),
                flyout_rim: rgba(0, 0, 0, 0.08),
                layer_bg: rgba(255, 255, 255, 0.56),
                layer_stroke: rgba(0, 0, 0, 0.058),
                card_bg: rgba(255, 255, 255, 0.72),
                card_stroke: rgba(0, 0, 0, 0.058),
                control_bg: rgba(255, 255, 255, 0.74),
                control_hover: rgba(249, 249, 249, 0.58),
                control_pressed: rgba(249, 249, 249, 0.34),
                control_stroke: rgba(0, 0, 0, 0.075),
                control_bevel: rgba(0, 0, 0, 0.16),
                subtle_hover: rgba(0, 0, 0, 0.038),
                subtle_pressed: rgba(0, 0, 0, 0.024),
                nav_selected: rgba(0, 0, 0, 0.045),
                input_bg: rgba(255, 255, 255, 0.72),
                input_focus_bg: rgba(255, 255, 255, 0.96),
                input_stroke: rgba(0, 0, 0, 0.070),
                input_bottom_rest: rgba(0, 0, 0, 0.44),
                divider: rgba(0, 0, 0, 0.065),
                scrollbar_thumb: rgba(0, 0, 0, 0.26),
                text_primary: rgba(0, 0, 0, 0.895),
                text_secondary: rgba(0, 0, 0, 0.61),
                text_tertiary: rgba(0, 0, 0, 0.445),
                accent,
                accent_hover,
                accent_pressed,
                accent_subtle: D2D1_COLOR_F {
                    r: accent.r,
                    g: accent.g,
                    b: accent.b,
                    a: 0.10,
                },
                accent_text,
                danger_fg: rgba(196, 43, 28, 0.96),
                danger_hover_bg: rgba(196, 43, 28, 0.10),
            }
        }
    }
}

/// Adjusts the raw Windows system accent color into contrast-verified Fluent 2 accent fills
/// (lighter tint on Dark Mode, deeper tone on Light Mode, with readable foreground ink).
fn derive_fluent_accent(
    r: u8,
    g: u8,
    b: u8,
    dark: bool,
) -> (D2D1_COLOR_F, D2D1_COLOR_F, D2D1_COLOR_F, D2D1_COLOR_F) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;

    // Blend slightly toward white on dark mode or toward deep slate on light mode for crisp readability
    let (base_r, base_g, base_b) = if dark {
        let lum = 0.2126 * rf + 0.7152 * gf + 0.0722 * bf;
        let lift = if lum < 0.42 { 0.34 } else { 0.14 };
        (
            (rf + (1.0 - rf) * lift).clamp(0.0, 1.0),
            (gf + (1.0 - gf) * lift).clamp(0.0, 1.0),
            (bf + (1.0 - bf) * lift).clamp(0.0, 1.0),
        )
    } else {
        let lum = 0.2126 * rf + 0.7152 * gf + 0.0722 * bf;
        let darken = if lum > 0.45 { 0.72 } else { 0.92 };
        (
            (rf * darken).clamp(0.0, 1.0),
            (gf * darken).clamp(0.0, 1.0),
            (bf * darken).clamp(0.0, 1.0),
        )
    };

    let base = D2D1_COLOR_F {
        r: base_r,
        g: base_g,
        b: base_b,
        a: 1.0,
    };
    let hover = D2D1_COLOR_F {
        r: base_r,
        g: base_g,
        b: base_b,
        a: 0.90,
    };
    let pressed = D2D1_COLOR_F {
        r: base_r,
        g: base_g,
        b: base_b,
        a: 0.78,
    };

    // WCAG relative luminance check to pick crisp dark or white text on top of accent button
    let rel_lum = 0.2126 * base_r + 0.7152 * base_g + 0.0722 * base_b;
    let text = if rel_lum > 0.50 {
        rgba(0, 0, 0, 0.92)
    } else {
        rgba(255, 255, 255, 0.98)
    };

    (base, hover, pressed, text)
}

#[inline]
pub fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a,
    }
}

#[inline]
pub fn rect_f(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

#[inline]
pub fn pt_in_rect(x: f32, y: f32, r: D2D_RECT_F) -> bool {
    x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
}

/// Lazily-initialized Direct2D + DirectWrite context shared across windows.
/// Avoids loading D2D/DirectWrite font collections when running silently as `--daemon`.
#[derive(Clone)]
pub struct SharedD2d(Rc<OnceCell<Rc<D2dContext>>>);

impl SharedD2d {
    pub fn new() -> Self {
        Self(Rc::new(OnceCell::new()))
    }

    pub fn get(&self) -> Option<&Rc<D2dContext>> {
        if let Some(ctx) = self.0.get() {
            return Some(ctx);
        }
        if let Ok(ctx) = D2dContext::new() {
            let _ = self.0.set(Rc::new(ctx));
        }
        self.0.get()
    }
}

pub struct D2dContext {
    pub d2d_factory: ID2D1Factory,
    pub dwrite_factory: IDWriteFactory,
    pub fmt_page_title: IDWriteTextFormat,
    pub fmt_title: IDWriteTextFormat,
    pub fmt_section: IDWriteTextFormat,
    pub fmt_body: IDWriteTextFormat,
    pub fmt_btn: IDWriteTextFormat,
    pub fmt_label_center: IDWriteTextFormat,
    pub fmt_caption: IDWriteTextFormat,
    pub fmt_caption_right: IDWriteTextFormat,
}

impl D2dContext {
    pub fn new() -> Result<Self, String> {
        unsafe {
            let d2d_factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                    .map_err(|e| format!("D2D1CreateFactory failed: {e}"))?;
            let dwrite_factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
                .map_err(|e| format!("DWriteCreateFactory failed: {e}"))?;

            // Optical size font hierarchy following Windows 11 typography ramp
            let fmt_page_title = make_format(
                &dwrite_factory,
                "Segoe UI Variable Display",
                18.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_title = make_format(
                &dwrite_factory,
                "Segoe UI Variable Display",
                14.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_section = make_format(
                &dwrite_factory,
                "Segoe UI Variable Text",
                12.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_body = make_format(
                &dwrite_factory,
                "Segoe UI Variable Text",
                13.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_btn = make_format(
                &dwrite_factory,
                "Segoe UI Variable Text",
                12.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
            let fmt_label_center = make_format(
                &dwrite_factory,
                "Segoe UI Variable Small",
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )?;
            let fmt_caption = make_format(
                &dwrite_factory,
                "Segoe UI Variable Small",
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            let fmt_caption_right = make_format(
                &dwrite_factory,
                "Segoe UI Variable Small",
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_TEXT_ALIGNMENT_TRAILING,
            )?;

            Ok(Self {
                d2d_factory,
                dwrite_factory,
                fmt_page_title,
                fmt_title,
                fmt_section,
                fmt_body,
                fmt_btn,
                fmt_label_center,
                fmt_caption,
                fmt_caption_right,
            })
        }
    }

    pub fn create_hwnd_target(
        &self,
        hwnd: HWND,
        width_px: u32,
        height_px: u32,
    ) -> Result<ID2D1HwndRenderTarget, String> {
        unsafe {
            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                ..Default::default()
            };
            let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd,
                pixelSize: D2D_SIZE_U {
                    width: width_px.max(1),
                    height: height_px.max(1),
                },
                presentOptions: D2D1_PRESENT_OPTIONS_NONE,
            };
            self.d2d_factory
                .CreateHwndRenderTarget(&rt_props, &hwnd_props)
                .map_err(|e| format!("CreateHwndRenderTarget failed: {e}"))
        }
    }

    /// Measures exact horizontal advance of `text` (including trailing spaces) for caret placement and tooltip sizing.
    pub fn measure_text_width(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        max_w: f32,
        max_h: f32,
    ) -> f32 {
        if text.is_empty() {
            return 0.0;
        }
        unsafe {
            let wide: Vec<u16> = text.encode_utf16().collect();
            if let Ok(layout) =
                self.dwrite_factory
                    .CreateTextLayout(&wide, fmt, max_w.max(1.0), max_h.max(1.0))
            {
                let mut metrics = DWRITE_TEXT_METRICS::default();
                if layout.GetMetrics(&mut metrics).is_ok() {
                    return metrics.widthIncludingTrailingWhitespace;
                }
            }
        }
        0.0
    }
}

unsafe fn make_format(
    dw: &IDWriteFactory,
    family: &str,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
    align: DWRITE_TEXT_ALIGNMENT,
) -> Result<IDWriteTextFormat, String> {
    let font = HSTRING::from(family);
    let locale = HSTRING::from("en-us");
    let fmt = dw
        .CreateTextFormat(
            &font,
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            &locale,
        )
        .map_err(|e| format!("CreateTextFormat failed: {e}"))?;

    let _ = fmt.SetTextAlignment(align);
    let _ = fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    let _ = fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);

    let trimming = DWRITE_TRIMMING {
        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
        delimiter: 0,
        delimiterCount: 0,
    };
    if let Ok(ellipsis) = dw.CreateEllipsisTrimmingSign(&fmt) {
        let _ = fmt.SetTrimming(&trimming, &ellipsis);
    }

    Ok(fmt)
}

/// Caches crisp SDF vector UI icons per (icon, color_key) on a render target.
pub struct UiIconCache {
    map: HashMap<(UiIcon, u32), ID2D1Bitmap>,
}

impl UiIconCache {
    pub fn new() -> Self {
        Self {
            map: HashMap::new(),
        }
    }

    pub fn clear(&mut self) {
        self.map.clear();
    }

    pub fn draw(
        &mut self,
        rt: &ID2D1HwndRenderTarget,
        icon: UiIcon,
        color: D2D1_COLOR_F,
        dest: D2D_RECT_F,
    ) {
        let key = (icon, pack_color_key(color));
        if let std::collections::hash_map::Entry::Vacant(e) = self.map.entry(key) {
            let img = render_ui_icon(icon, color, 48);
            if let Some(bmp) = upload_bitmap(rt, &img) {
                e.insert(bmp);
            }
        }
        if let Some(bmp) = self.map.get(&key) {
            unsafe {
                rt.DrawBitmap(
                    bmp,
                    Some(&dest),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        }
    }
}

fn pack_color_key(c: D2D1_COLOR_F) -> u32 {
    let r = (c.r * 255.0).round().clamp(0.0, 255.0) as u32;
    let g = (c.g * 255.0).round().clamp(0.0, 255.0) as u32;
    let b = (c.b * 255.0).round().clamp(0.0, 255.0) as u32;
    let a = (c.a * 255.0).round().clamp(0.0, 255.0) as u32;
    (a << 24) | (r << 16) | (g << 8) | b
}

pub fn upload_bitmap(rt: &ID2D1HwndRenderTarget, img: &BgraImage) -> Option<ID2D1Bitmap> {
    unsafe {
        let premul = img.to_premultiplied();
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        rt.CreateBitmap(
            D2D_SIZE_U {
                width: img.width,
                height: img.height,
            },
            Some(premul.as_ptr() as *const _),
            img.width * 4,
            &props,
        )
        .ok()
    }
}

pub fn fill_rounded_rect(
    rt: &ID2D1HwndRenderTarget,
    rect: D2D_RECT_F,
    radius: f32,
    color: D2D1_COLOR_F,
) {
    unsafe {
        if let Ok(brush) = rt.CreateSolidColorBrush(&color, None) {
            let rr = D2D1_ROUNDED_RECT {
                rect,
                radiusX: radius,
                radiusY: radius,
            };
            rt.FillRoundedRectangle(&rr, &brush);
        }
    }
}

pub fn stroke_rounded_rect(
    rt: &ID2D1HwndRenderTarget,
    rect: D2D_RECT_F,
    radius: f32,
    color: D2D1_COLOR_F,
    stroke_width: f32,
) {
    unsafe {
        if let Ok(brush) = rt.CreateSolidColorBrush(&color, None) {
            let rr = D2D1_ROUNDED_RECT {
                rect,
                radiusX: radius,
                radiusY: radius,
            };
            rt.DrawRoundedRectangle(&rr, &brush, stroke_width, None);
        }
    }
}

/// Draws a tactile Windows 11 Fluent 2 standard button with subtle elevation bevel.
pub fn draw_fluent_button_bg(
    rt: &ID2D1HwndRenderTarget,
    rect: D2D_RECT_F,
    theme: &Theme,
    hovered: bool,
    pressed: bool,
) {
    let fill = if pressed {
        theme.control_pressed
    } else if hovered {
        theme.control_hover
    } else {
        theme.control_bg
    };
    fill_rounded_rect(rt, rect, 5.0, fill);
    stroke_rounded_rect(rt, rect, 5.0, theme.control_stroke, 1.0);

    // Subtle elevation bevel: top highlight in Dark mode, bottom resting edge in Light mode
    if !pressed {
        if theme.dark {
            fill_rounded_rect(
                rt,
                rect_f(
                    rect.left + 4.0,
                    rect.top,
                    (rect.right - rect.left - 8.0).max(0.0),
                    1.0,
                ),
                0.5,
                theme.control_bevel,
            );
        } else {
            fill_rounded_rect(
                rt,
                rect_f(
                    rect.left + 4.0,
                    rect.bottom - 1.0,
                    (rect.right - rect.left - 8.0).max(0.0),
                    1.0,
                ),
                0.5,
                theme.control_bevel,
            );
        }
    }
}

/// Draws a Fluent 2 accent button (primary action).
pub fn draw_fluent_accent_bg(
    rt: &ID2D1HwndRenderTarget,
    rect: D2D_RECT_F,
    theme: &Theme,
    hovered: bool,
    pressed: bool,
) {
    let fill = if pressed {
        theme.accent_pressed
    } else if hovered {
        theme.accent_hover
    } else {
        theme.accent
    };
    fill_rounded_rect(rt, rect, 5.0, fill);
    // Subtle inner top specular rim
    if !pressed {
        fill_rounded_rect(
            rt,
            rect_f(
                rect.left + 4.0,
                rect.top + 0.5,
                (rect.right - rect.left - 8.0).max(0.0),
                1.0,
            ),
            0.5,
            rgba(255, 255, 255, 0.16),
        );
    }
}

/// Draws a Fluent 2 TextBox: clean 1px border + signature bottom indicator bar (2px accent on focus).
pub fn draw_fluent_input_bg(
    rt: &ID2D1HwndRenderTarget,
    rect: D2D_RECT_F,
    theme: &Theme,
    focused: bool,
    hovered: bool,
) {
    let fill = if focused {
        theme.input_focus_bg
    } else if hovered {
        theme.control_hover
    } else {
        theme.input_bg
    };
    fill_rounded_rect(rt, rect, 5.0, fill);
    stroke_rounded_rect(rt, rect, 5.0, theme.input_stroke, 1.0);

    // Signature Fluent 2 bottom accent bar on TextBox
    if focused {
        fill_rounded_rect(
            rt,
            rect_f(
                rect.left + 1.0,
                rect.bottom - 2.0,
                (rect.right - rect.left - 2.0).max(0.0),
                2.0,
            ),
            1.0,
            theme.accent,
        );
    } else {
        fill_rounded_rect(
            rt,
            rect_f(
                rect.left + 2.0,
                rect.bottom - 1.0,
                (rect.right - rect.left - 4.0).max(0.0),
                1.0,
            ),
            0.5,
            theme.input_bottom_rest,
        );
    }
}

/// Draws a thin, unobtrusive Fluent scrollbar thumb inside a viewport.
pub fn draw_scrollbar(
    rt: &ID2D1HwndRenderTarget,
    viewport: D2D_RECT_F,
    content_height: f32,
    scroll_y: f32,
    theme: &Theme,
) {
    let view_h = viewport.bottom - viewport.top;
    if content_height <= view_h + 1.0 || view_h <= 16.0 {
        return;
    }
    let track_pad = 6.0;
    let track_h = (view_h - track_pad * 2.0).max(16.0);
    let thumb_h = ((view_h / content_height) * track_h).clamp(24.0, track_h);
    let max_scroll = (content_height - view_h).max(1.0);
    let ratio = (scroll_y / max_scroll).clamp(0.0, 1.0);
    let thumb_y = viewport.top + track_pad + ratio * (track_h - thumb_h);
    let thumb_r = rect_f(viewport.right - 6.0, thumb_y, 3.0, thumb_h);
    fill_rounded_rect(rt, thumb_r, 1.5, theme.scrollbar_thumb);
}

/// Draws a crisp Windows 11 Fluent 2 tooltip anchored cleanly below (or above if near bottom) `anchor`.
pub fn draw_fluent_tooltip(
    rt: &ID2D1HwndRenderTarget,
    d2d: &D2dContext,
    theme: &Theme,
    text: &str,
    anchor: D2D_RECT_F,
    canvas_w: f32,
    canvas_h: f32,
) {
    if text.is_empty() {
        return;
    }
    let pad_x = 9.0;
    let tip_h = 26.0;
    let max_text_w = (canvas_w - 36.0).max(80.0);
    let text_w = d2d
        .measure_text_width(text, &d2d.fmt_caption, max_text_w, tip_h)
        .min(max_text_w);
    let tip_w = (text_w + pad_x * 2.0).ceil();

    let anchor_cx = (anchor.left + anchor.right) * 0.5;
    let tip_x = (anchor_cx - tip_w * 0.5).clamp(8.0, (canvas_w - tip_w - 8.0).max(8.0));
    let below_y = anchor.bottom + 6.0;
    let tip_y = if below_y + tip_h + 6.0 <= canvas_h {
        below_y
    } else {
        (anchor.top - tip_h - 6.0).max(6.0)
    };

    let tip_r = rect_f(tip_x, tip_y, tip_w, tip_h);

    // Subtle elevation shadow
    let shadow_alpha = if theme.dark { 0.34 } else { 0.14 };
    fill_rounded_rect(
        rt,
        rect_f(tip_x - 1.0, tip_y + 2.0, tip_w + 2.0, tip_h + 2.0),
        6.0,
        rgba(0, 0, 0, shadow_alpha),
    );

    let bg = if theme.dark {
        rgba(44, 44, 44, 0.97)
    } else {
        rgba(255, 255, 255, 0.98)
    };
    let border = if theme.dark {
        rgba(255, 255, 255, 0.12)
    } else {
        rgba(0, 0, 0, 0.10)
    };
    fill_rounded_rect(rt, tip_r, 5.0, bg);
    stroke_rounded_rect(rt, tip_r, 5.0, border, 1.0);
    draw_text(
        rt,
        text,
        &d2d.fmt_caption,
        rect_f(
            tip_r.left + pad_x,
            tip_r.top,
            (tip_w - pad_x * 2.0 + 4.0).max(20.0),
            tip_h,
        ),
        theme.text_primary,
    );
}

pub fn draw_text(
    rt: &ID2D1HwndRenderTarget,
    text: &str,
    fmt: &IDWriteTextFormat,
    rect: D2D_RECT_F,
    color: D2D1_COLOR_F,
) {
    unsafe {
        if let Ok(brush) = rt.CreateSolidColorBrush(&color, None) {
            let wide: Vec<u16> = text.encode_utf16().collect();
            let brush_base: windows::Win32::Graphics::Direct2D::ID2D1Brush = brush.cast().unwrap();
            rt.DrawText(
                &wide,
                fmt,
                &rect,
                &brush_base,
                windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
}
