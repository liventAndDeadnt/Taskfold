use std::fs;
use std::path::{Path, PathBuf};
use windows::core::HSTRING;
use windows::Win32::Foundation::{HGLOBAL, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapEncoderNoCache,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, GetHGlobalFromStream};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON,
    SHGFI_LARGEICON, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};

/// Raw 32-bit BGRA image (straight or premultiplied alpha, top-down rows).
#[derive(Clone)]
pub struct BgraImage {
    pub width: u32,
    pub height: u32,
    /// BGRA bytes, length = width * height * 4 (straight alpha for compositing/encoding).
    pub data: Vec<u8>,
}

impl BgraImage {
    pub fn blank(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: vec![0u8; (width * height * 4) as usize],
        }
    }

    /// Converts straight-alpha BGRA to premultiplied BGRA (required by Direct2D `D2D1_ALPHA_MODE_PREMULTIPLIED`).
    pub fn to_premultiplied(&self) -> Vec<u8> {
        let mut out = self.data.clone();
        for px in out.as_chunks_mut::<4>().0 {
            let a = px[3] as u32;
            if a == 0 {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
            } else if a < 255 {
                px[0] = ((px[0] as u32 * a + 127) / 255) as u8;
                px[1] = ((px[1] as u32 * a + 127) / 255) as u8;
                px[2] = ((px[2] as u32 * a + 127) / 255) as u8;
            }
        }
        out
    }

    /// High-quality area-averaged downscale / bilinear resize (premultiplied space to avoid dark halos).
    pub fn resize(&self, dst_w: u32, dst_h: u32) -> BgraImage {
        if self.width == dst_w && self.height == dst_h {
            return self.clone();
        }
        if self.width == 0 || self.height == 0 || dst_w == 0 || dst_h == 0 {
            return BgraImage::blank(dst_w, dst_h);
        }

        let mut out = vec![0u8; (dst_w * dst_h * 4) as usize];
        let sx = self.width as f32 / dst_w as f32;
        let sy = self.height as f32 / dst_h as f32;

        for dy in 0..dst_h {
            let y0 = dy as f32 * sy;
            let y1 = ((dy + 1) as f32 * sy).min(self.height as f32);
            let iy0 = y0.floor() as u32;
            let iy1 = (y1.ceil() as u32).min(self.height).max(iy0 + 1);

            for dx in 0..dst_w {
                let x0 = dx as f32 * sx;
                let x1 = ((dx + 1) as f32 * sx).min(self.width as f32);
                let ix0 = x0.floor() as u32;
                let ix1 = (x1.ceil() as u32).min(self.width).max(ix0 + 1);

                let mut pb = 0.0f32;
                let mut pg = 0.0f32;
                let mut pr = 0.0f32;
                let mut pa = 0.0f32;
                let mut weight_sum = 0.0f32;

                for sy_i in iy0..iy1 {
                    let wy = ((sy_i + 1) as f32).min(y1) - (sy_i as f32).max(y0);
                    let wy = wy.max(0.0);
                    for sx_i in ix0..ix1 {
                        let wx = ((sx_i + 1) as f32).min(x1) - (sx_i as f32).max(x0);
                        let w = wx.max(0.0) * wy;
                        if w <= 0.0 {
                            continue;
                        }
                        let idx = ((sy_i * self.width + sx_i) * 4) as usize;
                        let a = self.data[idx + 3] as f32 / 255.0;
                        pb += self.data[idx] as f32 * a * w;
                        pg += self.data[idx + 1] as f32 * a * w;
                        pr += self.data[idx + 2] as f32 * a * w;
                        pa += a * w;
                        weight_sum += w;
                    }
                }

                let dst_idx = ((dy * dst_w + dx) * 4) as usize;
                if weight_sum > 0.0 && pa > 1e-6 {
                    let a_norm = (pa / weight_sum).clamp(0.0, 1.0);
                    out[dst_idx] = (pb / pa).round().clamp(0.0, 255.0) as u8;
                    out[dst_idx + 1] = (pg / pa).round().clamp(0.0, 255.0) as u8;
                    out[dst_idx + 2] = (pr / pa).round().clamp(0.0, 255.0) as u8;
                    out[dst_idx + 3] = (a_norm * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
        }

        BgraImage {
            width: dst_w,
            height: dst_h,
            data: out,
        }
    }

    /// Alpha-blends `src` onto `self` at `(ox, oy)` using Porter-Duff Source-Over.
    pub fn blit_over(&mut self, src: &BgraImage, ox: i32, oy: i32) {
        for sy in 0..src.height as i32 {
            let dy = oy + sy;
            if dy < 0 || dy >= self.height as i32 {
                continue;
            }
            for sx in 0..src.width as i32 {
                let dx = ox + sx;
                if dx < 0 || dx >= self.width as i32 {
                    continue;
                }
                let s_idx = ((sy as u32 * src.width + sx as u32) * 4) as usize;
                let sa = src.data[s_idx + 3] as f32 / 255.0;
                if sa <= 0.001 {
                    continue;
                }
                let d_idx = ((dy as u32 * self.width + dx as u32) * 4) as usize;
                let da = self.data[d_idx + 3] as f32 / 255.0;
                let out_a = sa + da * (1.0 - sa);
                if out_a <= 0.001 {
                    continue;
                }
                for c in 0..3 {
                    let sc = src.data[s_idx + c] as f32;
                    let dc = self.data[d_idx + c] as f32;
                    let val = (sc * sa + dc * da * (1.0 - sa)) / out_a;
                    self.data[d_idx + c] = val.round().clamp(0.0, 255.0) as u8;
                }
                self.data[d_idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Extracts a high-resolution 32-bit BGRA icon from `.exe`, `.lnk`, `.url`, folder, image file,
/// or `shell:AppsFolder\<AUMID>` UWP app.
pub fn extract_app_icon(target: &str, custom_icon: &str, size: u32) -> BgraImage {
    if !custom_icon.is_empty() {
        if let Some(img) = load_image_via_wic(custom_icon, size) {
            return img;
        }
    }

    // Modern Shell API handles .exe, .lnk, folders, AND shell:AppsFolder\<AUMID> UWP/MSIX apps!
    if let Some(img) = extract_via_shell_item_factory(target, size as i32) {
        return img;
    }

    // Fallback to classic SHGetFileInfoW
    if let Some(img) = extract_via_shgetfileinfo(target) {
        return img.resize(size, size);
    }

    // Final fallback: clean Fluent placeholder badge
    generate_fallback_badge(size)
}

fn extract_via_shell_item_factory(path: &str, size: i32) -> Option<BgraImage> {
    unsafe {
        let wide = HSTRING::from(path);
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&wide, None).ok()?;

        // UWP apps sometimes need default flags (without ICONONLY) to get their proper Store logo
        let flags = if path.starts_with("shell:") {
            SIIGBF_BIGGERSIZEOK
        } else {
            SIIGBF_BIGGERSIZEOK | SIIGBF_ICONONLY
        };

        let hbmp = factory
            .GetImage(SIZE { cx: size, cy: size }, flags)
            .or_else(|_| factory.GetImage(SIZE { cx: size, cy: size }, SIIGBF_BIGGERSIZEOK))
            .ok()?;

        let img = hbitmap_to_bgra(hbmp, None);
        let _ = DeleteObject(hbmp);
        img
    }
}

fn extract_via_shgetfileinfo(path: &str) -> Option<BgraImage> {
    unsafe {
        let wide = HSTRING::from(path);
        let mut sfi = SHFILEINFOW::default();
        let res = SHGetFileInfoW(
            &wide,
            windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut sfi),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if res == 0 || sfi.hIcon.is_invalid() {
            return None;
        }
        let mut ii = ICONINFO::default();
        let img = if GetIconInfo(sfi.hIcon, &mut ii).is_ok() {
            let mask = if !ii.hbmMask.is_invalid() {
                Some(ii.hbmMask)
            } else {
                None
            };
            let extracted = if !ii.hbmColor.is_invalid() {
                hbitmap_to_bgra(ii.hbmColor, mask)
            } else {
                None
            };
            if !ii.hbmColor.is_invalid() {
                let _ = DeleteObject(ii.hbmColor);
            }
            if !ii.hbmMask.is_invalid() {
                let _ = DeleteObject(ii.hbmMask);
            }
            extracted
        } else {
            None
        };
        let _ = DestroyIcon(sfi.hIcon);
        img
    }
}

unsafe fn hbitmap_to_bgra(hbmp: HBITMAP, hbm_mask: Option<HBITMAP>) -> Option<BgraImage> {
    let mut bm = BITMAP::default();
    if GetObjectW(
        hbmp,
        std::mem::size_of::<BITMAP>() as i32,
        Some(&mut bm as *mut _ as *mut _),
    ) == 0
    {
        return None;
    }

    let w = bm.bmWidth.max(0) as u32;
    let h = bm.bmHeight.max(0) as u32;
    if w == 0 || h == 0 {
        return None;
    }

    let hdc = CreateCompatibleDC(None);
    if hdc.is_invalid() {
        return None;
    }

    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut data = vec![0u8; (w * h * 4) as usize];
    let lines = GetDIBits(
        hdc,
        hbmp,
        0,
        h,
        Some(data.as_mut_ptr() as *mut _),
        &mut bmi,
        DIB_RGB_COLORS,
    );

    if lines == 0 {
        let _ = DeleteDC(hdc);
        return None;
    }

    // Legacy 24-bit/non-alpha icons sometimes come back with alpha=0 everywhere.
    let any_alpha = data.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
    if !any_alpha {
        if let Some(mask_bmp) = hbm_mask {
            let mut mask_data = vec![0u8; (w * h * 4) as usize];
            let m_lines = GetDIBits(
                hdc,
                mask_bmp,
                0,
                h,
                Some(mask_data.as_mut_ptr() as *mut _),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            if m_lines > 0 {
                for (px, mpx) in data
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(mask_data.as_chunks::<4>().0.iter())
                {
                    // In icon AND mask, white (0xFF) = transparent, black (0x00) = opaque
                    px[3] = if mpx[0] > 128 { 0 } else { 255 };
                }
            } else {
                for px in data.as_chunks_mut::<4>().0 {
                    if px[0] != 0 || px[1] != 0 || px[2] != 0 {
                        px[3] = 255;
                    }
                }
            }
        } else {
            for px in data.as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }
    }

    let _ = DeleteDC(hdc);
    Some(BgraImage {
        width: w,
        height: h,
        data,
    })
}

fn load_image_via_wic(path: &str, size: u32) -> Option<BgraImage> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let decoder = factory
            .CreateDecoderFromFilename(
                &HSTRING::from(path),
                None,
                windows::Win32::Foundation::GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let converter = factory.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;

        let mut w = 0u32;
        let mut h = 0u32;
        converter.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 {
            return None;
        }
        let stride = w * 4;
        let mut data = vec![0u8; (stride * h) as usize];
        converter
            .CopyPixels(std::ptr::null(), stride, &mut data)
            .ok()?;
        let img = BgraImage {
            width: w,
            height: h,
            data,
        };
        Some(img.resize(size, size))
    }
}

/// Generates a clean, native Windows 11-style rounded-square folder collage icon (2x2 or 3x3).
pub fn render_folder_collage(app_icons: &[BgraImage], grid_dim: u32) -> BgraImage {
    let size = 256u32;
    let grid = if grid_dim >= 3 { 3 } else { 2 };
    let mut canvas = BgraImage::blank(size, size);

    // Draw a subtle, crisp Windows 11 glass-tile rounded square background so the folder is instantly legible
    // on both Dark and Light Windows 11 taskbars.
    draw_rounded_tile_bg(&mut canvas, 10.0, 10.0, 236.0, 236.0, 44.0);

    let max_items = (grid * grid) as usize;
    let count = app_icons.len().min(max_items);

    if count == 0 {
        // Draw 4 subtle mini-squares to represent an empty folder
        let pad = 42.0;
        let gap = 24.0;
        let cell = (size as f32 - pad * 2.0 - gap) / 2.0;
        for idx in 0..4 {
            let r = (idx / 2) as f32;
            let c = (idx % 2) as f32;
            let x = pad + c * (cell + gap);
            let y = pad + r * (cell + gap);
            draw_filled_rounded_rect(&mut canvas, x, y, cell, cell, 16.0, [255, 255, 255, 58]);
        }
        return canvas;
    }

    let pad = if grid == 2 { 34u32 } else { 28u32 };
    let gap = if grid == 2 { 16u32 } else { 10u32 };
    let cell = (size - pad * 2 - gap * (grid - 1)) / grid;

    for (i, icon) in app_icons.iter().take(count).enumerate() {
        let row = (i as u32) / grid;
        let col = (i as u32) % grid;
        let x = (pad + col * (cell + gap)) as i32;
        let y = (pad + row * (cell + gap)) as i32;
        let scaled = icon.resize(cell, cell);
        canvas.blit_over(&scaled, x, y);
    }

    canvas
}

fn draw_rounded_tile_bg(img: &mut BgraImage, x: f32, y: f32, w: f32, h: f32, r: f32) {
    // Neutral frosted dark-charcoal Windows 11 folder tile with a subtle specular rim
    // so colorful app icons stay legible on both dark and light taskbars.
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let hw = w * 0.5 - r;
    let hh = h * 0.5 - r;

    for py in 0..img.height {
        for px in 0..img.width {
            let dx = (px as f32 + 0.5 - cx).abs() - hw;
            let dy = (py as f32 + 0.5 - cy).abs() - hh;
            let dist = (dx.max(0.0).hypot(dy.max(0.0))) + dx.max(dy).min(0.0) - r;

            if dist <= 1.0 {
                let coverage = (0.5 - dist).clamp(0.0, 1.0);
                let t = ((py as f32 - y) / h).clamp(0.0, 1.0);
                // Calm neutral slate-charcoal (#2F3136 top -> #232529 bottom)
                let mut b = (41.0 + (1.0 - t) * 13.0) as u8;
                let mut g = (37.0 + (1.0 - t) * 12.0) as u8;
                let mut rr = (35.0 + (1.0 - t) * 12.0) as u8;
                let mut a = (232.0 * coverage) as u8;

                // Subtle 4px frosted glass rim highlight
                if dist > -4.0 {
                    let rim = ((dist + 4.0) / 4.0).clamp(0.0, 1.0);
                    let top_boost = 0.24 + (1.0 - t) * 0.10;
                    b = (b as f32 + (255.0 - b as f32) * rim * top_boost) as u8;
                    g = (g as f32 + (255.0 - g as f32) * rim * top_boost) as u8;
                    rr = (rr as f32 + (255.0 - rr as f32) * rim * top_boost) as u8;
                    a = ((240.0 * coverage).min(255.0)) as u8;
                }

                let idx = ((py * img.width + px) * 4) as usize;
                img.data[idx] = b;
                img.data[idx + 1] = g;
                img.data[idx + 2] = rr;
                img.data[idx + 3] = a;
            }
        }
    }
}

fn draw_filled_rounded_rect(
    img: &mut BgraImage,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    bgra: [u8; 4],
) {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let hw = w * 0.5 - r;
    let hh = h * 0.5 - r;

    let min_x = (x.floor() as i32 - 1).max(0) as u32;
    let max_x = ((x + w).ceil() as u32 + 1).min(img.width);
    let min_y = (y.floor() as i32 - 1).max(0) as u32;
    let max_y = ((y + h).ceil() as u32 + 1).min(img.height);

    for py in min_y..max_y {
        for px in min_x..max_x {
            let dx = (px as f32 + 0.5 - cx).abs() - hw;
            let dy = (py as f32 + 0.5 - cy).abs() - hh;
            let dist = (dx.max(0.0).hypot(dy.max(0.0))) + dx.max(dy).min(0.0) - r;
            if dist <= 1.0 {
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                let sa = (bgra[3] as f32 / 255.0) * cov;
                let idx = ((py * img.width + px) * 4) as usize;
                let da = img.data[idx + 3] as f32 / 255.0;
                let out_a = sa + da * (1.0 - sa);
                if out_a > 0.001 {
                    for c in 0..3 {
                        let val = (bgra[c] as f32 * sa
                            + img.data[idx + c] as f32 * da * (1.0 - sa))
                            / out_a;
                        img.data[idx + c] = val.round().clamp(0.0, 255.0) as u8;
                    }
                    img.data[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}

pub fn generate_fallback_badge(size: u32) -> BgraImage {
    let mut img = BgraImage::blank(size, size);
    let m = size as f32 * 0.1;
    let s = size as f32 * 0.8;
    draw_filled_rounded_rect(
        &mut img,
        m,
        m,
        s,
        s,
        size as f32 * 0.22,
        [110, 104, 98, 225],
    );
    img
}

/// Encodes a BGRA image to PNG bytes using Windows' built-in WIC (0 KB external crate bloat).
fn encode_png_wic(img: &BgraImage) -> Option<Vec<u8>> {
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true).ok()?;
        let encoder = factory
            .CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())
            .ok()?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache).ok()?;

        let mut frame = None;
        let mut props = None;
        encoder.CreateNewFrame(&mut frame, &mut props).ok()?;
        let frame = frame?;
        frame.Initialize(props.as_ref()).ok()?;
        frame.SetSize(img.width, img.height).ok()?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut fmt).ok()?;
        frame
            .WritePixels(img.height, img.width * 4, &img.data)
            .ok()?;
        frame.Commit().ok()?;
        encoder.Commit().ok()?;

        let hglobal = GetHGlobalFromStream(&stream).ok()?;
        let size = GlobalSize(hglobal);
        if size == 0 {
            return None;
        }
        let ptr = GlobalLock(hglobal) as *const u8;
        if ptr.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(ptr, size).to_vec();
        let _ = GlobalUnlock(hglobal);
        Some(bytes)
    }
}

/// Writes a crisp multi-resolution `.ico` file (256, 64, 48, 32, 16 px) using PNG-in-ICO frames.
pub fn write_ico_file(master_256: &BgraImage, dest: &Path) -> Result<(), String> {
    let sizes = [256u32, 64, 48, 32, 16];
    let mut frames: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());

    for &sz in &sizes {
        let resized = master_256.resize(sz, sz);
        let png =
            encode_png_wic(&resized).ok_or_else(|| format!("WIC PNG encode failed ({sz}px)"))?;
        frames.push((sz, png));
    }

    let count = frames.len() as u16;
    let mut out = Vec::new();
    // ICONDIR header (6 bytes)
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = 1 (ICO)
    out.extend_from_slice(&count.to_le_bytes());

    let mut offset = 6u32 + (frames.len() as u32) * 16u32;
    for &(sz, ref png) in &frames {
        let dim = if sz >= 256 { 0u8 } else { sz as u8 };
        out.push(dim); // width
        out.push(dim); // height
        out.push(0); // color palette
        out.push(0); // reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bpp
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }

    for (_, png) in frames {
        out.extend_from_slice(&png);
    }

    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(dest, out).map_err(|e| format!("write ico failed: {e}"))
}

/// Regenerates the folder's `.ico` file (cleaning up old revision `.ico` files to bust Windows icon cache)
/// and returns the new `.ico` path.
pub fn rebuild_group_icon(group: &mut crate::config::FolderGroup) -> Result<PathBuf, String> {
    let dir = crate::config::icons_dir();
    // Remove previous revision icons for this group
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

    group.icon_rev = group.icon_rev.wrapping_add(1).max(1);
    let max_icons = (group.icon_grid.clamp(2, 3) * group.icon_grid.clamp(2, 3)) as usize;
    let app_icons: Vec<BgraImage> = group
        .apps
        .iter()
        .take(max_icons)
        .map(|a| extract_app_icon(&a.target, &a.custom_icon, 128))
        .collect();

    let collage = render_folder_collage(&app_icons, group.icon_grid);
    let ico_path = dir.join(group.icon_filename());
    write_ico_file(&collage, &ico_path)?;
    Ok(ico_path)
}
