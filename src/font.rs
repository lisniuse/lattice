use std::{ptr::null_mut, sync::OnceLock};
use windows_sys::Win32::{Foundation::LPARAM, Graphics::Gdi::*};

#[derive(Clone, Copy)]
pub enum Role {
    Heading,
    Regular,
    Small,
    Symbol,
}

impl Role {
    pub fn size(self) -> i32 {
        match self {
            Self::Heading => 22,
            Self::Regular => 15,
            Self::Small => 13,
            Self::Symbol => 18,
        }
    }

    pub fn weight(self) -> i32 {
        match self {
            Self::Heading => 600,
            _ => 400,
        }
    }
}

pub fn create(size: i32, weight: i32, quality: u8) -> HFONT {
    unsafe {
        CreateFontW(
            -size,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            quality as u32,
            DEFAULT_PITCH as u32,
            face().as_ptr(),
        )
    }
}

pub fn face() -> &'static [u16] {
    static FACE: OnceLock<Vec<u16>> = OnceLock::new();
    FACE.get_or_init(preferred_face)
}

// Match the family order used by Claude Code Panel. See THIRD_PARTY_NOTICES.txt.
fn preferred_face() -> Vec<u16> {
    unsafe extern "system" fn found_font(
        _: *const LOGFONTW,
        _: *const TEXTMETRICW,
        _: u32,
        found: LPARAM,
    ) -> i32 {
        unsafe { *(found as *mut bool) = true };
        0
    }

    let dc = unsafe { GetDC(null_mut()) };
    let mut face = "Microsoft YaHei";
    if !dc.is_null() {
        for candidate in [
            "Source Han Sans SC",
            "Source Han Sans CN",
            "思源黑体 SC",
            "思源黑体 CN",
            "思源黑体",
            "Source Han Sans",
        ] {
            let mut request = LOGFONTW {
                lfCharSet: DEFAULT_CHARSET,
                ..Default::default()
            };
            for (character, slot) in candidate.encode_utf16().zip(&mut request.lfFaceName) {
                *slot = character;
            }
            let mut found = false;
            unsafe {
                EnumFontFamiliesExW(
                    dc,
                    &request,
                    Some(found_font),
                    (&raw mut found) as LPARAM,
                    0,
                )
            };
            if found {
                face = candidate;
                break;
            }
        }
        unsafe { ReleaseDC(null_mut(), dc) };
    }
    face.encode_utf16().chain([0]).collect()
}
