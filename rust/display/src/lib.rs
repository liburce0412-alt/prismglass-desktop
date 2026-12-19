mod backlight;
pub mod chrome;
#[cfg(windows)]
pub mod rounded;

pub use backlight::{
    BacklightProtocol, BacklightReading, backlight_target, read_backlight, set_backlight,
};

use serde::Serialize;
use std::{io, mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Devices::Display::*,
    Foundation::{ERROR_INSUFFICIENT_BUFFER, LUID},
};

#[derive(Default, Clone)]
pub struct Topology {
    pub paths: Vec<DISPLAYCONFIG_PATH_INFO>,
    pub modes: Vec<DISPLAYCONFIG_MODE_INFO>,
}

fn check(code: i32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code))
    }
}

pub fn query_topology(flags: u32) -> io::Result<Topology> {
    for _ in 0..3 {
        let (mut paths, mut modes) = (0, 0);
        check(unsafe { GetDisplayConfigBufferSizes(flags, &mut paths, &mut modes) } as i32)?;
        if paths > 512 || modes > 1024 {
            return Err(io::Error::other("显示拓扑超出支持的范围"));
        }
        let mut result = Topology {
            paths: vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize],
            modes: vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize],
        };
        let code = unsafe {
            QueryDisplayConfig(
                flags,
                &mut paths,
                result.paths.as_mut_ptr(),
                &mut modes,
                result.modes.as_mut_ptr(),
                null_mut(),
            )
        };
        if code == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        check(code as i32)?;
        result.paths.truncate(paths as usize);
        result.modes.truncate(modes as usize);
        return Ok(result);
    }
    Err(io::Error::other("显示器正在切换，请稍后重试"))
}

fn header<T>(kind: i32, adapter: LUID, id: u32) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: kind,
        size: size_of::<T>() as u32,
        adapterId: adapter,
        id,
    }
}

fn decode(value: &[u16]) -> String {
    let length = value
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(value.len());
    String::from_utf16_lossy(&value[..length])
}

pub fn source_name(path: &DISPLAYCONFIG_PATH_INFO) -> io::Result<String> {
    let source = path.sourceInfo;
    let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
        header: header::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(
            DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            source.adapterId,
            source.id,
        ),
        ..Default::default()
    };
    check(unsafe { DisplayConfigGetDeviceInfo(&mut name.header) })?;
    Ok(decode(&name.viewGdiDeviceName))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayTarget {
    pub source: String,
    pub path: String,
    pub name: String,
    pub integrated: bool,
    pub physical: bool,
    adapter: (u32, i32),
    target: u32,
}

/// A cloned source cannot present on the internal panel without also appearing on its mirror.
pub fn is_independent_internal(id: &str, targets: &[DisplayTarget]) -> bool {
    targets.iter().any(|target| {
        (id.eq_ignore_ascii_case(&target.path) || id.eq_ignore_ascii_case(&target.source))
            && independent_internal(target, targets)
    })
}

fn independent_internal(target: &DisplayTarget, targets: &[DisplayTarget]) -> bool {
    target.integrated
        && target.physical
        && targets
            .iter()
            .filter(|other| other.source.eq_ignore_ascii_case(&target.source))
            .count()
            == 1
}

/// Returns the target adapter's LUID as (low, high) for a single internal rendering surface.
pub fn internal_render_adapter(targets: &[DisplayTarget], internal_only: bool) -> Option<(u32, i32)> {
    if !internal_only && targets.len() != 1 {
        return None;
    }
    let mut eligible = targets
        .iter()
        .filter(|target| independent_internal(target, targets));
    let selected = eligible.next()?;
    eligible.next().is_none().then_some(selected.adapter)
}

#[cfg(test)]
mod monitor_scope_tests {
    use super::*;
    #[test]
    fn internal_only_ignores_external_clones_and_inactive_paths() {
        let panel = DisplayTarget {
            source: "screen-1".into(),
            path: "edp".into(),
            name: "internal".into(),
            integrated: true,
            physical: true,
            adapter: (1, 0),
            target: 1,
        };
        let external = DisplayTarget {
            source: "screen-2".into(),
            path: "hdmi".into(),
            integrated: false,
            target: 2,
            ..panel.clone()
        };
        let extended = [panel.clone(), external.clone()];
        assert!(is_independent_internal("EDP", &extended));
        assert!(is_independent_internal("SCREEN-1", &extended));
        assert!(!is_independent_internal("hdmi", &extended));
        assert!(!is_independent_internal("edp", &[]));
        let clone = DisplayTarget {
            source: panel.source.clone(),
            ..external
        };
        assert!(!is_independent_internal("edp", &[panel, clone]));
    }

    #[test]
    fn rendering_adapter_requires_one_scoped_physical_panel() {
        let panel = DisplayTarget {
            source: "screen-1".into(),
            path: "edp-1".into(),
            name: "internal".into(),
            integrated: true,
            physical: true,
            adapter: (12, 3),
            target: 1,
        };
        let external = DisplayTarget {
            source: "screen-2".into(),
            path: "hdmi".into(),
            integrated: false,
            adapter: (22, 5),
            target: 2,
            ..panel.clone()
        };
        let extended = [panel.clone(), external.clone()];
        assert_eq!(internal_render_adapter(std::slice::from_ref(&panel), false), Some((12, 3)));
        assert_eq!(internal_render_adapter(&extended, true), Some((12, 3)));
        assert_eq!(internal_render_adapter(&extended, false), None);
        assert_eq!(internal_render_adapter(std::slice::from_ref(&external), true), None);

        let clone = DisplayTarget { source: panel.source.clone(), ..external.clone() };
        let second_panel = DisplayTarget { integrated: true, ..external };
        assert_eq!(internal_render_adapter(&[panel.clone(), clone.clone()], true), None);
        assert_eq!(internal_render_adapter(&[panel.clone(), second_panel], true), None);
        let virtual_clone = DisplayTarget { physical: false, ..clone };
        assert_eq!(internal_render_adapter(&[panel.clone(), virtual_clone], true), None);
        let virtual_display = DisplayTarget { physical: false, ..panel };
        assert_eq!(internal_render_adapter(&[virtual_display], false), None);
    }
}

