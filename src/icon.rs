use eframe::egui;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
    DeleteObject,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

/// Generates a minimal monochrome 32x32 RGBA mixer icon.
pub fn generate_rgba_icon() -> (Vec<u8>, u32, u32) {
    let size: u32 = 32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];

    for y in 0..size {
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;

            let dx = if x < 7 {
                7 - x
            } else if x > size - 8 {
                x - (size - 8)
            } else {
                0
            };
            let dy = if y < 7 {
                7 - y
            } else if y > size - 8 {
                y - (size - 8)
            } else {
                0
            };
            if dx * dx + dy * dy > 49 {
                continue;
            }

            // Matte neutral dark charcoal
            let mut r = 28u8;
            let mut g = 28u8;
            let mut b = 32u8;
            let a = 255u8;

            if x == 0 || x == size - 1 || y == 0 || y == size - 1 {
                r = 60;
                g = 60;
                b = 66;
            }

            // 3 crisp monochrome bars
            let bars: [(u32, u32, u32); 3] = [(7, 10, 14), (14, 17, 7), (21, 24, 18)];
            for (bx0, bx1, level_y) in bars {
                if x >= bx0 && x <= bx1 && y >= 6 && y <= 25 {
                    if y >= level_y {
                        r = 232;
                        g = 232;
                        b = 236;
                    } else {
                        r = 62;
                        g = 62;
                        b = 68;
                    }
                }
            }

            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = a;
        }
    }

    (rgba, size, size)
}

/// Creates a native Win32 HICON (with full alpha transparency) for the system tray.
pub fn create_win32_hicon() -> Result<HICON, String> {
    let (rgba, width, height) = generate_rgba_icon();
    let w = width as i32;
    let h = height as i32;

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    unsafe {
        let mut bits_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let hbm_color = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
            .map_err(|e| format!("CreateDIBSection hatası: {e}"))?;

        if bits_ptr.is_null() {
            let _ = DeleteObject(hbm_color.into());
            return Err("DIB bellek adresi alınamadı".to_string());
        }

        // Convert RGBA -> premultiplied/straight BGRA
        let dst = std::slice::from_raw_parts_mut(bits_ptr as *mut u8, (width * height * 4) as usize);
        for chunk_idx in 0..(width * height) as usize {
            let i = chunk_idx * 4;
            dst[i] = rgba[i + 2];     // B
            dst[i + 1] = rgba[i + 1]; // G
            dst[i + 2] = rgba[i];     // R
            dst[i + 3] = rgba[i + 3]; // A
        }

        let mask_bytes = vec![0u8; ((width * height) / 8) as usize];
        let hbm_mask = CreateBitmap(w, h, 1, 1, Some(mask_bytes.as_ptr() as *const _));

        let info = ICONINFO {
            fIcon: true.into(),
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: hbm_mask,
            hbmColor: hbm_color,
        };

        let icon = CreateIconIndirect(&info);

        let _ = DeleteObject(hbm_color.into());
        let _ = DeleteObject(hbm_mask.into());

        icon.map_err(|e| format!("CreateIconIndirect hatası: {e}"))
    }
}

pub fn build_egui_window_icon() -> egui::IconData {
    let (rgba, width, height) = generate_rgba_icon();
    egui::IconData {
        rgba,
        width,
        height,
    }
}
