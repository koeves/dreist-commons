use crate::MouseCursor;
use winapi::{
    shared::ntdef::LPCWSTR,
    um::winuser::{
        IDC_APPSTARTING, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_HELP, IDC_IBEAM, IDC_NO, IDC_SIZEALL,
        IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, IDC_WAIT,
    },
};

pub fn cursor_to_lpcwstr(cursor: MouseCursor) -> LPCWSTR {
    match cursor {
        MouseCursor::Default => IDC_ARROW,
        MouseCursor::Hand => IDC_HAND,
        MouseCursor::HandGrabbing => IDC_SIZEALL,
        MouseCursor::Help => IDC_HELP,
        // an empty LPCWSTR results in the cursor being hidden
        MouseCursor::Hidden => std::ptr::null(),

        MouseCursor::Text => IDC_IBEAM,
        MouseCursor::VerticalText => IDC_IBEAM,

        MouseCursor::Working => IDC_WAIT,
        MouseCursor::PtrWorking => IDC_APPSTARTING,

        MouseCursor::NotAllowed => IDC_NO,
        MouseCursor::PtrNotAllowed => IDC_NO,

        MouseCursor::ZoomIn => IDC_ARROW,
        MouseCursor::ZoomOut => IDC_ARROW,

        MouseCursor::Alias => IDC_ARROW,
        MouseCursor::Copy => IDC_ARROW,
        MouseCursor::Move => IDC_SIZEALL,
        MouseCursor::AllScroll => IDC_SIZEALL,
        MouseCursor::Cell => IDC_CROSS,
        MouseCursor::Crosshair => IDC_CROSS,

        MouseCursor::EResize => IDC_SIZEWE,
        MouseCursor::NResize => IDC_SIZENS,
        MouseCursor::NeResize => IDC_SIZENESW,
        MouseCursor::NwResize => IDC_SIZENWSE,
        MouseCursor::SResize => IDC_SIZENS,
        MouseCursor::SeResize => IDC_SIZENWSE,
        MouseCursor::SwResize => IDC_SIZENESW,
        MouseCursor::WResize => IDC_SIZEWE,
        MouseCursor::EwResize => IDC_SIZEWE,
        MouseCursor::NsResize => IDC_SIZENS,
        MouseCursor::NwseResize => IDC_SIZENWSE,
        MouseCursor::NeswResize => IDC_SIZENESW,

        MouseCursor::ColResize => IDC_SIZEWE,
        MouseCursor::RowResize => IDC_SIZENS,
    }
}

/// A cursor made from straight-alpha RGBA pixels, kept for the process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageCursor(pub(crate) winapi::shared::windef::HCURSOR);

impl ImageCursor {
    /// `rgba` is `width` × `height` straight-alpha pixels, rows top to
    /// bottom; `hot` is the hot spot in pixels.
    pub fn from_rgba(width: u32, height: u32, rgba: &[u8], hot: (u32, u32)) -> Option<ImageCursor> {
        use std::ptr::null_mut;
        use winapi::shared::minwindef::FALSE;
        use winapi::um::wingdi::{
            CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPV5HEADER, BI_BITFIELDS,
            DIB_RGB_COLORS,
        };
        use winapi::um::winuser::{CreateIconIndirect, GetDC, ReleaseDC, ICONINFO};
        let n = width as usize * height as usize * 4;
        if width == 0 || height == 0 || rgba.len() < n {
            return None;
        }
        unsafe {
            let mut bi: BITMAPV5HEADER = std::mem::zeroed();
            bi.bV5Size = std::mem::size_of::<BITMAPV5HEADER>() as u32;
            bi.bV5Width = width as i32;
            bi.bV5Height = -(height as i32);
            bi.bV5Planes = 1;
            bi.bV5BitCount = 32;
            bi.bV5Compression = BI_BITFIELDS;
            bi.bV5RedMask = 0x00ff_0000;
            bi.bV5GreenMask = 0x0000_ff00;
            bi.bV5BlueMask = 0x0000_00ff;
            bi.bV5AlphaMask = 0xff00_0000;
            let dc = GetDC(null_mut());
            let mut bits: *mut winapi::ctypes::c_void = null_mut();
            let colour = CreateDIBSection(
                dc,
                &bi as *const BITMAPV5HEADER as *const BITMAPINFO,
                DIB_RGB_COLORS,
                &mut bits,
                null_mut(),
                0,
            );
            ReleaseDC(null_mut(), dc);
            if colour.is_null() || bits.is_null() {
                return None;
            }
            let dst = std::slice::from_raw_parts_mut(bits as *mut u8, n);
            for (d, s) in dst.chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
                d.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
            }
            // The 1 bpp mask, rows padded to 16 bits; the colour's alpha
            // decides what shows.
            let mask_bits = vec![0u8; (width as usize).div_ceil(16) * 2 * height as usize];
            let mask = CreateBitmap(width as i32, height as i32, 1, 1, mask_bits.as_ptr() as *const _);
            let mut info = ICONINFO {
                fIcon: FALSE,
                xHotspot: hot.0.min(width - 1),
                yHotspot: hot.1.min(height - 1),
                hbmMask: mask,
                hbmColor: colour,
            };
            let cursor = CreateIconIndirect(&mut info);
            DeleteObject(colour as *mut _);
            if !mask.is_null() {
                DeleteObject(mask as *mut _);
            }
            (!cursor.is_null()).then_some(ImageCursor(cursor))
        }
    }
}
