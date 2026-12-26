//! Reads the state of HDR on the displays, which needs version 24H2 of Windows 11.

#[cfg(windows)]
pub use windows::sdr_white;

#[cfg(not(windows))]
pub fn sdr_white(_: &winit::window::Window) -> Option<f32> {
    None
}

#[cfg(windows)]
mod windows {
    use windows_sys::Win32::Devices::Display::{
        DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
        DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
        DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_DEVICE_INFO_TYPE, DISPLAYCONFIG_MODE_INFO,
        DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
        QDC_ONLY_ACTIVE_PATHS,
    };
    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, LUID};
    use winit::window::Window;

    // windows-sys does not have these yet, nor the structure below. They come from wingdi.h in version 10.0.26100 of
    // the Windows SDK.
    const GET_ADVANCED_COLOR_INFO_2: DISPLAYCONFIG_DEVICE_INFO_TYPE = 15;
    const COLOR_MODE_HDR: i32 = 2;

    /// `DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2`
    #[repr(C)]
    #[derive(Default)]
    struct AdvancedColorInfo {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
        flags: u32,
        color_encoding: i32,
        bits_per_channel: u32,
        color_mode: i32,
    }

    /// Returns the header of a structure of type `T`, which tells Windows what it is and what it is about.
    fn header<T>(
        kind: DISPLAYCONFIG_DEVICE_INFO_TYPE,
        adapter: LUID,
        id: u32,
    ) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
        let size = size_of::<T>() as u32;
        DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: kind, size, adapterId: adapter, id }
    }

    /// Returns the luminance of white in SDR windows on the display of a window, in cd/m², if that display is in HDR.
    /// The user can change it in the settings of Windows.
    pub fn sdr_white(window: &Window) -> Option<f32> {
        let name = window.current_monitor()?.name()?;
        let (mut path_count, mut mode_count) = (0, 0);
        let (mut paths, mut modes);
        // SAFETY: The arrays have the sizes that Windows is told.
        unsafe {
            GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count);
            paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
            modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
            let result = QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                std::ptr::null_mut(),
            );
            if result != ERROR_SUCCESS {
                return None;
            }
        }
        let is_shown = |path: &&DISPLAYCONFIG_PATH_INFO| {
            let kind = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            let (adapter, id) = (path.sourceInfo.adapterId, path.sourceInfo.id);
            let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: header::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(kind, adapter, id),
                ..Default::default()
            };
            // SAFETY: The header gives the size of the structure.
            unsafe { DisplayConfigGetDeviceInfo(&mut source.header) };
            String::from_utf16_lossy(&source.viewGdiDeviceName).trim_end_matches('\0') == name
        };
        let target = paths[..path_count as usize].iter().find(is_shown)?.targetInfo;

        let (adapter, id) = (target.adapterId, target.id);
        let mut color = AdvancedColorInfo {
            header: header::<AdvancedColorInfo>(GET_ADVANCED_COLOR_INFO_2, adapter, id),
            ..Default::default()
        };
        let kind = DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL;
        let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL {
            header: header::<DISPLAYCONFIG_SDR_WHITE_LEVEL>(kind, adapter, id),
            ..Default::default()
        };
        // SAFETY: The headers give the sizes of the structures.
        let results = unsafe {
            [&mut color.header, &mut white.header].map(|header| DisplayConfigGetDeviceInfo(header))
        };
        // The level of white is in thousandths of 80 cd/m².
        (results == [0; 2] && color.color_mode == COLOR_MODE_HDR)
            .then_some(white.SDRWhiteLevel as f32 / 1000.0 * 80.0)
    }
}
