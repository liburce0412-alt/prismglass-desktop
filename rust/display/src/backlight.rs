use crate::{active_targets, decode, DisplayTarget};
use anyhow::{ensure, Context, Result};
use std::{
    mem::size_of,
    ptr::{null, null_mut},
};
use windows::{
    core::{w, BSTR, PCWSTR},
    Win32::System::{
        Com::{
            CoCreateInstance, CoInitializeEx, CoSetProxyBlanket, CoUninitialize,
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
        },
        Ole::{SafeArrayGetDim, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound},
        Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE},
        Variant::{
            VariantClear, VARENUM, VARIANT, VARIANT_0_0, VT_ARRAY, VT_BSTR, VT_I4, VT_UI1, VT_UI4,
        },
        Wmi::{
            IWbemClassObject, IWbemLocator, IWbemServices, WbemLocator,
            WBEM_FLAG_CONNECT_USE_MAX_WAIT, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY,
            WBEM_GENERIC_FLAG_TYPE,
        },
    },
};
use windows_sys::{
    core::BOOL,
    Win32::{
        Devices::Display::{
            DestroyPhysicalMonitors, GetMonitorBrightness, GetMonitorCapabilities,
            GetNumberOfPhysicalMonitorsFromHMONITOR, GetPhysicalMonitorsFromHMONITOR,
            SetMonitorBrightness, MC_CAPS_BRIGHTNESS, PHYSICAL_MONITOR,
        },
        Foundation::{HANDLE, RECT},
        Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BacklightProtocol {
    Wmi,
    Ddc,
    Mccs,
}

impl BacklightProtocol {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Wmi => "内置屏幕 WMI",
            Self::Ddc => "显示器 DDC/CI",
            Self::Mccs => "显示器 DDC/CI · MCCS 0x10",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BacklightReading {
    pub value: u8,
    pub protocol: BacklightProtocol,
}

/// Resolve a GDI source only when it maps to exactly one active physical target.
pub fn backlight_target(source: &str) -> Result<DisplayTarget> {
    select_target(active_targets()?, source)
}

fn select_target(
    targets: impl IntoIterator<Item = DisplayTarget>,
    source: &str,
) -> Result<DisplayTarget> {
    let mut matches = targets
        .into_iter()
        .filter(|target| target.source.eq_ignore_ascii_case(source));
    let selected = matches.next().context("目标显示器已断开")?;
    ensure!(matches.next().is_none(), "复制的显示器无法单独调整背光");
    ensure!(selected.physical, "当前屏幕没有可控的物理背光");
    Ok(selected)
}

fn verify_target(target: &DisplayTarget) -> Result<()> {
    ensure!(
        backlight_target(&target.source)? == *target,
        "显示目标已变化，请重新选择"
    );
    Ok(())
}

/// Read the backlight of the selected target on a background thread.
pub fn read_backlight(target: &DisplayTarget) -> Result<BacklightReading> {
    access(target, None, || Ok(()))
}

/// Write the selected physical target on a background thread and return the readback.
/// The caller's authorization check runs immediately before the device write.
pub fn set_backlight(
    target: &DisplayTarget,
    value: u8,
    authorize: impl Fn() -> Result<()>,
) -> Result<BacklightReading> {
    ensure!(value <= 100, "背光需要为 0 到 100");
    access(target, Some(value), authorize)
}

fn access(
    target: &DisplayTarget,
    requested: Option<u8>,
    authorize: impl Fn() -> Result<()>,
) -> Result<BacklightReading> {
    verify_target(target)?;
    let check = || {
        verify_target(target)?;
        authorize()
    };
    let reading = if target.integrated {
        let _com = Com::enter()?;
        BacklightReading {
            value: unsafe { integrated_brightness(&target.path, requested, check)? },
            protocol: BacklightProtocol::Wmi,
        }
    } else {
        ddc_brightness(&target.source, requested, check)?
    };
    verify_target(target)?;
    Ok(reading)
}

struct Com;

impl Com {
    fn enter() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        Ok(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

struct Ddc(PHYSICAL_MONITOR);

impl Drop for Ddc {
    fn drop(&mut self) {
        unsafe { DestroyPhysicalMonitors(1, &self.0) };
    }
}

fn ddc_brightness(
    source: &str,
    requested: Option<u8>,
    authorize: impl Fn() -> Result<()>,
) -> Result<BacklightReading> {
    let physical = ddc_monitor(source)?;
    let handle = physical.0.hPhysicalMonitor;
    unsafe {
        let (mut caps, mut temperatures) = (0, 0);
        let high_level = GetMonitorCapabilities(handle, &mut caps, &mut temperatures) != 0
            && caps & MC_CAPS_BRIGHTNESS != 0;
        let range = if high_level {
            ddc_read(handle).ok()
        } else {
            None
        };
        let Some((min, mut current, max)) = range else {
            let value = vcp_brightness(
                requested,
                || vcp_luminance(handle),
                |value| set_vcp_luminance(handle, value),
                authorize,
            )?;
            return Ok(BacklightReading {
                value,
                protocol: BacklightProtocol::Mccs,
            });
        };
        if let Some(value) = requested {
            let raw = min + ((u64::from(max - min) * u64::from(value) + 50) / 100) as u32;
            authorize()?;
            ensure!(
                SetMonitorBrightness(handle, raw) != 0,
                "显示器未确认亮度写入"
            );
            let (new_min, new_current, new_max) = ddc_read(handle)?;
            ensure!((min, max) == (new_min, new_max), "显示器亮度范围已经变化");
            current = new_current;
        }
        Ok(BacklightReading {
            value: brightness_percent(current - min, max - min),
            protocol: BacklightProtocol::Ddc,
        })
    }
}

fn ddc_monitor(source: &str) -> Result<Ddc> {
    struct Search<'a> {
        source: &'a str,
        handle: HMONITOR,
        duplicate: bool,
    }
    unsafe extern "system" fn find(handle: HMONITOR, _: HDC, _: *mut RECT, data: isize) -> BOOL {
        let search = &mut *(data as *mut Search<'_>);
        let mut monitor = MONITORINFOEXW::default();
        monitor.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(handle, &mut monitor.monitorInfo) != 0
            && decode(&monitor.szDevice).eq_ignore_ascii_case(search.source)
        {
            if !search.handle.is_null() {
                search.duplicate = true;
                return 0;
            }
            search.handle = handle;
        }
        1
    }
    let mut search = Search {
        source,
        handle: null_mut(),
        duplicate: false,
    };
    let enumerated = unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(find),
            (&mut search as *mut Search<'_>) as isize,
        )
    };
    ensure!(
        enumerated != 0 && !search.handle.is_null() && !search.duplicate,
        "显示器已变化或无法唯一定位"
    );
    let display = search.handle;
    let mut count = 0;
    let mut physical = PHYSICAL_MONITOR::default();
    ensure!(
        unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(display, &mut count) } != 0
            && count == 1
            && unsafe { GetPhysicalMonitorsFromHMONITOR(display, count, &mut physical) } != 0,
        "显示器没有唯一的物理亮度接口"
    );
    Ok(Ddc(physical))
}

const VCP_LUMINANCE: u8 = 0x10;

unsafe fn vcp_luminance(handle: HANDLE) -> Result<(u32, u32)> {
    use windows_sys::Win32::Devices::Display::{GetVCPFeatureAndVCPFeatureReply, MC_SET_PARAMETER};
    let (mut kind, mut current, mut max) = (0, 0, 0);
    if GetVCPFeatureAndVCPFeatureReply(handle, VCP_LUMINANCE, &mut kind, &mut current, &mut max)
        == 0
    {
        return Err(std::io::Error::last_os_error()).context("显示器 DDC/CI 背光不可读");
    }
    ensure!(kind == MC_SET_PARAMETER, "显示器未返回 MCCS 亮度参数");
    Ok((current, max))
}

unsafe fn set_vcp_luminance(handle: HANDLE, value: u32) -> Result<()> {
    use windows_sys::Win32::Devices::Display::SetVCPFeature;
    if SetVCPFeature(handle, VCP_LUMINANCE, value) == 0 {
        return Err(std::io::Error::last_os_error()).context("显示器未确认 MCCS 背光写入");
    }
    Ok(())
}

fn vcp_brightness(
    requested: Option<u8>,
    read: impl Fn() -> Result<(u32, u32)>,
    write: impl Fn(u32) -> Result<()>,
    authorize: impl Fn() -> Result<()>,
) -> Result<u8> {
    let (current, max) = read()?;
    ensure!(
        max > 0 && current <= max,
        "显示器未返回有效的 MCCS 亮度范围"
    );
    if let Some(percent) = requested {
        ensure!(percent <= 100, "亮度需要为 0 到 100");
        let value = ((u64::from(max) * u64::from(percent) + 50) / 100) as u32;
        if value != current {
            authorize()?;
            write(value)?;
            let (actual, current_max) = read()?;
            ensure!(current_max == max && actual <= max, "显示器亮度范围已变化");
            return Ok(brightness_percent(actual, max));
        }
    }
    Ok(brightness_percent(current, max))
}

fn brightness_percent(current: u32, max: u32) -> u8 {
    let max = u64::from(max);
    ((u64::from(current) * 100 + max / 2) / max) as u8
}

fn wmi_readback<T>(return_code: Option<u32>, read: impl FnOnce() -> Result<T>) -> Result<T> {
    if let Some(code) = return_code {
        ensure!(code == 0, "内置屏幕未确认亮度写入（WMI {code}）");
    }
    read()
}

unsafe fn ddc_read(handle: HANDLE) -> Result<(u32, u32, u32)> {
    let (mut min, mut current, mut max) = (0, 0, 0);
    ensure!(
        GetMonitorBrightness(handle, &mut min, &mut current, &mut max) != 0
            && max > min
            && (min..=max).contains(&current),
        "显示器未返回有效亮度"
    );
    Ok((min, current, max))
}

unsafe fn integrated_brightness(
    target: &str,
    requested: Option<u8>,
    authorize: impl Fn() -> Result<()>,
) -> Result<u8> {
    let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
    let empty = BSTR::new();
    let service = locator.ConnectServer(
        &BSTR::from(r"ROOT\WMI"),
        &empty,
        &empty,
        &empty,
        WBEM_FLAG_CONNECT_USE_MAX_WAIT.0,
        &empty,
        None,
    )?;
    CoSetProxyBlanket(
        &service,
        RPC_C_AUTHN_WINNT,
        RPC_C_AUTHZ_NONE,
        PCWSTR::null(),
        RPC_C_AUTHN_LEVEL_CALL,
        RPC_C_IMP_LEVEL_IMPERSONATE,
        None,
        EOAC_NONE,
    )?;
    let id = monitor_identity(target);
    let read = || {
        wmi_instance(
            &service,
            "SELECT * FROM WmiMonitorBrightness WHERE Active=TRUE",
            &id,
        )
        .context("内置屏幕未提供亮度接口")
    };
    let mut item = read()?;
    if let Some(requested) = requested {
        let level = Variant::get(&item, w!("Level"))?.closest_level(requested)?;
        let instance = wmi_instance(
            &service,
            "SELECT * FROM WmiMonitorBrightnessMethods WHERE Active=TRUE",
            &id,
        )
        .context("内置屏幕未提供亮度写入接口")?;
        let path = Variant::get(&instance, w!("__RELPATH"))?.string()?;
        let mut class = None;
        service.GetObject(
            &BSTR::from("WmiMonitorBrightnessMethods"),
            WBEM_GENERIC_FLAG_TYPE(0),
            None,
            Some(&mut class),
            None,
        )?;
        let method = w!("WmiSetBrightness");
        let mut signature = None;
        class
            .context("未找到亮度方法类")?
            .GetMethod(method, 0, &mut signature, null_mut())?;
        let input = signature.context("未找到亮度方法参数")?.SpawnInstance(0)?;
        let (mut timeout, mut brightness) = (Variant::default(), Variant::default());
        {
            let field =
                &mut *std::ptr::addr_of_mut!(timeout.0.Anonymous.Anonymous).cast::<VARIANT_0_0>();
            field.vt = VT_I4;
            field.Anonymous.lVal = 0;
            let field = &mut *std::ptr::addr_of_mut!(brightness.0.Anonymous.Anonymous)
                .cast::<VARIANT_0_0>();
            field.vt = VT_UI1;
            field.Anonymous.bVal = level;
        }
        input.Put(w!("Timeout"), 0, &timeout.0, 0)?;
        input.Put(w!("Brightness"), 0, &brightness.0, 0)?;
        authorize()?;
        let mut output = None;
        service.ExecMethod(
            &path,
            &BSTR::from("WmiSetBrightness"),
            WBEM_GENERIC_FLAG_TYPE(0),
            None,
            &input,
            Some(&mut output),
            None,
        )?;
        let return_code = output
            .as_ref()
            .map(|output| Variant::get(output, w!("ReturnValue"))?.number())
            .transpose()?;
        // Some local providers complete the call without an output object.
        item = wmi_readback(return_code, read)?;
    }
    let value = Variant::get(&item, w!("CurrentBrightness"))?.number()?;
    ensure!(value <= 100, "内置屏幕返回的亮度无效");
    Ok(value as u8)
}

fn monitor_identity(raw: &str) -> String {
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    let value = raw.replace('#', "\\");
    let value = value.split_once(r"\{").map_or(value.as_str(), |(id, _)| id);
    value
        .strip_suffix("_0")
        .unwrap_or(value)
        .to_ascii_uppercase()
}

unsafe fn wmi_instance(service: &IWbemServices, query: &str, id: &str) -> Result<IWbemClassObject> {
    let items = service.ExecQuery(
        &BSTR::from("WQL"),
        &BSTR::from(query),
        WBEM_FLAG_RETURN_IMMEDIATELY | WBEM_FLAG_FORWARD_ONLY,
        None,
    )?;
    let mut chosen = None;
    loop {
        let (mut row, mut count) = ([None], 0);
        items.Next(500, &mut row, &mut count).ok()?;
        let Some(row) = row[0].take() else { break };
        let instance = Variant::get(&row, w!("InstanceName"))?.string()?;
        if monitor_identity(&instance.to_string()) == id {
            ensure!(chosen.is_none(), "显示器亮度标识不唯一");
            chosen = Some(row);
        }
    }
    chosen.context("找不到此显示器的亮度数据")
}

#[derive(Default)]
struct Variant(VARIANT);

impl Drop for Variant {
    fn drop(&mut self) {
        unsafe {
            let _ = VariantClear(&mut self.0);
        }
    }
}

impl Variant {
    unsafe fn get(object: &IWbemClassObject, name: PCWSTR) -> Result<Self> {
        let mut value = Self::default();
        object.Get(name, 0, &mut value.0, None, None)?;
        Ok(value)
    }

    unsafe fn fields(&self) -> &VARIANT_0_0 {
        &self.0.Anonymous.Anonymous
    }

    unsafe fn string(&self) -> Result<BSTR> {
        let value = self.fields();
        ensure!(value.vt == VT_BSTR, "显示器亮度标识格式无效");
        Ok(BSTR::clone(&value.Anonymous.bstrVal))
    }

    unsafe fn number(&self) -> Result<u32> {
        let value = self.fields();
        match value.vt {
            VT_UI1 => Ok(u32::from(value.Anonymous.bVal)),
            VT_UI4 => Ok(value.Anonymous.ulVal),
            VT_I4 => Ok(value.Anonymous.lVal.try_into()?),
            _ => anyhow::bail!("显示器亮度数值格式无效"),
        }
    }

    unsafe fn closest_level(&self, requested: u8) -> Result<u8> {
        let value = self.fields();
        ensure!(
            value.vt == VARENUM(VT_ARRAY.0 | VT_UI1.0),
            "显示器亮度级别格式无效"
        );
        let array = value.Anonymous.parray;
        ensure!(
            !array.is_null() && SafeArrayGetDim(array) == 1,
            "无有效亮度级别"
        );
        let start = SafeArrayGetLBound(array, 1)?;
        let end = SafeArrayGetUBound(array, 1)?;
        ensure!(
            (0..=255).contains(&end.saturating_sub(start)),
            "亮度级别范围无效"
        );
        let mut nearest: Option<u8> = None;
        for index in start..=end {
            let mut level = 0u8;
            SafeArrayGetElement(array, &index, (&mut level as *mut u8).cast())?;
            if level <= 100
                && nearest.is_none_or(|old| {
                    (level.abs_diff(requested), level) < (old.abs_diff(requested), old)
                })
            {
                nearest = Some(level);
            }
        }
        nearest.context("无有效亮度级别")
    }
}

#[cfg(test)]
mod tests {
    use super::{select_target, vcp_brightness, wmi_readback, DisplayTarget};
    use std::cell::Cell;

    #[test]
    fn successful_wmi_call_reads_the_device_with_or_without_method_output() {
        for output in [None, Some(0)] {
            assert_eq!(wmi_readback(output, || Ok(55)).unwrap(), 55);
        }
        let failure = wmi_readback(Some(1), || -> anyhow::Result<u8> {
            panic!("an explicit WMI failure must not become a successful readback")
        });
        assert!(failure.is_err());
    }

    #[test]
    fn backlight_source_must_be_unique_even_when_a_clone_is_virtual() {
        let physical = DisplayTarget {
            source: r"\\.\DISPLAY5".to_owned(),
            path: "physical".to_owned(),
            name: "test panel".to_owned(),
            integrated: false,
            physical: true,
            adapter: (1, 0),
            target: 11,
        };
        let clone = DisplayTarget {
            path: "clone".to_owned(),
            target: 12,
            physical: false,
            ..physical.clone()
        };
        assert!(select_target([physical.clone()], r"\\.\display5").is_ok());
        assert!(select_target([physical, clone.clone()], &clone.source).is_err());
        assert!(select_target([clone.clone()], &clone.source).is_err());
    }

    #[test]
    fn vcp_write_respects_authorization_and_reads_device_result() {
        let current = Cell::new(300);
        let read = || Ok((current.get(), 1000));
        let written = Cell::new(0);
        let write = |value| {
            written.set(value);
            current.set(value);
            Ok(())
        };
        let denied = vcp_brightness(Some(54), read, write, || anyhow::bail!("撤权"));
        assert!(denied.is_err());
        assert_eq!(current.get(), 300);
        assert_eq!(written.get(), 0);

        let actual = vcp_brightness(Some(54), read, write, || Ok(())).unwrap();
        assert_eq!(actual, 54);
        assert_eq!(written.get(), 540);

        let actual = vcp_brightness(
            Some(32),
            read,
            |value| {
                assert_eq!(value, 320);
                current.set(350);
                Ok(())
            },
            || Ok(()),
        )
        .unwrap();
        assert_eq!(actual, 35);
    }

    #[test]
    fn vcp_write_rejects_invalid_and_changed_device_ranges() {
        let never_write = |_| panic!("out-of-range brightness must not write");
        assert!(vcp_brightness(Some(101), || Ok((30, 100)), never_write, || Ok(())).is_err());
        assert!(vcp_brightness(Some(30), || Ok((10, 0)), never_write, || Ok(())).is_err());
        assert!(vcp_brightness(Some(30), || Ok((110, 100)), never_write, || Ok(())).is_err());

        let max = Cell::new(100);
        let result = vcp_brightness(
            Some(50),
            || Ok((30, max.get())),
            |_| {
                max.set(80);
                Ok(())
            },
            || Ok(()),
        );
        assert!(result.is_err());
    }
}
