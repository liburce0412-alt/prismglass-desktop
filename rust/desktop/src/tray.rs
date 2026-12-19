use windows::Win32::{
    Foundation::HWND,
    UI::{
        Shell::{
            NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION,
            NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
        },
        WindowsAndMessaging::{
            CreateIconFromResourceEx, DestroyIcon, HICON, LR_DEFAULTCOLOR, WM_APP,
        },
    },
};

pub const TRAY_MESSAGE: u32 = WM_APP + 16;

pub struct Tray {
    data: NOTIFYICONDATAW,
}

fn icon() -> windows::core::Result<HICON> {
    let ico = include_bytes!("../../../assets/Brand/prismglass-icon-refined.ico");
    let size = u32::from_le_bytes(ico[14..18].try_into().expect("embedded ICO entry")) as usize;
    let offset = u32::from_le_bytes(ico[18..22].try_into().expect("embedded ICO offset")) as usize;
    unsafe {
        CreateIconFromResourceEx(
            &ico[offset..offset + size],
            true,
            0x30000,
            24,
            24,
            LR_DEFAULTCOLOR,
        )
    }
}

impl Tray {
    pub fn new(hwnd: HWND) -> windows::core::Result<Self> {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: TRAY_MESSAGE,
            hIcon: icon()?,
            ..Default::default()
        };
        for (unit, value) in data
            .szTip
            .iter_mut()
            .zip("PrismGlass 桌面预览".encode_utf16())
        {
            *unit = value;
        }
        let tray = Self { data };
        tray.add();
        Ok(tray)
    }

    pub fn add(&self) {
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &self.data).as_bool() {
                let mut version = self.data;
                version.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &version);
            }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data);
            let _ = DestroyIcon(self.data.hIcon);
        }
    }
}
