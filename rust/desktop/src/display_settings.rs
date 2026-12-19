use prismglass_display::{HdrMapping, HdrMode, active_hdr_mappings};
use windows::{
    Win32::{
        Foundation::HWND,
        UI::{
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuItemID,
                GetMenuStringW, GetSubMenu, HMENU, MF_BYPOSITION, MF_GRAYED, MF_POPUP,
                MF_SEPARATOR, MF_STRING, SW_SHOWNORMAL,
            },
        },
    },
    core::{PCWSTR, w},
};

use crate::{Result, desktop::display_source};

pub const OPEN: usize = 13;
pub const GENERAL: usize = 19;

fn details(display: &HdrMapping) -> [String; 2] {
    let kind = if display.integrated {
        "内置屏幕"
    } else {
        "外接屏幕"
    };
    let status = match (display.mode, display.hdr_supported) {
        (HdrMode::Hdr, _) => "HDR 已开启",
        (HdrMode::Sdr, Some(true)) => "支持 HDR · 当前为 SDR",
        (HdrMode::Sdr, Some(false)) => "当前为 SDR · Windows 未报告 HDR 支持",
        (HdrMode::Sdr, None) => "当前为 SDR",
        (HdrMode::Wcg, _) => "当前为广色域 SDR",
        (HdrMode::Advanced, _) => "高级色彩已开启",
        (HdrMode::Unknown, _) => "Windows 未提供 HDR 状态",
    };
    let status = match display.sdr_white_nits {
        Some(white) => format!("{status} · SDR 参考白 {white:.0} 尼特"),
        None => status.to_owned(),
    };
    let title = if display.name.is_empty() || display.name == kind {
        kind.to_owned()
    } else {
        format!("{} · {kind}", display.name)
    };
    [title, status]
}

fn append_info(menu: HMENU, label: &str) -> Result<()> {
    let wide: Vec<_> = label.replace('&', "&&").encode_utf16().chain([0]).collect();
    unsafe { AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(wide.as_ptr())) }?;
    Ok(())
}

pub fn append_menu(parent: HMENU, owner: HWND) -> Result<()> {
    let matching = (|| -> Result<Vec<HdrMapping>> {
        let source = display_source(owner)?;
        Ok(active_hdr_mappings()?
            .into_iter()
            .filter(|display| display.source.eq_ignore_ascii_case(&source))
            .collect())
    })()
    .unwrap_or_default();
    let menu = unsafe { CreatePopupMenu()? };
    let result = (|| {
        if matching.is_empty() {
            append_info(menu, "Windows 未提供这块屏幕的 HDR 读数")?;
        }
        for (index, display) in matching.iter().enumerate() {
            if index != 0 {
                unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, None) }?;
            }
            for line in details(display) {
                append_info(menu, &line)?;
            }
        }
        append_info(menu, "内容亮度 · 在 Windows HDR 页面选中对应屏幕")?;
        unsafe {
            AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
            AppendMenuW(menu, MF_STRING, OPEN, w!("打开 Windows HDR 设置…"))?;
            AppendMenuW(menu, MF_STRING, GENERAL, w!("打开 Windows 显示设置…"))?;
            AppendMenuW(parent, MF_POPUP, menu.0 as usize, w!("显示器与 HDR"))?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = unsafe { DestroyMenu(menu) };
    }
    result
}

pub fn open(owner: HWND, hdr: bool) -> Result<()> {
    let open_uri = |uri| unsafe {
        ShellExecuteW(Some(owner), w!("open"), uri, None, None, SW_SHOWNORMAL).0 as isize
    };
    if hdr && open_uri(w!("ms-settings:display-hdr")) > 32 {
        return Ok(());
    }
    let result = open_uri(w!("ms-settings:display"));
    if result <= 32 {
        return Err(format!("无法打开 Windows 显示设置 ({result})").into());
    }
    Ok(())
}

pub fn verify_menu(owner: HWND) -> Result<()> {
    let root = unsafe { CreatePopupMenu()? };
    let result = (|| {
        append_menu(root, owner)?;
        let menu = unsafe { GetSubMenu(root, 0) };
        let count = unsafe { GetMenuItemCount(Some(menu)) };
        if count < 5
            || unsafe { GetMenuItemID(menu, count - 2) } as usize != OPEN
            || unsafe { GetMenuItemID(menu, count - 1) } as usize != GENERAL
        {
            return Err("Windows display settings unavailable from the Dock menu".into());
        }
        let mut label = [0u16; 256];
        for item in 0..count {
            let length =
                unsafe { GetMenuStringW(menu, item as u32, Some(&mut label), MF_BYPOSITION) };
            if length > 0 {
                println!(
                    "Dock display menu · {}",
                    String::from_utf16_lossy(&label[..length as usize])
                );
            }
        }
        Ok(())
    })();
    let _ = unsafe { DestroyMenu(root) };
    result
}
