//! Whether Windows shows a screen in HDR, for the check of this PC. Capture
//! looks for itself, see lab/tone.h.
use windows_sys::Win32::{Devices::Display::*, Foundation::ERROR_SUCCESS};

/// The bits of DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO.
fn is_hdr(bits: u32) -> bool {
    let (enabled, wide_only) = (bits & 2 != 0, bits & 4 != 0);
    // Windows 11 can manage colours without HDR, which is harmless here.
    enabled && !wide_only
}
/// Whether any screen in use is in HDR mode.
pub fn hdr() -> bool {
    unsafe {
        let (mut paths, mut modes) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths, &mut modes)
            != ERROR_SUCCESS
        {
            return false;
        }
        let mut path: Vec<DISPLAYCONFIG_PATH_INFO> = vec![std::mem::zeroed(); paths as usize];
        let mut mode: Vec<DISPLAYCONFIG_MODE_INFO> = vec![std::mem::zeroed(); modes as usize];
        let found = QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut paths,
            path.as_mut_ptr(),
            &mut modes,
            mode.as_mut_ptr(),
            std::ptr::null_mut(),
        );
        if found != ERROR_SUCCESS {
            return false;
        }
        path.iter().take(paths as usize).any(|p| {
            let mut info: DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO = std::mem::zeroed();
            info.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO;
            info.header.size = size_of_val(&info) as u32;
            info.header.adapterId = p.targetInfo.adapterId;
            info.header.id = p.targetInfo.id;
            DisplayConfigGetDeviceInfo(&mut info.header) == 0 && is_hdr(info.Anonymous.value)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_real_hdr_counts() {
        // Supported but off, on, and colour management without HDR.
        assert_eq!(
            [0b0001, 0b0011, 0b0111, 0].map(is_hdr),
            [false, true, false, false]
        );
        // Asking must work on any PC, whatever the answer.
        println!("HDR on this PC: {}", hdr());
    }
}
