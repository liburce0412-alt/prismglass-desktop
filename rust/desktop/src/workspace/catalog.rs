//! Application library for the shared grid. Only IDs from the last scan are
//! accepted. Files, shortcuts and Shell targets never come from page messages.
use super::*;
use crate::app_center::{
    self, dock_drop,
    library::{self, Apartment, Entry, Icon, Kind, Library},
};
use std::{collections::HashMap, path::Path, sync::mpsc, thread};
use windows::{
    Win32::{
        Foundation::GENERIC_READ,
        Graphics::Imaging::*,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
    },
    core::Interface,
};

pub(super) fn factory() -> Result<IWICImagingFactory> {
    Ok(unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? })
}

fn bitmap(
    factory: &IWICImagingFactory,
    mut source: IWICBitmapSource,
    max_side: u32,
) -> Result<Vec<u8>> {
    let (mut w, mut h) = (0, 0);
    unsafe {
        source.GetSize(&mut w, &mut h)?;
        let longest = w.max(h);
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 100_000_000 {
            return Err("图像尺寸无效".into());
        }
        if longest > max_side {
            let scaler = factory.CreateBitmapScaler()?;
            w = (w.saturating_mul(max_side) / longest).max(1);
            h = (h.saturating_mul(max_side) / longest).max(1);
            scaler.Initialize(&source, w, h, WICBitmapInterpolationModeFant)?;
            source = scaler.cast()?;
        }
        let rgba = factory.CreateFormatConverter()?;
        rgba.Initialize(
            &source,
            &GUID_WICPixelFormat32bppRGBA,
            WICBitmapDitherTypeNone,
            None::<&IWICPalette>,
            0.,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut pixels = vec![0; (w * h * 4) as usize];
        rgba.CopyPixels(std::ptr::null(), w * 4, &mut pixels)?;
        encode_png(w, h, &pixels, png::Compression::Fast)
    }
}

pub(super) fn thumbnail(path: &Path) -> Result<Vec<u8>> {
    let factory = factory()?;
    let decoder = unsafe {
        factory.CreateDecoderFromFilename(
            &HSTRING::from(path.as_os_str()),
            None,
            GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )?
    };
    bitmap(&factory, unsafe { decoder.GetFrame(0)? }.cast()?, 240)
}

fn icon_png(factory: &IWICImagingFactory, entry: &Entry) -> Option<(Vec<u8>, &'static str)> {
    use windows::Win32::{
        Foundation::SIZE,
        Graphics::Gdi::{DeleteObject, HPALETTE},
        UI::{
            Shell::*,
            WindowsAndMessaging::{DestroyIcon, HICON},
        },
    };
    let pixels = |handle: HICON| {
        let source = unsafe { factory.CreateBitmapFromHICON(handle) }
            .ok()?
            .cast()
            .ok()?;
        bitmap(factory, source, 96).ok()
    };
    let owned = |handle: HICON| {
        if handle.is_invalid() {
            return None;
        }
        let png = pixels(handle);
        unsafe {
            let _ = DestroyIcon(handle);
        }
        png
    };
    if entry.kind == Kind::Action {
        if entry.id == "action:settings" {
            return Some((
                include_bytes!("../../../../assets/Brand/prismglass-icon-refined-256.png").to_vec(),
                "brand",
            ));
        }
        let component = match entry.id.as_str() {
            "action:explorer" => "explorer.exe",
            "action:tasks" => r"System32\Taskmgr.exe",
            "action:windows" => r"ImmersiveControlPanel\SystemSettings.exe",
            _ => return None,
        };
        if let Some(path) = std::env::var_os("SystemRoot")
            && let Some(png) =
                crate::graphics::shell_hicon(&Path::new(&path).join(component)).and_then(owned)
        {
            return Some((png, "system"));
        }
    } else if let Some(icon) = Icon::load(entry)
        && let Some(png) = pixels(icon.handle())
    {
        return Some((png, "shell"));
    }
    // Some packaged entries have an icon provider but no usable system
    // image-list index. Request only their icon, never a document thumbnail.
    if entry.available
        && entry.kind != Kind::Action
        && !entry.path.to_string_lossy().starts_with(r"\\")
    {
        let path = HSTRING::from(entry.path.as_os_str());
        unsafe {
            let item: windows::core::Result<IShellItemImageFactory> =
                SHCreateItemFromParsingName(&path, None::<&windows::Win32::System::Com::IBindCtx>);
            if let Ok(item) = item
                && let Ok(icon) = item.GetImage(
                    SIZE { cx: 96, cy: 96 },
                    SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
                )
            {
                let png = factory
                    .CreateBitmapFromHBITMAP(
                        icon,
                        HPALETTE::default(),
                        WICBitmapUsePremultipliedAlpha,
                    )
                    .and_then(|image| image.cast())
                    .ok()
                    .and_then(|source| bitmap(factory, source, 96).ok());
                let _ = DeleteObject(icon.into());
                if let Some(png) = png {
                    return Some((png, "provider"));
                }
            }
        }
    }
    let kind = match entry.kind {
        Kind::Directory => SIID_FOLDER,
        Kind::File => SIID_DOCNOASSOC,
        _ => SIID_APPLICATION,
    };
    let mut info = SHSTOCKICONINFO {
        cbSize: size_of::<SHSTOCKICONINFO>() as u32,
        ..Default::default()
    };
    unsafe { SHGetStockIconInfo(kind, SHGSI_ICON, &mut info) }.ok()?;
    owned(info.hIcon).map(|png| (png, "stock"))
}

fn category_id(name: &str) -> String {
    if name == "未分类" {
        "uncategorized".into()
    } else {
        format!("category:{name}")
    }
}

fn category(library: &Library, id: &str) -> Result<String> {
    library
        .categories
        .iter()
        .find(|name| category_id(name) == id)
        .cloned()
        .ok_or_else(|| "分类已改变，请重试".into())
}

fn name(msg: &Value, limit: usize, empty: bool) -> Result<String> {
    let name = msg["name"].as_str().ok_or("请输入名称")?.trim();
    if (!empty && name.is_empty())
        || name.chars().count() > limit
        || name.chars().any(char::is_control)
    {
        return Err("名称为空、过长或含有控制字符".into());
    }
    Ok(name.into())
}

enum Scanned {
    Entries(Vec<Entry>),
    Icon(String, Vec<u8>, &'static str),
    Done,
}

pub(super) struct Catalog {
    library: Library,
    entries: Vec<Entry>,
    revision: u64,
    generation: u64,
    icons: HashMap<String, (String, &'static str)>,
    scan: Option<mpsc::Receiver<Scanned>>,
    drag: Option<(String, dock_drop::WebDrag)>,
}

impl Catalog {
    pub(super) fn new(root: &Path) -> Result<Self> {
        Ok(Self {
            library: Library::load(root)?,
            entries: Vec::new(),
            revision: 0,
            icons: HashMap::new(),
            generation: 0,
            scan: None,
            drag: None,
        })
    }

    pub(super) fn show(&mut self, browser: &Browser) -> Result<()> {
        if self.revision == 0 && self.scan.is_none() {
            return self.refresh(browser);
        }
        self.send(browser)
    }

    pub(super) fn cancel_drag(&mut self) {
        self.drag = None;
    }

    fn refresh(&mut self, browser: &Browser) -> Result<()> {
        self.drag = None;
        let (tx, rx) = mpsc::sync_channel(64);
        let library = self.library.clone();
        thread::Builder::new()
            .name("PrismGlass application index".into())
            .spawn(move || {
                let _apartment = Apartment::enter();
                let mut entries = library::discover(&library.added);
                entries.retain(|item| !library.excluded.contains(&item.id));
                library.prepare(&mut entries);
                if tx.send(Scanned::Entries(entries.clone())).is_err() {
                    return;
                }
                if let Ok(factory) = factory() {
                    for entry in entries {
                        if entry.kind != Kind::Collection
                            && let Some((png, source)) = icon_png(&factory, &entry)
                            && tx.send(Scanned::Icon(entry.id, png, source)).is_err()
                        {
                            return;
                        }
                    }
                }
                let _ = tx.send(Scanned::Done);
            })?;
        self.scan = Some(rx);
        browser.send(json!({"type":"apps-loading","loading":true}))
    }

    pub(super) fn poll(&mut self, browser: &Browser) -> Result<()> {
        let Some(rx) = self.scan.as_ref() else {
            return Ok(());
        };
        let mut publish = false;
        let mut done = false;
        for _ in 0..96 {
            match rx.try_recv() {
                Ok(Scanned::Entries(mut items)) => {
                    self.icons.clear();
                    self.generation += 1;
                    browser
                        .resources
                        .borrow_mut()
                        .retain(|key, _| !key.starts_with("icons/"));
                    items.retain(|item| !self.library.excluded.contains(&item.id));
                    self.library.prepare(&mut items);
                    self.entries = items;
                    self.revision += 1;
                    publish = true;
                }
                Ok(Scanned::Icon(id, png, source)) => {
                    let file = format!("icons/{}-{}.png", self.generation, self.icons.len());
                    browser.resources.borrow_mut().insert(file.clone(), png);
                    self.icons.insert(id, (file, source));
                    publish |= self.icons.len() == 32;
                }
                Ok(Scanned::Done) => {
                    done = true;
                    publish = true;
                    break;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => {
                    self.scan = None;
                    browser.send(json!({"type":"apps-loading","loading":false}))?;
                    return browser.send(
                        json!({"type":"error","scope":"apps","message":"应用库扫描失败，请刷新"}),
                    );
                }
            }
        }
        if done {
            self.scan = None;
            browser.send(json!({"type":"apps-loading","loading":false}))?;
            browser.send(json!({"type":"saved","scope":"apps","message":""}))?;
        }
        if publish {
            self.send(browser)?;
        }
        Ok(())
    }

    fn send(&self, browser: &Browser) -> Result<()> {
        let lib = &self.library;
        let mut entries = Vec::new();
        let mut folders = Vec::new();
        let categories: Vec<_> = lib
            .categories
            .iter()
            .enumerate()
            .map(|(order, name)| json!({"id":category_id(name),"name":name,"order":order}))
            .collect();
        for (order, entry) in self.entries.iter().enumerate() {
            let id = &entry.id;
            let category = category_id(lib.category(entry));
            let kind = match entry.kind {
                Kind::Collection => {
                    folders.push(
                        json!({"id":id,"name":entry.title,"order":order,"category":category}),
                    );
                    continue;
                }
                Kind::App | Kind::Packaged => "app",
                Kind::Directory => "directory",
                Kind::File => "file",
                Kind::Action => "action",
            };
            entries.push(
                json!({"id":id,"name":entry.title,"kind":kind,"category":category,
                "order":order,"exists":entry.available,"path":entry.path.to_string_lossy(),
                "initials":entry.initials,"search":entry.search,"alias":lib.aliases.get(id),
                "folder":lib.parent(id).map(|f|&f.id),
                "iconSource":self.icons.get(id).map(|(_,source)|*source),
                "icon":self.icons.get(id).map(|(file,_)|format!("{}{file}",browser::ORIGIN))}),
            );
        }
        browser.send(json!({"type":"apps","snapshot":{"entries":entries,
            "folders":folders,"categories":categories,"revision":self.revision}}))
    }

    fn entry(&self, id: &str) -> Result<&Entry> {
        self.entries
            .iter()
            .find(|item| item.id == id)
            .ok_or_else(|| "入口已改变，请重试".into())
    }

    fn commit(
        &mut self,
        root: &Path,
        browser: &Browser,
        lib: Library,
        refresh: bool,
    ) -> Result<()> {
        lib.save(root)?;
        self.library = lib;
        self.entries
            .retain(|entry| !self.library.excluded.contains(&entry.id));
        self.library.prepare(&mut self.entries);
        self.revision += 1;
        if refresh {
            self.refresh(browser)?;
        }
        self.send(browser)
    }

    fn edit(&self, cmd: &str, id: &str, target: &str, msg: &Value) -> Result<Library> {
        let mut lib = self.library.clone();
        let editable = |key: &str| -> Result<&Entry> {
            let entry = self.entry(key)?;
            if entry.kind == Kind::Action {
                return Err("系统操作不可编辑".into());
            }
            Ok(entry)
        };
        match cmd {
            "categoryCreate" | "categoryRename" | "categoryDelete" => {
                let deleting = cmd == "categoryDelete";
                let new_name = if deleting {
                    "未分类".into()
                } else {
                    name(msg, 80, false)?
                };
                if !deleting && lib.categories.contains(&new_name) {
                    return Err("该分类已存在".into());
                }
                if cmd == "categoryCreate" {
                    if lib.categories.len() >= 24 {
                        return Err("最多可建 24 个分类".into());
                    }
                    lib.categories.push(new_name);
                } else {
                    let old = category(&lib, id)?;
                    if old == "未分类" {
                        return Err("未分类不可更名或移除".into());
                    }
                    if deleting {
                        lib.categories.retain(|name| name != &old);
                    }
                    for item in lib
                        .categories
                        .iter_mut()
                        .chain(lib.assignments.values_mut())
                        .chain(
                            lib.collections
                                .iter_mut()
                                .map(|folder| &mut folder.category),
                        )
                    {
                        if item == &old {
                            item.clone_from(&new_name);
                        }
                    }
                }
            }
            "categoryMove" => {
                let source = category(&lib, id)?;
                let dest = category(&lib, target)?;
                lib.categories.retain(|v| v != &source);
                let at = lib
                    .categories
                    .iter()
                    .position(|v| v == &dest)
                    .ok_or("请指定目标分类")?;
                lib.categories.insert(at, source);
            }
            "folderCreate" => {
                lib.create_collection(name(msg, 80, false)?, category(&lib, target)?)?;
            }
            "folderRename" => {
                lib.collections
                    .iter_mut()
                    .find(|f| f.id == id)
                    .ok_or("文件夹已移除")?
                    .name = name(msg, 80, false)?;
            }
            "folderDelete" => {
                lib.collection(id).ok_or("文件夹已移除")?;
                lib.dissolve(id);
            }
            "alias" | "remove" => {
                let entry = editable(id)?;
                if entry.kind == Kind::Collection {
                    return Err("请选择应用或文件".into());
                }
                if cmd == "alias" {
                    lib.aliases.insert(id.into(), name(msg, 256, true)?);
                } else {
                    lib.excluded.insert(id.into());
                    lib.added.retain(|p| p != &entry.path);
                    lib.aliases.remove(id);
                    lib.locations.remove(id);
                    lib.assignments.remove(id);
                    lib.order.retain(|k| k != id);
                }
            }
            "move" => {
                let entry = editable(id)?;
                if let Some(folder) = lib.collection(target) {
                    if entry.kind == Kind::Collection {
                        return Err("文件夹不能嵌套".into());
                    }
                    lib.move_entry(id, folder.category.clone(), Some(target));
                } else {
                    lib.move_entry(id, category(&lib, target)?, None);
                }
            }
            "reorder" | "group" => {
                let entry = editable(id)?;
                let other = editable(target)?;
                if target == id {
                    return Err("请选择另一个项目".into());
                }
                let dest = lib.category(other).to_owned();
                let mut order: Vec<_> = self
                    .entries
                    .iter()
                    .filter(|e| e.kind != Kind::Action && e.id != id)
                    .map(|e| e.id.clone())
                    .collect();
                let at = order
                    .iter()
                    .position(|key| key == target)
                    .ok_or("目标已改变")?;
                if cmd == "group" {
                    if [entry, other]
                        .iter()
                        .any(|e| e.kind == Kind::Collection || lib.parent(&e.id).is_some())
                        || lib.category(entry) != dest
                    {
                        return Err("请在同一分类中创建文件夹".into());
                    }
                    let folder = lib.create_collection(name(msg, 80, false)?, dest.clone())?;
                    lib.move_entry(id, dest.clone(), Some(&folder));
                    lib.move_entry(target, dest, Some(&folder));
                    order.insert(at, folder);
                } else {
                    let parent = lib.parent(target).map(|f| f.id.clone());
                    if entry.kind == Kind::Collection && parent.is_some() {
                        return Err("文件夹不能嵌套".into());
                    }
                    lib.move_entry(id, dest, parent.as_deref());
                    order.insert(at, id.into());
                }
                lib.order = order;
            }
            _ => return Err("应用库操作不可用".into()),
        }
        Ok(lib)
    }
}

impl Workspace {
    pub(super) fn app_action(
        &mut self,
        host: &mut Host<'_>,
        index: usize,
        msg: &Value,
    ) -> Result<()> {
        let browser = &self.browser;
        let catalog = &mut self.catalog;
        let root = &host.data_root;
        let id = msg["id"].as_str().unwrap_or("");
        let target = msg["target"].as_str().unwrap_or("");
        let cmd = msg["command"].as_str().ok_or("缺少操作")?;
        if cmd == "refresh" {
            return catalog.refresh(browser);
        }
        if cmd == "dragEnd" {
            if let Some((drag_id, drag)) = catalog.drag.take()
                && drag_id == id
                && msg["cancelled"] == false
                && let Some(token) = msg["token"].as_str()
                && drag.accepted(token)
                && let Some(drop) = drag.finish(token, catalog.entry(id)?.pin_path(root)?)
            {
                host.pin_app_drop(drop)?;
                browser.send(json!({"type":"saved","scope":"apps","message":"已固定到 Dock"}))?;
            }
            return Ok(());
        }
        if msg["revision"] != catalog.revision {
            catalog.send(browser)?;
            return Err("应用库已更新，请重试".into());
        }
        let notice = match cmd {
            "dragBegin" => {
                let item = catalog.entry(id)?;
                if item.available && !matches!(item.kind, Kind::Collection | Kind::Action) {
                    let token = msg["token"].as_str().ok_or("缺少拖动标识")?;
                    catalog.drag = Some((id.into(), dock_drop::WebDrag::start(token)?));
                }
                return Ok(());
            }
            "open" if id == "action:settings" => {
                // The workbench emits the page change after revealing settings.
                // Let that notification restore the previous settings bounds.
                return browser
                    .send(json!({"type":"page","page":"settings","section":self.section}));
            }
            "open" => {
                let entry = catalog.entry(id)?;
                let launched = entry.launch(browser.hwnd);
                host.island.receipt(
                    &entry.path.to_string_lossy(),
                    &entry.title,
                    launched.is_ok(),
                );
                launched?;
                return self.close();
            }
            "pin" => {
                let item = catalog.entry(id)?;
                let mut dock = host.screens[index].settings.clone();
                if dock.shortcuts.iter().any(|p| item.matches_pin(root, p)) {
                    "已固定到本屏 Dock"
                } else {
                    dock.pin(item.pin_path(root)?)?;
                    host.update_dock(index, dock)?;
                    "已固定到本屏 Dock"
                }
            }
            "reveal" => {
                let item = catalog.entry(id)?;
                if item.kind == Kind::Packaged {
                    crate::local_tools::shell(browser.hwnd, "shell:AppsFolder")?;
                } else {
                    let parent = item
                        .path
                        .parent()
                        .filter(|p| p.is_dir())
                        .ok_or("入口目录不可用")?;
                    crate::local_tools::shell(browser.hwnd, &parent.to_string_lossy())?;
                }
                return Ok(());
            }
            "pick" | "pickFolder" | "repair" => {
                let old = if cmd == "repair" {
                    Some(catalog.entry(id)?)
                } else {
                    None
                };
                let folder = cmd == "pickFolder" || old.is_some_and(|e| e.kind == Kind::Directory);
                let Some(path) = (if folder {
                    app_center::folder(browser.hwnd)
                } else {
                    app_center::file(browser.hwnd)
                })?
                else {
                    return Ok(());
                };
                let entry = library::discover_entry(path.clone()).ok_or("无法读取入口")?;
                let mut lib = catalog.library.clone();
                if let Some(old) = old {
                    lib.excluded.insert(id.to_owned());
                    lib.added.retain(|saved| saved != &old.path);
                    for map in [&mut lib.aliases, &mut lib.assignments, &mut lib.locations] {
                        if let Some(value) = map.remove(id) {
                            map.insert(entry.id.clone(), value);
                        }
                    }
                    for key in lib.order.iter_mut().filter(|key| key.as_str() == id) {
                        key.clone_from(&entry.id);
                    }
                }
                if !lib.added.contains(&path) {
                    lib.added.push(path);
                }
                lib.excluded.remove(&entry.id);
                catalog.commit(root, browser, lib, true)?;
                "已更新应用库"
            }
            _ => {
                let next = catalog.edit(cmd, id, target, msg)?;
                catalog.commit(root, browser, next, false)?;
                "已保存"
            }
        };
        browser.send(json!({"type":"saved","scope":"apps","message":notice}))
    }
}