pub fn active_targets() -> io::Result<Vec<DisplayTarget>> {
    query_topology(QDC_ONLY_ACTIVE_PATHS)?
        .paths
        .iter()
        .map(display_target)
        .collect()
}

fn display_target(path: &DISPLAYCONFIG_PATH_INFO) -> io::Result<DisplayTarget> {
    let source = source_name(path)?;
    let target = path.targetInfo;
    let mut info = DISPLAYCONFIG_TARGET_DEVICE_NAME {
        header: header::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(
            DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            target.adapterId,
            target.id,
        ),
        ..Default::default()
    };
    check(unsafe { DisplayConfigGetDeviceInfo(&mut info.header) })?;
    let path = decode(&info.monitorDevicePath);
    let name = decode(&info.monitorFriendlyDeviceName);
    let integrated = matches!(
        target.outputTechnology,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
            | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED
    );
    let name = if !name.trim().is_empty() {
        name
    } else if integrated {
        "内置屏幕".to_owned()
    } else {
        source.clone()
    };
    let physical = target.targetAvailable != 0
        && !path.is_empty()
        && !matches!(
            target.outputTechnology,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_VIRTUAL
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_WIRED
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_MIRACAST
        )
        && !path
            .to_ascii_lowercase()
            .starts_with(r"\\?\display#mtt1337#");
    Ok(DisplayTarget {
        source,
        path,
        name,
        integrated,
        physical,
        adapter: (target.adapterId.LowPart, target.adapterId.HighPart),
        target: target.id,
    })
}

// This public SDK packet is newer than the pinned windows-sys metadata.
#[repr(C)]
#[derive(Default)]
struct AdvancedColorInfoV2 {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    flags: u32,
    color_encoding: i32,
    bits_per_color_channel: u32,
    active_color_mode: i32,
}

const GET_ADVANCED_COLOR_INFO_2: i32 = 15;
const HDR_SUPPORTED: u32 = 1 << 4;
const _: () = assert!(size_of::<AdvancedColorInfoV2>() == 36);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HdrMode {
    Sdr,
    Wcg,
    Hdr,
    Advanced,
    Unknown,
}

impl HdrMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sdr => "sdr",
            Self::Wcg => "wcg",
            Self::Hdr => "hdr",
            Self::Advanced => "advanced",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HdrMapping {
    pub source: String,
    pub name: String,
    pub integrated: bool,
    pub hdr_supported: Option<bool>,
    pub mode: HdrMode,
    pub sdr_white_nits: Option<f64>,
}

impl DisplayTarget {
    pub fn hdr_mapping(&self) -> HdrMapping {
        let adapter = LUID {
            LowPart: self.adapter.0,
            HighPart: self.adapter.1,
        };
        let target = self.target;
        let mut info = AdvancedColorInfoV2 {
            header: header::<AdvancedColorInfoV2>(GET_ADVANCED_COLOR_INFO_2, adapter, target),
            ..Default::default()
        };
        let (mode, hdr_supported) = if unsafe { DisplayConfigGetDeviceInfo(&mut info.header) } == 0
        {
            let mode = match info.active_color_mode {
                0 => HdrMode::Sdr,
                1 => HdrMode::Wcg,
                2 => HdrMode::Hdr,
                _ => HdrMode::Unknown,
            };
            (mode, Some(info.flags & HDR_SUPPORTED != 0))
        } else {
            let mut legacy = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO {
                header: header::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>(
                    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
                    adapter,
                    target,
                ),
                ..Default::default()
            };
            let mode = if unsafe { DisplayConfigGetDeviceInfo(&mut legacy.header) } != 0 {
                HdrMode::Unknown
            } else if unsafe { legacy.Anonymous.value } & 2 != 0 {
                HdrMode::Advanced
            } else {
                HdrMode::Sdr
            };
            (mode, None)
        };
        let sdr_white_nits = if matches!(mode, HdrMode::Hdr | HdrMode::Advanced) {
            let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL {
                header: header::<DISPLAYCONFIG_SDR_WHITE_LEVEL>(
                    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                    adapter,
                    target,
                ),
                ..Default::default()
            };
            (unsafe { DisplayConfigGetDeviceInfo(&mut white.header) } == 0
                && white.SDRWhiteLevel > 0)
                .then(|| f64::from(white.SDRWhiteLevel) * 80.0 / 1000.0)
        } else {
            None
        };
        HdrMapping {
            source: self.source.clone(),
            name: self.name.clone(),
            integrated: self.integrated,
            hdr_supported,
            mode,
            sdr_white_nits,
        }
    }
}

/// Each active physical target stays distinct, including targets sharing a cloned source.
pub fn active_hdr_mappings() -> io::Result<Vec<HdrMapping>> {
    Ok(active_targets()?
        .into_iter()
        .filter(|display| display.physical)
        .map(|display| display.hdr_mapping())
        .collect())
}
