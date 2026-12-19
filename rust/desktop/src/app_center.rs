use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
            LibraryLoader::GetModuleHandleW,
        },
        UI::{
            Controls::{
                DRAWITEMSTRUCT, EM_LIMITTEXT, EM_SETCUEBANNER, EM_SETSEL, ODS_DISABLED, ODS_FOCUS,
                ODS_SELECTED,
            },
            HiDpi::GetDpiForWindow,
            Input::KeyboardAndMouse::{
                GetCapture, GetFocus, GetKeyState, ReleaseCapture, SetActiveWindow, SetCapture,
                SetFocus, VK_APPS, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_F10, VK_K, VK_LEFT, VK_NEXT,
                VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_UP,
            },
            Shell::{
                DefSubclassProc, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog,
                IFileOpenDialog, RemoveWindowSubclass, SIGDN_FILESYSPATH, SetWindowSubclass,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

use crate::{
    Result,
    desktop::{DockSettings, choose_file},
    dock::Rect,
    startup::Theme,
};

#[path = "app_center_drop.rs"]
pub mod dock_drop;
#[path = "app_library.rs"]
pub(crate) mod library;
#[path = "app_center_paint.rs"]
pub(crate) mod paint;
pub(crate) use paint::{Font as SurfaceFont, GlassBackdrop};
#[cfg(test)]
#[path = "inline_tests.rs"]
mod inline_tests;
#[path = "app_center_review.rs"]
mod review;
use library::{Entry, Icon, Kind, Library};
use paint::{Face, Font, Palette, fill, gradient, inset, label, rect, round};

pub const PIN_CHANGED: u32 = WM_APP + 36;
const CLASS: PCWSTR = w!("PrismGlassRustAppCenter");
const TIMER: usize = 1;
const DRAG_TIMER: usize = 2;
const QUERY: usize = 100;
const NAME: usize = 101;
const ADD: usize = 102;
const EDIT: usize = 103;
const SETTINGS: usize = 104;
const CLOSE: usize = 105;
const PREV: usize = 106;
const NEXT: usize = 107;
const CATEGORY_LIST: usize = 108;
const BACK: usize = 109;
const TAB: usize = 200;
const TILE: usize = 300;
const ACTION: usize = 400;
const TABS: usize = 8;
const PAGE: usize = 18;
const ACTIONS: usize = 8;
const COLUMNS: usize = 6;

pub fn fixture_shortcuts(count: usize) -> Vec<PathBuf> {
    library::discover(&[])
        .into_iter()
        .filter(|entry| {
            entry.kind == Kind::App
                && entry.available
                && entry
                    .path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
                && entry
                    .target
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        })
        .map(|entry| entry.path)
        .take(count)
        .collect()
}

pub struct AppCenter {
    window: HWND,
    view: Box<RefCell<View>>,
}

pub struct LaunchReceipt {
    pub path: PathBuf,
    pub title: String,
    pub succeeded: bool,
}

enum Scan {
    Entries(Vec<Entry>),
    Icon(String, Icon),
}

#[derive(Clone)]
enum Naming {
    New,
    Rename(String),
    Alias(usize),
    Collection(String, Option<(usize, usize)>),
    RenameCollection(usize),
}

#[derive(Clone)]
enum Dialog {
    Details(usize),
    Name(Naming),
    Choose(Option<usize>, usize),
    Categories,
    Add,
    Remove(usize),
    RemoveCategory(String),
    Dissolve(usize),
}

#[derive(Clone)]
enum Destination {
    Category(String),
    Collection(String, String),
}

#[derive(PartialEq, Eq, Clone)]
enum DragTarget {
    Tile(usize, bool),
    Category(String),
}

struct TileDrag {
    source: usize,
    from: POINT,
    moved: bool,
    hover: Option<DragTarget>,
    since: Instant,
    edge: Option<(isize, Instant)>,
}

#[derive(Default)]
struct Controls {
    fields: BTreeMap<usize, HWND>,
    bounds: BTreeMap<usize, RECT>,
}

impl Controls {
    fn hwnd(&self, id: usize) -> HWND {
        self.fields[&id]
    }
}

struct View {
    window: HWND,
    owner: HWND,
    root: PathBuf,
    monitor: String,
    theme: Theme,
    backdrop: Option<GlassBackdrop>,
    backdrop_sample: Option<(RECT, u64, Theme, Instant)>,
    size: [i32; 2],
    scale: f64,
    assets: Library,
    entries: Vec<Entry>,
    icons: BTreeMap<String, Icon>,
    selected: Option<String>,
    collection: Option<String>,
    filtered: Vec<usize>,
    page: usize,
    query: String,
    notice: String,
    dialog: Option<Dialog>,
    focus_return: Option<usize>,
    pending: Option<Receiver<Scan>>,
    last_scan: Option<Instant>,
    receipts: VecDeque<LaunchReceipt>,
    pins: Vec<PathBuf>,
    dragging: Option<TileDrag>,
    pending_ole: Option<Entry>,
    controls: Controls,
    edit_font: Font,
}

fn window_text(window: HWND, text: &str) -> Result<()> {
    let wide: Vec<_> = text.encode_utf16().chain([0]).collect();
    unsafe {
        SetWindowTextW(window, PCWSTR(wide.as_ptr()))?;
    }
    Ok(())
}

fn read_text(window: HWND) -> String {
    let mut wide = [0u16; 512];
    let length = unsafe { GetWindowTextW(window, &mut wide) }.max(0) as usize;
    String::from_utf16_lossy(&wide[..length])
}

pub(crate) fn file(owner: HWND) -> Result<Option<PathBuf>> {
    choose_file(
        owner,
        w!("应用、快捷方式或文件\0*.*\0"),
        w!("添加到应用中心"),
    )
}

pub(crate) fn folder(owner: HWND) -> Result<Option<PathBuf>> {
    let _apartment = library::Apartment::enter();
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
        if let Err(error) = dialog.Show(Some(owner)) {
            if error.code().0 == 0x800704c7_u32 as i32 {
                return Ok(None);
            }
            return Err(error.into());
        }
        let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let copied = path.to_string();
        CoTaskMemFree(Some(path.0.cast()));
        Ok(Some(PathBuf::from(copied?)))
    }
}

impl View {
    fn px(&self, dip: f64) -> i32 {
        (dip * self.scale).round() as i32
    }

    fn place(&self, x: f64, y: f64, width: f64, height: f64) -> RECT {
        rect(self.px(x), self.px(y), self.px(width), self.px(height))
    }

    // The catalog scales with the window, the controls with the monitor DPI.
    // Keep the painted tabs and the real settings button on the same baseline.
    fn header(&self, x: f64, y: f64, width: f64, height: f64) -> RECT {
        let (left, _) = prismglass_display::chrome::header_insets(self.window);
        let center = ((16 * unsafe { GetDpiForWindow(self.window) }.max(96) + 48) / 96) as i32;
        let dx = (left + self.px(10.) - self.px(26.)).max(0);
        let dy = (center - self.px(35.)).max(-self.px(12.));
        rect(
            self.px(x) + dx,
            self.px(y) + dy,
            self.px(width),
            self.px(height),
        )
    }

    fn client(&self) -> RECT {
        rect(0, 0, self.size[0], self.size[1])
    }

    fn end(&self) -> f64 {
        f64::from(self.size[1]) / self.scale
    }

    fn width(&self) -> f64 {
        f64::from(self.size[0]) / self.scale
    }

    fn body(&self) -> RECT {
        self.place(25., 226., self.width() - 50., self.end() - 330.)
    }

    fn tile_bounds(&self, slot: usize) -> RECT {
        let columns = COLUMNS as f64;
        let rows = (PAGE / COLUMNS) as f64;
        let body = self.body();
        let space = 10.;
        let width = f64::from(body.right - body.left) / self.scale - 22.;
        let height = f64::from(body.bottom - body.top) / self.scale - 18.;
        let tile_width = (width - space * (columns - 1.)) / columns;
        let tile_height = (height - space * (rows - 1.)) / rows;
        self.place(
            36. + (slot % COLUMNS) as f64 * (tile_width + space),
            235. + (slot / COLUMNS) as f64 * (tile_height + space),
            tile_width,
            tile_height,
        )
    }

    fn page_count(&self) -> usize {
        self.filtered.len().div_ceil(PAGE).max(1)
    }

    fn displayed(&self, index: usize) -> Option<usize> {
        self.filtered.get(self.page * PAGE + index).copied()
    }

    fn search(&mut self) {
        let terms = self.query.trim();
        let mut rows: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, item)| !self.assets.excluded.contains(&item.id))
            .filter_map(|(index, item)| {
                if terms.is_empty() {
                    let folder = self.assets.parent(&item.id).map(|folder| &folder.id);
                    let in_view = folder == self.collection.as_ref()
                        && self
                            .selected
                            .as_ref()
                            .is_none_or(|name| name == self.assets.category(item));
                    (item.kind != Kind::Action && in_view).then_some((index, 0))
                } else {
                    item.rank(terms).map(|rank| (index, rank))
                }
            })
            .collect();
        if !terms.is_empty() {
            rows.sort_by_key(|&(_, score)| std::cmp::Reverse(score));
        }
        self.filtered = rows.into_iter().map(|(index, _)| index).collect();
        self.page = self.page.min(self.page_count() - 1);
    }

    fn start_scan(&mut self) -> Result<()> {
        if self.pending.is_some() {
            return Ok(());
        }
        let (send, receive) = mpsc::sync_channel(12);
        let paths = self.assets.added.clone();
        let known: Vec<_> = self.icons.keys().cloned().collect();
        thread::Builder::new()
            .name("PrismGlass application directory".into())
            .spawn(move || {
                let entries = library::discover(&paths);
                if send.send(Scan::Entries(entries.clone())).is_err() {
                    return;
                }
                let _apartment = windows::Win32::System::Com::COINIT_APARTMENTTHREADED;
                let entered =
                    unsafe { windows::Win32::System::Com::CoInitializeEx(None, _apartment) }
                        .is_ok();
                for entry in entries {
                    if known.contains(&entry.id) {
                        continue;
                    }
                    if let Some(icon) = Icon::load(&entry) {
                        if send.send(Scan::Icon(entry.id, icon)).is_err() {
                            break;
                        }
                    }
                }
                if entered {
                    unsafe {
                        windows::Win32::System::Com::CoUninitialize();
                    }
                }
            })?;
        self.pending = Some(receive);
        self.notice = "正在读取 Windows 应用目录…".into();
        unsafe {
            if SetTimer(Some(self.window), TIMER, 45, None) == 0 {
                return Err(windows::core::Error::from_win32().into());
            }
        }
        Ok(())
    }

    fn poll(&mut self) -> Result<()> {
        if self.dialog.is_some()
            || self.dragging.is_some()
            || unsafe { IsChild(self.window, GetCapture()).as_bool() }
        {
            return Ok(());
        }
        let mut refresh = false;
        let mut painted = false;
        for _ in 0..48 {
            match self.pending.as_ref().map(Receiver::try_recv) {
                Some(Ok(Scan::Entries(mut entries))) => {
                    self.assets.prepare(&mut entries);
                    self.entries = entries;
                    self.search();
                    self.notice = "准备就绪".into();
                    refresh = true;
                }
                Some(Ok(Scan::Icon(id, icon))) => {
                    self.icons.insert(id, icon);
                    painted = true;
                }
                Some(Err(TryRecvError::Empty)) => break,
                Some(Err(TryRecvError::Disconnected)) => {
                    self.pending = None;
                    self.last_scan = Some(Instant::now());
                    unsafe {
                        let _ = KillTimer(Some(self.window), TIMER);
                    }
                    break;
                }
                None => break,
            }
        }
        if refresh {
            self.layout()?;
        }
        if painted {
            unsafe {
                let _ = RedrawWindow(
                    Some(self.window),
                    None,
                    None,
                    RDW_INVALIDATE | RDW_ALLCHILDREN,
                );
            }
        }
        Ok(())
    }

    fn show_part(&mut self, id: usize, location: RECT, title: &str) -> Result<()> {
        let hwnd = self.controls.hwnd(id);
        if id != QUERY && id != NAME {
            window_text(hwnd, title)?;
        }
        self.controls.bounds.insert(id, location);
        unsafe {
            SetWindowPos(
                hwnd,
                None,
                location.left,
                location.top,
                location.right - location.left,
                location.bottom - location.top,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
            )?;
        }
        Ok(())
    }

    fn tab_names(&self) -> Vec<String> {
        let mut labels = vec!["全部".into()];
        labels.extend(self.assets.categories.iter().take(TABS - 1).cloned());
        if let Some(selected) = &self.selected {
            if !labels.contains(selected) && labels.len() == TABS {
                labels[TABS - 1] = selected.clone();
            }
        }
        labels
    }

    fn layout(&mut self) -> Result<()> {
        let previous = std::mem::take(&mut self.controls.bounds);
        let w = self.width();
        let h = self.end();
        if self.dialog.is_none() {
            self.show_part(SETTINGS, self.header(249., 21., 63., 28.), "设置")?;
            self.show_part(QUERY, self.place(43., 96., w - 160., 23.), "")?;
            self.show_part(ADD, self.place(w - 100., 84., 74., 44.), "+ 添加")?;
            self.show_part(EDIT, self.place(w - 93., 145., 67., 38.), "编辑")?;
            let mut x = 28.;
            for (row, title) in self.tab_names().into_iter().enumerate() {
                let width = (36. + title.chars().count() as f64 * 14.).min(105.);
                self.show_part(TAB + row, self.place(x, 145., width, 38.), &title)?;
                x += width + 6.;
            }
            self.show_part(CATEGORY_LIST, self.place(x, 145., 53., 38.), "分类")?;
            if self.collection.is_some() {
                self.show_part(BACK, self.place(29., 189., 72., 31.), "‹ 返回")?;
            }
            for slot in 0..PAGE {
                if let Some(index) = self.displayed(slot) {
                    let title = self.entries[index].title.clone();
                    self.show_part(TILE + slot, self.tile_bounds(slot), &title)?;
                }
            }
            self.show_part(PREV, self.place(w / 2. - 77., h - 94., 40., 35.), "上一页")?;
            self.show_part(NEXT, self.place(w / 2. + 37., h - 94., 40., 35.), "下一页")?;
            unsafe {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(
                    self.controls.hwnd(PREV),
                    self.page > 0,
                );
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(
                    self.controls.hwnd(NEXT),
                    self.page + 1 < self.page_count(),
                );
            }
        } else {
            let labels = self.dialog_buttons();
            let body = self.modal_bounds();
            let x = f64::from(body.left) / self.scale;
            let y = f64::from(body.top) / self.scale;
            let modal_width = f64::from(body.right - body.left) / self.scale;
            let has_name = matches!(self.dialog, Some(Dialog::Name(_)));
            if has_name {
                self.show_part(
                    NAME,
                    self.place(x + 30., y + 70., modal_width - 60., 27.),
                    "",
                )?;
            }
            for (row, (title, enabled)) in labels.iter().enumerate() {
                self.show_part(
                    ACTION + row,
                    self.place(
                        x + 24.,
                        y + if has_name { 116. } else { 94. } + row as f64 * 46.,
                        modal_width - 48.,
                        38.,
                    ),
                    title,
                )?;
                unsafe {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(
                        self.controls.hwnd(ACTION + row),
                        *enabled,
                    );
                }
            }
        }
        for id in previous
            .keys()
            .filter(|id| !self.controls.bounds.contains_key(id))
        {
            unsafe {
                let _ = ShowWindow(self.controls.hwnd(*id), SW_HIDE);
            }
        }
        unsafe {
            let _ = RedrawWindow(
                Some(self.window),
                None,
                None,
                RDW_INVALIDATE | RDW_ALLCHILDREN,
            );
        }
        Ok(())
    }

    fn change_page(&mut self, delta: isize) -> Result<()> {
        self.page = (self.page as isize + delta).clamp(0, self.page_count() as isize - 1) as usize;
        self.layout()
    }

    fn modal_bounds(&self) -> RECT {
        let rows = self.dialog_buttons().len();
        let height = if matches!(self.dialog, Some(Dialog::Name(_))) {
            225.
        } else {
            113. + rows as f64 * 46.
        };
        let width = (self.width() - 60.).min(410.);
        self.place(
            (self.width() - width) / 2.,
            (self.end() - height) / 2.,
            width,
            height,
        )
    }

    fn dialog_buttons(&self) -> Vec<(String, bool)> {
        let texts: Vec<(&str, bool)> = match self.dialog.as_ref() {
            Some(Dialog::Details(index)) if self.entries[*index].kind == Kind::Collection => vec![
                ("打开收纳文件夹", true),
                ("重命名文件夹", true),
                ("移动到分类…", true),
                ("解散收纳文件夹", true),
                ("关闭", true),
            ],
            Some(Dialog::Details(index)) => {
                let item = &self.entries[*index];
                let regular = item.kind != Kind::Action;
                let pinned = self
                    .pins
                    .iter()
                    .any(|path| item.matches_pin(&self.root, path));
                let mut actions = vec![
                    (
                        if item.available {
                            "打开"
                        } else {
                            "重新定位入口…"
                        },
                        true,
                    ),
                    (
                        if pinned {
                            "从本屏 Dock 取消固定"
                        } else {
                            "固定到本屏 Dock"
                        },
                        regular && (pinned || item.available),
                    ),
                    (
                        "打开所在位置",
                        item.kind != Kind::Packaged && regular && item.path.parent().is_some(),
                    ),
                    ("编辑搜索别名", regular),
                    ("移动到分类或文件夹…", regular),
                    ("移除收纳记录", regular),
                ];
                if self.assets.parent(&item.id).is_some() {
                    actions.push(("从收纳文件夹取出", true));
                }
                actions.push(("关闭", true));
                actions
            }
            Some(Dialog::Name(_)) => vec![("保存", true), ("取消", true)],
            Some(Dialog::Categories) => {
                let custom = self
                    .selected
                    .as_deref()
                    .is_some_and(|name| name != "未分类");
                let order = self.selected.as_ref().and_then(|selected| {
                    self.assets
                        .categories
                        .iter()
                        .position(|name| name == selected)
                });
                vec![
                    ("新建分类", true),
                    ("重命名当前分类", custom),
                    ("移除当前分类", custom),
                    ("向前移动分类", order.is_some_and(|index| index > 0)),
                    (
                        "向后移动分类",
                        order.is_some_and(|index| index + 1 < self.assets.categories.len()),
                    ),
                    ("在当前分类新建收纳文件夹…", true),
                    ("关闭", true),
                ]
            }
            Some(Dialog::Add) => vec![
                ("添加应用、快捷方式或文件…", true),
                ("添加文件夹…", true),
                ("新建收纳文件夹…", true),
                ("取消", true),
            ],
            Some(Dialog::Remove(_)) | Some(Dialog::RemoveCategory(_)) => {
                vec![("移除", true), ("取消", true)]
            }
            Some(Dialog::Dissolve(_)) => vec![("解散", true), ("取消", true)],
            Some(Dialog::Choose(item, page)) => {
                let destinations = self.destinations(*item);
                let mut choices: Vec<_> = destinations
                    .iter()
                    .skip(page * 5)
                    .take(5)
                    .map(|destination| {
                        (
                            match destination {
                                Destination::Category(name) => name.clone(),
                                Destination::Collection(id, category) => self
                                    .assets
                                    .collection(id)
                                    .map_or_else(String::new, |folder| {
                                        format!("{category} / {}", folder.name)
                                    }),
                            },
                            true,
                        )
                    })
                    .collect();
                choices.extend([
                    ("上一组".into(), *page > 0),
                    ("下一组".into(), (page + 1) * 5 < destinations.len()),
                    ("取消".into(), true),
                ]);
                return choices;
            }
            None => Vec::new(),
        };
        texts
            .into_iter()
            .map(|(label, enabled)| (label.into(), enabled))
            .collect()
    }

    fn destinations(&self, item: Option<usize>) -> Vec<Destination> {
        let mut categories: Vec<_> = self
            .assets
            .categories
            .iter()
            .cloned()
            .map(Destination::Category)
            .collect();
        if item.is_some_and(|index| self.entries[index].kind != Kind::Collection) {
            categories.extend(
                self.assets.collections.iter().map(|folder| {
                    Destination::Collection(folder.id.clone(), folder.category.clone())
                }),
            );
        }
        categories
    }

    fn dialog_title(&self) -> (&str, String) {
        match self.dialog.as_ref() {
            Some(Dialog::Details(index)) => {
                let item = &self.entries[*index];
                let detail = if item.kind == Kind::Collection {
                    format!(
                        "{} · {} 个项目",
                        self.assets.category(item),
                        self.member_count(&item.id)
                    )
                } else {
                    item.path.to_string_lossy().to_string()
                };
                (&item.title, detail)
            }
            Some(Dialog::Choose(Some(index), _)) => {
                ("移动收纳位置", self.entries[*index].title.clone())
            }
            Some(Dialog::Choose(None, _)) => ("应用分类", "选择要浏览的分类".into()),
            Some(Dialog::Name(Naming::New)) => ("新建分类", String::new()),
            Some(Dialog::Name(Naming::Rename(_))) => ("重命名分类", String::new()),
            Some(Dialog::Name(Naming::Alias(index))) => {
                ("编辑搜索别名", self.entries[*index].title.clone())
            }
            Some(Dialog::Name(Naming::Collection(_, _))) => ("新建收纳文件夹", String::new()),
            Some(Dialog::Name(Naming::RenameCollection(_))) => ("重命名收纳文件夹", String::new()),
            Some(Dialog::Categories) => (
                "编辑分类",
                self.selected.clone().unwrap_or_else(|| "全部".into()),
            ),
            Some(Dialog::Add) => ("添加到应用目录", "选择您要收纳的项目".into()),
            Some(Dialog::Remove(index)) => ("移除收纳记录", self.entries[*index].title.clone()),
            Some(Dialog::RemoveCategory(name)) => {
                ("移除分类", format!("{name} 的项目将移入未分类"))
            }
            Some(Dialog::Dissolve(index)) => (
                "解散收纳文件夹",
                format!("{} 中的项目将回到所属分类", self.entries[*index].title),
            ),
            None => ("", String::new()),
        }
    }

    fn focus(&self, id: usize) {
        if self.controls.bounds.contains_key(&id) {
            unsafe {
                let _ = SetFocus(Some(self.controls.hwnd(id)));
            }
        }
    }

    fn show_dialog(&mut self, dialog: Dialog) -> Result<()> {
        if self.dialog.is_none() {
            self.focus_return = self
                .controls
                .fields
                .iter()
                .find_map(|(id, hwnd)| (*hwnd == unsafe { GetFocus() }).then_some(*id));
        }
        let initial = match &dialog {
            Dialog::Name(Naming::Rename(name)) => Some(name.clone()),
            Dialog::Name(Naming::Alias(item)) => Some(
                self.assets
                    .aliases
                    .get(&self.entries[*item].id)
                    .cloned()
                    .unwrap_or_default(),
            ),
            Dialog::Name(Naming::New) => Some(String::new()),
            Dialog::Name(Naming::Collection(_, members)) => Some(if members.is_some() {
                "新建文件夹".into()
            } else {
                String::new()
            }),
            Dialog::Name(Naming::RenameCollection(item)) => Some(self.entries[*item].title.clone()),
            _ => None,
        };
        self.dialog = Some(dialog);
        if let Some(initial) = &initial {
            window_text(self.controls.hwnd(NAME), initial)?;
        }
        self.layout()?;
        if initial.is_some() {
            self.focus(NAME);
            unsafe {
                SendMessageW(
                    self.controls.hwnd(NAME),
                    EM_SETSEL,
                    Some(WPARAM(0)),
                    Some(LPARAM(-1)),
                );
            }
        } else {
            self.focus(ACTION);
        }
        Ok(())
    }

    fn close_dialog(&mut self) -> Result<()> {
        self.dialog = None;
        self.layout()?;
        let target = self
            .focus_return
            .take()
            .filter(|id| self.controls.bounds.contains_key(id))
            .unwrap_or(QUERY);
        self.focus(target);
        Ok(())
    }

    fn commit(&mut self, data: Library) -> Result<()> {
        data.save(&self.root)?;
        self.assets = data;
        Ok(())
    }

    fn member_count(&self, id: &str) -> usize {
        self.entries
            .iter()
            .filter(|entry| {
                self.assets
                    .locations
                    .get(&entry.id)
                    .is_some_and(|parent| parent == id)
            })
            .count()
    }

    fn move_item(&mut self, index: usize, destination: Destination) -> Result<()> {
        let mut data = self.assets.clone();
        let id = &self.entries[index].id;
        match destination {
            Destination::Category(category) => data.move_entry(id, category, None),
            Destination::Collection(folder, category) => {
                data.move_entry(id, category, Some(&folder))
            }
        }
        self.commit(data)?;
        if let Some(folder) = self
            .collection
            .as_ref()
            .and_then(|id| self.assets.collection(id))
        {
            self.selected = Some(folder.category.clone());
        }
        self.assets.prepare(&mut self.entries);
        self.search();
        Ok(())
    }

    fn place_before(&self, data: &mut Library, source: &str, target: &str) {
        let mut order: Vec<_> = self
            .entries
            .iter()
            .filter(|entry| entry.id != source && entry.kind != Kind::Action)
            .map(|entry| entry.id.clone())
            .collect();
        let at = order
            .iter()
            .position(|entry| entry == target)
            .unwrap_or(order.len());
        order.insert(at, source.to_owned());
        data.order = order;
    }

    fn new_collection(&mut self) -> Result<()> {
        self.show_dialog(Dialog::Name(Naming::Collection(
            self.selected.clone().unwrap_or_else(|| "未分类".into()),
            None,
        )))
    }

    fn back_collection(&mut self) -> Result<()> {
        self.collection = None;
        self.query.clear();
        self.page = 0;
        window_text(self.controls.hwnd(QUERY), "")?;
        self.search();
        self.layout()?;
        self.focus(QUERY);
        Ok(())
    }

    fn press_tile(&mut self, slot: usize, at: POINT) {
        if let Some(index) = self
            .displayed(slot)
            .filter(|&index| self.entries[index].kind != Kind::Action && self.dialog.is_none())
        {
            self.dragging = Some(TileDrag {
                source: index,
                from: at,
                moved: false,
                hover: None,
                since: Instant::now(),
                edge: None,
            });
        }
    }

    fn drag_target(&self, source: usize, at: POINT) -> Option<DragTarget> {
        if !self.query.is_empty() {
            return None;
        }
        let contains = |area: RECT| inside(area, at);
        let tabs = self.tab_names();
        if let Some(index) = (1..tabs.len()).find(|index| {
            self.controls
                .bounds
                .get(&(TAB + index))
                .copied()
                .is_some_and(contains)
        }) {
            return Some(DragTarget::Category(tabs[index].clone()));
        }
        let entry = &self.entries[source];
        for slot in 0..PAGE {
            let Some(target) = self.displayed(slot).filter(|target| *target != source) else {
                continue;
            };
            let area = self.tile_bounds(slot);
            if !inside(area, at) {
                continue;
            }
            let other = &self.entries[target];
            if entry.kind == Kind::Collection && other.kind == Kind::Collection {
                return Some(DragTarget::Tile(target, false));
            }
            let centered_x = ((2 * at.x - area.left - area.right).abs() as f64)
                < (area.right - area.left) as f64 * 0.56;
            let centered_y = ((2 * at.y - area.top - area.bottom).abs() as f64)
                < (area.bottom - area.top) as f64 * 0.60;
            let group = centered_x
                && centered_y
                && entry.kind != Kind::Collection
                && other.kind != Kind::Collection
                && self.assets.parent(&entry.id).is_none()
                && self.assets.parent(&other.id).is_none()
                && self.assets.category(entry) == self.assets.category(other);
            return Some(DragTarget::Tile(target, group));
        }
        None
    }

    fn drag_motion(&mut self, at: POINT, now: Instant) -> Result<bool> {
        let Some(mut drag) = self.dragging.take() else {
            return Ok(false);
        };
        if !drag.moved {
            if f64::from(at.x - drag.from.x).hypot(f64::from(at.y - drag.from.y)) < 7. * self.scale
            {
                self.dragging = Some(drag);
                return Ok(false);
            }
            drag.moved = true;
            self.notice = "拖到分类、收纳文件夹或 Dock · Esc 取消".into();
            unsafe {
                SetCapture(self.window);
                let _ = SetTimer(Some(self.window), DRAG_TIMER, 45, None);
            }
        }
        if !inside(self.client(), at) {
            let entry = &self.entries[drag.source];
            if entry.available && entry.kind != Kind::Collection {
                self.pending_ole = Some(entry.clone());
                self.end_drag();
                unsafe {
                    PostMessageW(Some(self.owner), dock_drop::BEGIN, WPARAM(0), LPARAM(0))?;
                }
                return Ok(true);
            }
        }
        let target = self.drag_target(drag.source, at);
        if drag.hover != target {
            drag.hover = target;
            drag.since = now;
        }
        let edge = [(PREV, -1), (NEXT, 1)]
            .into_iter()
            .find_map(|(id, direction)| {
                let available = if direction < 0 {
                    self.page > 0
                } else {
                    self.page + 1 < self.page_count()
                };
                (available
                    && self
                        .controls
                        .bounds
                        .get(&id)
                        .copied()
                        .is_some_and(|area| inside(area, at)))
                .then_some(direction)
            });
        if drag.edge.map(|(direction, _)| direction) != edge {
            drag.edge = edge.map(|direction| (direction, now));
        }
        self.dragging = Some(drag);
        self.repaint();
        Ok(true)
    }

    fn drag_tick(&mut self, now: Instant) -> Result<()> {
        let Some(drag) = self.dragging.as_mut().filter(|drag| drag.moved) else {
            return Ok(());
        };
        if let Some((direction, at)) = drag
            .edge
            .filter(|(_, at)| now.saturating_duration_since(*at) >= Duration::from_millis(600))
        {
            drag.edge = Some((direction, now));
            drag.hover = None;
            drag.since = at;
            self.change_page(direction)?;
        } else if matches!(drag.hover, Some(DragTarget::Tile(_, true)))
            && now.saturating_duration_since(drag.since) >= Duration::from_millis(550)
        {
            let hint = "松开鼠标，为新收纳文件夹命名";
            if self.notice != hint {
                self.notice = hint.into();
                self.repaint();
            }
        }
        Ok(())
    }

    fn end_drag(&mut self) {
        self.dragging = None;
        unsafe {
            let _ = KillTimer(Some(self.window), DRAG_TIMER);
            let capture = GetCapture();
            if capture == self.window || IsChild(self.window, capture).as_bool() {
                let _ = ReleaseCapture();
            }
        }
        self.notice.clear();
        self.repaint();
    }

    fn release_tile(&mut self, at: POINT, now: Instant) -> Result<bool> {
        let Some(drag) = self.dragging.take().filter(|drag| drag.moved) else {
            return Ok(false);
        };
        self.end_drag();
        let Some(target) = self.drag_target(drag.source, at) else {
            return Ok(true);
        };
        let source = &self.entries[drag.source];
        match target {
            DragTarget::Category(category) => {
                self.move_item(drag.source, Destination::Category(category))?
            }
            DragTarget::Tile(target, centered) => {
                let entry = &self.entries[target];
                if let Some(folder) = self
                    .assets
                    .collection(&entry.id)
                    .filter(|_| source.kind != Kind::Collection)
                {
                    self.move_item(
                        drag.source,
                        Destination::Collection(folder.id.clone(), folder.category.clone()),
                    )?;
                } else if centered
                    && drag.hover == Some(DragTarget::Tile(target, true))
                    && now.saturating_duration_since(drag.since) >= Duration::from_millis(550)
                {
                    self.show_dialog(Dialog::Name(Naming::Collection(
                        self.assets.category(source).into(),
                        Some((drag.source, target)),
                    )))?;
                    return Ok(true);
                } else {
                    let mut data = self.assets.clone();
                    self.place_before(&mut data, &source.id, &entry.id);
                    self.commit(data)?;
                    self.assets.prepare(&mut self.entries);
                    self.search();
                }
            }
        }
        self.layout()?;
        Ok(true)
    }

    fn repaint(&self) {
        unsafe {
            let _ = RedrawWindow(
                Some(self.window),
                None,
                None,
                RDW_INVALIDATE | RDW_ALLCHILDREN,
            );
        }
    }

    fn open_collection(&mut self, index: usize) -> Result<()> {
        let entry = &self.entries[index];
        self.selected = Some(self.assets.category(entry).into());
        self.collection = Some(entry.id.clone());
        self.query.clear();
        self.page = 0;
        window_text(self.controls.hwnd(QUERY), "")?;
        self.search();
        self.close_dialog()?;
        self.focus(QUERY);
        Ok(())
    }

    fn receipt(&mut self, item: &Entry, accepted: bool) {
        if self.receipts.len() >= 7 {
            self.receipts.pop_front();
        }
        self.receipts.push_back(LaunchReceipt {
            path: item.path.clone(),
            title: item.title.clone(),
            succeeded: accepted,
        });
    }

    fn activate(&mut self, index: usize) -> Result<()> {
        let entry = self.entries[index].clone();
        if entry.kind == Kind::Collection {
            return self.open_collection(index);
        }
        if !entry.available {
            return self.show_dialog(Dialog::Details(index));
        }
        if entry.id == "action:settings" {
            return self.open_settings();
        }
        let launch = entry.launch(self.window);
        self.receipt(&entry, launch.is_ok());
        launch?;
        self.hide()?;
        Ok(())
    }

    fn open_settings(&mut self) -> Result<()> {
        unsafe {
            PostMessageW(
                Some(self.owner),
                crate::preferences::COMMAND,
                WPARAM(crate::preferences::OPEN),
                LPARAM(self.window.0 as isize),
            )?;
        }
        self.hide()
    }

    fn hide(&mut self) -> Result<()> {
        self.end_drag();
        self.pending_ole = None;
        self.dialog = None;
        self.focus_return = None;
        unsafe {
            let _ = ShowWindow(self.window, SW_HIDE);
        }
        Ok(())
    }

    fn pin(&mut self, index: usize) -> Result<()> {
        let item = &self.entries[index];
        let mut settings = DockSettings::load(&self.root, &self.monitor)?;
        let notice = if let Some(saved) = settings
            .shortcuts
            .iter()
            .position(|saved| item.matches_pin(&self.root, saved))
        {
            settings.unpin(saved);
            "已从本屏 Dock 取消固定"
        } else {
            settings.pin(item.pin_path(&self.root)?)?;
            "已固定到本屏 Dock"
        };
        settings.save(&self.root, &self.monitor)?;
        self.pins = settings.shortcuts;
        self.notice = notice.into();
        unsafe {
            PostMessageW(Some(self.owner), PIN_CHANGED, WPARAM(0), LPARAM(0))?;
        }
        self.close_dialog()
    }

    fn pieces_changed(&mut self) -> Result<()> {
        self.close_dialog()?;
        self.pending = None;
        self.start_scan()
    }

    fn add_entry(&mut self, path: PathBuf) -> Result<()> {
        let mut data = self.assets.clone();
        if !data.added.contains(&path) {
            data.added.push(path.clone());
        }
        if let Some(item) = library::discover_entry(path) {
            data.excluded.remove(&item.id);
        }
        self.commit(data)?;
        self.pieces_changed()
    }

    fn repair(&mut self, item: usize) -> Result<()> {
        let Some(path) = file(self.window)? else {
            return Ok(());
        };
        let entry = library::discover_entry(path.clone()).ok_or("无法读取所选入口")?;
        let old = self.entries[item].id.clone();
        let mut data = self.assets.clone();
        data.excluded.insert(old.clone());
        data.excluded.remove(&entry.id);
        data.added.retain(|saved| saved != &self.entries[item].path);
        data.added.push(path);
        if let Some(alias) = data.aliases.remove(&old) {
            data.aliases.insert(entry.id.clone(), alias);
        }
        if let Some(category) = data.assignments.remove(&old) {
            data.assignments.insert(entry.id.clone(), category);
        }
        if let Some(folder) = data.locations.remove(&old) {
            data.locations.insert(entry.id, folder);
        }
        self.commit(data)?;
        self.pieces_changed()
    }

    fn dialog_action(&mut self, row: usize) -> Result<()> {
        let Some(dialog) = self.dialog.clone() else {
            return Ok(());
        };
        if !self
            .dialog_buttons()
            .get(row)
            .is_some_and(|(_, enabled)| *enabled)
        {
            return Ok(());
        }
        match dialog {
            Dialog::Details(index) if self.entries[index].kind == Kind::Collection => match row {
                0 => self.open_collection(index)?,
                1 => self.show_dialog(Dialog::Name(Naming::RenameCollection(index)))?,
                2 => self.show_dialog(Dialog::Choose(Some(index), 0))?,
                3 => self.show_dialog(Dialog::Dissolve(index))?,
                _ => self.close_dialog()?,
            },
            Dialog::Details(index) => match row {
                0 if self.entries[index].available => self.activate(index)?,
                0 => self.repair(index)?,
                1 => self.pin(index)?,
                2 => {
                    if let Some(path) = self.entries[index].path.parent() {
                        crate::local_tools::shell(self.window, &path.to_string_lossy())?;
                    }
                }
                3 => self.show_dialog(Dialog::Name(Naming::Alias(index)))?,
                4 => self.show_dialog(Dialog::Choose(Some(index), 0))?,
                5 => self.show_dialog(Dialog::Remove(index))?,
                6 if let Some(folder) = self.assets.parent(&self.entries[index].id) => {
                    self.move_item(index, Destination::Category(folder.category.clone()))?;
                    self.close_dialog()?;
                }
                _ => self.close_dialog()?,
            },
            Dialog::Categories => match row {
                0 => self.show_dialog(Dialog::Name(Naming::New))?,
                1 => self.show_dialog(Dialog::Name(Naming::Rename(
                    self.selected.clone().unwrap_or_default(),
                )))?,
                2 => self.show_dialog(Dialog::RemoveCategory(
                    self.selected.clone().unwrap_or_default(),
                ))?,
                3 | 4 => {
                    let mut data = self.assets.clone();
                    if let Some(index) = data
                        .categories
                        .iter()
                        .position(|name| Some(name) == self.selected.as_ref())
                    {
                        let next = if row == 3 { index - 1 } else { index + 1 };
                        data.categories.swap(index, next);
                        self.commit(data)?;
                    }
                    self.close_dialog()?;
                }
                5 => self.new_collection()?,
                _ => self.close_dialog()?,
            },
            Dialog::Choose(item, page) => {
                let destinations = self.destinations(item);
                let choices = destinations.len().saturating_sub(page * 5).min(5);
                if row < choices {
                    let destination = destinations[page * 5 + row].clone();
                    if let Some(index) = item {
                        self.move_item(index, destination)?;
                    } else if let Destination::Category(name) = destination {
                        self.selected = Some(name);
                        self.collection = None;
                        self.page = 0;
                    }
                    self.search();
                    self.close_dialog()?;
                } else if row == choices {
                    self.show_dialog(Dialog::Choose(item, page.saturating_sub(1)))?;
                } else if row == choices + 1 {
                    self.show_dialog(Dialog::Choose(item, page + 1))?;
                } else {
                    self.close_dialog()?;
                }
            }
            Dialog::Name(action) if row == 0 => {
                let value = read_text(self.controls.hwnd(NAME)).trim().to_string();
                let mut data = self.assets.clone();
                match action {
                    Naming::Alias(index) => {
                        if value.chars().count() > 256 {
                            return Err("别名最多 256 个字符".into());
                        }
                        let id = self.entries[index].id.clone();
                        if value.is_empty() {
                            data.aliases.remove(&id);
                        } else {
                            data.aliases.insert(id, value.clone());
                        }
                        self.commit(data)?;
                        self.entries[index].index(&value);
                    }
                    Naming::Collection(category, items) => {
                        if value.is_empty() || value.chars().count() > 80 {
                            return Err("收纳文件夹名称需为 1–80 个字符。".into());
                        }
                        let id = data.create_collection(value, category.clone())?;
                        if let Some((one, two)) = items {
                            for index in [one, two] {
                                data.move_entry(
                                    &self.entries[index].id,
                                    category.clone(),
                                    Some(&id),
                                );
                            }
                            self.place_before(&mut data, &id, &self.entries[two].id);
                        }
                        self.commit(data)?;
                        self.assets.prepare(&mut self.entries);
                    }
                    Naming::RenameCollection(index) => {
                        if value.is_empty() || value.chars().count() > 80 {
                            return Err("收纳文件夹名称需为 1–80 个字符。".into());
                        }
                        let saved = data
                            .collections
                            .iter_mut()
                            .find(|saved| saved.id == self.entries[index].id)
                            .ok_or("此收纳文件夹已移除。")?;
                        saved.name = value;
                        self.commit(data)?;
                        self.assets.prepare(&mut self.entries);
                    }
                    command => {
                        if value.is_empty()
                            || value.chars().count() > 80
                            || data.categories.contains(&value)
                        {
                            return Err("请输入尚未使用的 1–80 字分类名称。".into());
                        }
                        match command {
                            Naming::New => {
                                if data.categories.len() >= 24 {
                                    return Err("分类已满。".into());
                                }
                                data.categories.push(value.clone());
                            }
                            Naming::Rename(old) => {
                                if let Some(name) =
                                    data.categories.iter_mut().find(|name| **name == old)
                                {
                                    *name = value.clone();
                                }
                                for assigned in
                                    data.assignments.values_mut().filter(|name| **name == old)
                                {
                                    *assigned = value.clone();
                                }
                                for folder in data
                                    .collections
                                    .iter_mut()
                                    .filter(|folder| folder.category == old)
                                {
                                    folder.category = value.clone();
                                }
                            }
                            _ => unreachable!(),
                        }
                        self.commit(data)?;
                        self.selected = Some(value);
                        self.page = 0;
                    }
                }
                self.search();
                self.close_dialog()?;
            }
            Dialog::Add if row < 2 => {
                let selected = if row == 0 {
                    file(self.window)?
                } else {
                    folder(self.window)?
                };
                if let Some(path) = selected {
                    self.add_entry(path)?;
                }
            }
            Dialog::Add if row == 2 => self.new_collection()?,
            Dialog::Remove(index) if row == 0 => {
                let item = &self.entries[index];
                let mut data = self.assets.clone();
                data.excluded.insert(item.id.clone());
                data.added.retain(|path| path != &item.path);
                data.locations.remove(&item.id);
                self.commit(data)?;
                self.search();
                self.close_dialog()?;
            }
            Dialog::RemoveCategory(name) if row == 0 => {
                let mut data = self.assets.clone();
                data.categories.retain(|category| category != &name);
                data.assignments.retain(|_, category| category != &name);
                for folder in data
                    .collections
                    .iter_mut()
                    .filter(|folder| folder.category == name)
                {
                    folder.category = "未分类".into();
                }
                self.commit(data)?;
                self.selected = None;
                self.collection = None;
                self.search();
                self.close_dialog()?;
            }
            Dialog::Dissolve(index) if row == 0 => {
                let mut data = self.assets.clone();
                let id = &self.entries[index].id;
                data.dissolve(id);
                let open = self.collection.as_ref() == Some(id);
                self.commit(data)?;
                if open {
                    self.collection = None;
                }
                self.assets.prepare(&mut self.entries);
                self.search();
                self.close_dialog()?;
            }
            _ => self.close_dialog()?,
        }
        Ok(())
    }

    fn command(&mut self, id: usize, code: usize) -> Result<()> {
        if !matches!(id, QUERY | NAME) && code != 0 {
            return Ok(());
        }
        match id {
            QUERY if code == EN_CHANGE as usize && self.dialog.is_none() => {
                self.query = read_text(self.controls.hwnd(QUERY)).to_lowercase();
                self.page = 0;
                self.search();
                self.layout()?;
            }
            CLOSE => {
                if self.dialog.is_some() {
                    self.close_dialog()?
                } else {
                    self.hide()?
                }
            }
            SETTINGS => self.open_settings()?,
            ADD => self.show_dialog(Dialog::Add)?,
            EDIT => self.show_dialog(Dialog::Categories)?,
            CATEGORY_LIST => self.show_dialog(Dialog::Choose(None, 0))?,
            BACK => self.back_collection()?,
            PREV => self.change_page(-1)?,
            NEXT => self.change_page(1)?,
            id if (TAB..TAB + TABS).contains(&id) => {
                self.selected = (id != TAB)
                    .then(|| self.tab_names().get(id - TAB).cloned())
                    .flatten();
                self.collection = None;
                self.page = 0;
                if !self.query.is_empty() {
                    self.query.clear();
                    window_text(self.controls.hwnd(QUERY), "")?;
                }
                self.search();
                self.layout()?;
            }
            id if (TILE..TILE + PAGE).contains(&id) => {
                if self.dialog.is_none()
                    && let Some(index) = self.displayed(id - TILE)
                {
                    self.activate(index)?;
                }
            }
            id if (ACTION..ACTION + ACTIONS).contains(&id) => self.dialog_action(id - ACTION)?,
            _ => {}
        }
        Ok(())
    }

    fn keyboard(&mut self, message: &MSG) -> Result<bool> {
        if message.message == WM_MOUSEWHEEL && self.dialog.is_none() {
            self.change_page(if (message.wParam.0 >> 16) as i16 > 0 {
                -1
            } else {
                1
            })?;
            return Ok(true);
        }
        if message.message != WM_KEYDOWN
            && !(message.message == WM_SYSKEYDOWN && message.wParam.0 as u16 == VK_F10.0)
        {
            return Ok(false);
        }
        let key = message.wParam.0 as u16;
        if key == VK_ESCAPE.0 {
            if self.dragging.is_some() || self.pending_ole.is_some() {
                self.end_drag();
                self.pending_ole = None;
            } else if self.dialog.is_some() {
                self.close_dialog()?;
            } else if !self.query.is_empty() {
                self.query.clear();
                self.page = 0;
                window_text(self.controls.hwnd(QUERY), "")?;
                self.search();
                self.layout()?;
                self.focus(QUERY);
            } else if self.collection.is_some() {
                self.back_collection()?;
            } else {
                self.hide()?;
            }
            return Ok(true);
        }
        if self.dragging.as_ref().is_some_and(|drag| drag.moved) {
            return Ok(true);
        }
        if key == VK_K.0
            && self.dialog.is_none()
            && unsafe { GetKeyState(i32::from(VK_CONTROL.0)) } < 0
        {
            self.focus(QUERY);
            unsafe {
                SendMessageW(
                    self.controls.hwnd(QUERY),
                    EM_SETSEL,
                    Some(WPARAM(0)),
                    Some(LPARAM(-1)),
                );
            }
            return Ok(true);
        }
        let focused = unsafe { GetFocus() };
        if self.dialog.is_some() {
            if key == VK_RETURN.0 && focused == self.controls.hwnd(NAME) {
                self.dialog_action(0)?;
                return Ok(true);
            }
            return Ok(false);
        }
        let tile = (0..PAGE).find(|&slot| self.controls.hwnd(TILE + slot) == focused);
        if key == VK_APPS.0
            || (key == VK_F10.0 && unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0)
        {
            if let Some(index) = tile
                .and_then(|slot| self.displayed(slot))
                .or_else(|| self.displayed(0))
            {
                self.show_dialog(Dialog::Details(index))?;
            }
            return Ok(true);
        }
        if key == VK_RETURN.0 {
            if let Some(index) = tile.and_then(|slot| self.displayed(slot)).or_else(|| {
                (focused == self.controls.hwnd(QUERY))
                    .then(|| self.displayed(0))
                    .flatten()
            }) {
                self.activate(index)?;
                return Ok(true);
            }
        }
        if key == VK_NEXT.0 || key == VK_PRIOR.0 {
            self.change_page(if key == VK_NEXT.0 { 1 } else { -1 })?;
            self.focus(TILE);
            return Ok(true);
        }
        let step = if let Some(tile) = tile {
            let delta = match key {
                key if key == VK_LEFT.0 => -1,
                key if key == VK_RIGHT.0 => 1,
                key if key == VK_UP.0 => -(COLUMNS as isize),
                key if key == VK_DOWN.0 => COLUMNS as isize,
                _ => return Ok(false),
            };
            (tile as isize + delta).clamp(0, (PAGE - 1) as isize) as usize
        } else if key == VK_DOWN.0 && focused == self.controls.hwnd(QUERY) {
            0
        } else {
            return Ok(false);
        };
        if self.displayed(step).is_some() {
            self.focus(TILE + step);
        }
        Ok(true)
    }

    fn fit_client(&mut self) -> Result<()> {
        let mut area = RECT::default();
        unsafe {
            GetClientRect(self.window, &mut area)?;
        }
        self.size = [area.right, area.bottom];
        self.scale = (f64::from(area.right) / 1000.)
            .min(f64::from(area.bottom) / 720.)
            .max(0.35);
        // WM_SIZE can arrive while the main loop is suspended in a native
        // resize. Keep the last image until the host samples the new bounds.
        self.backdrop_sample = None;
        let font = Font::new(self.px(14.), false);
        for id in [QUERY, NAME] {
            unsafe {
                SendMessageW(
                    self.controls.hwnd(id),
                    WM_SETFONT,
                    Some(WPARAM(font.0.0 as usize)),
                    Some(LPARAM(0)),
                );
            }
        }
        self.edit_font = font;
        self.layout()
    }

    fn background(&self, dc: HDC, palette: &Palette) {
        if let Some(glass) = &self.backdrop {
            glass.paint_viewport(dc, self.client());
        } else {
            gradient(dc, self.client(), palette.top, palette.bottom);
            if self.theme == Theme::Astro {
                paint::glow(dc, self.client(), 18, [126, 147, 176]);
            }
        }
    }

    fn paint(&self, dc: HDC) {
        let palette = Palette::new(self.theme);
        let (w, h) = (self.width(), self.end());
        self.background(dc, &palette);
        fill(dc, self.place(1., 67., w - 2., 1.), palette.line);
        label(
            dc,
            self.header(26., 15., 25., 40.),
            "◈",
            palette.accent,
            self.px(24.),
            true,
            DT_LEFT,
        );
        label(
            dc,
            self.header(56., 16., 100., 40.),
            "PrismGlass",
            palette.ink,
            self.px(16.),
            true,
            DT_LEFT,
        );
        palette.face(
            dc,
            self.header(161., 18., 88., 34.),
            self.px(17.),
            Face::Selected,
            false,
        );
        label(
            dc,
            self.header(164., 18., 83., 34.),
            "应用中心",
            palette.ink,
            self.px(13.),
            true,
            DT_CENTER,
        );
        if self.dialog.is_none() {
            self.catalog(dc, &palette);
            let active_collection = self
                .collection
                .as_ref()
                .and_then(|id| self.assets.collection(id));
            let help = if let Some(collection) = active_collection {
                &collection.name
            } else if self.query.is_empty() {
                "应用、文件与文件夹 · 右键或 Shift+F10 管理"
            } else {
                "可用名称、中文拼音、首字母或搜索别名"
            };
            label(
                dc,
                self.place(
                    if active_collection.is_some() {
                        112.
                    } else {
                        33.
                    },
                    189.,
                    w - 120.,
                    29.,
                ),
                help,
                palette.soft,
                self.px(13.),
                false,
                DT_LEFT,
            );
            if self.filtered.is_empty() {
                let hint = if self.pending.is_some() {
                    "正在读取 Windows 应用目录…"
                } else if self.query.is_empty() {
                    "这里还没有项目"
                } else {
                    "没有找到匹配项目"
                };
                label(
                    dc,
                    self.body(),
                    hint,
                    palette.soft,
                    self.px(16.),
                    false,
                    DT_CENTER,
                );
            }
            let page = self.place(w / 2. - 26., h - 92., 52., 29.);
            palette.face(dc, page, self.px(14.), Face::Control, false);
            label(
                dc,
                page,
                &format!("{} / {}", self.page + 1, self.page_count()),
                palette.ink,
                self.px(12.),
                false,
                DT_CENTER,
            );
            label(
                dc,
                self.place(w - 145., h - 94., 120., 33.),
                &format!("{} 个项目", self.filtered.len()),
                palette.soft,
                self.px(12.),
                false,
                DT_RIGHT,
            );
        } else {
            label(
                dc,
                self.header(249., 21., 63., 28.),
                "设置",
                palette.soft,
                self.px(13.),
                false,
                DT_CENTER,
            );
            let shade = self.place(1., 68., w - 2., h - 107.);
            gradient(dc, shade, palette.shade, palette.panel);
            paint::softened(dc, shade, |backdrop| {
                self.background(backdrop, &palette);
                self.catalog(backdrop, &palette);
                for slot in 0..PAGE {
                    self.paint_button(
                        backdrop,
                        TILE + slot,
                        self.tile_bounds(slot),
                        false,
                        false,
                        false,
                    );
                }
            });
            let modal = self.modal_bounds();
            round(
                dc,
                modal,
                self.px(24.),
                self.dialog_color(&palette),
                Some(palette.line),
            );
            let x = f64::from(modal.left) / self.scale;
            let y = f64::from(modal.top) / self.scale;
            let width = f64::from(modal.right - modal.left) / self.scale;
            let (title, detail) = self.dialog_title();
            label(
                dc,
                self.place(x + 24., y + 17., width - 48., 35.),
                title,
                palette.ink,
                self.px(18.),
                true,
                DT_LEFT,
            );
            if matches!(self.dialog, Some(Dialog::Name(_))) {
                round(
                    dc,
                    self.place(x + 24., y + 62., width - 48., 46.),
                    self.px(12.),
                    palette.edit,
                    Some(palette.line),
                );
            } else {
                label(
                    dc,
                    self.place(x + 24., y + 55., width - 48., 28.),
                    &detail,
                    palette.soft,
                    self.px(12.),
                    false,
                    DT_LEFT,
                );
            }
        }
        fill(dc, self.place(1., h - 38., w - 2., 1.), palette.line);
        label(
            dc,
            self.place(23., h - 34., w * 0.60, 28.),
            &self.notice,
            palette.soft,
            self.px(12.),
            false,
            DT_LEFT,
        );
        label(
            dc,
            self.place(w - 303., h - 34., 280., 28.),
            "方向键选择 · Enter 打开 · Esc 返回",
            palette.soft,
            self.px(12.),
            false,
            DT_RIGHT,
        );
    }

    fn dialog_color(&self, palette: &Palette) -> paint::Color {
        self.backdrop.as_ref().map_or(palette.dialog, |glass| {
            palette.field(Some(glass), glass.sample_bounds(self.modal_bounds(), self.size))
        })
    }

    fn search_field(&self) -> RECT {
        self.place(25., 83., self.width() - 136., 46.)
    }

    fn search_color(&self, palette: &Palette) -> paint::Color {
        self.backdrop.as_ref().map_or(palette.edit, |glass| {
            palette.field(Some(glass), glass.sample_bounds(self.search_field(), self.size))
        })
    }

    fn catalog(&self, dc: HDC, palette: &Palette) {
        let field = self.search_field();
        round(
            dc,
            field,
            self.px(17.),
            self.search_color(palette),
            Some(
                if self.controls.fields.get(&QUERY).copied() == Some(unsafe { GetFocus() }) {
                    palette.accent
                } else {
                    palette.line
                },
            ),
        );
        if self.backdrop.is_none() {
            round(
                dc,
                self.body(),
                self.px(24.),
                palette.panel,
                Some(palette.line),
            );
        }
    }

    fn paint_button(
        &self,
        dc: HDC,
        id: usize,
        bounds: RECT,
        focused: bool,
        pressed: bool,
        disabled: bool,
    ) {
        let p = Palette::new(self.theme);
        let ink = if disabled { p.line } else { p.ink };
        if (TILE..TILE + PAGE).contains(&id) {
            if let Some(index) = self.displayed(id - TILE) {
                let entry = &self.entries[index];
                if let Some(glass) = &self.backdrop {
                    let source = self.tile_bounds(id - TILE);
                    glass.paint_child(dc, bounds, source, self.size);
                } else {
                    fill(dc, bounds, p.panel);
                }
                let hovered = self
                    .dragging
                    .as_ref()
                    .and_then(|drag| drag.hover.as_ref())
                    .is_some_and(
                        |target| matches!(target, DragTarget::Tile(target, _) if *target == index),
                    );
                if focused || pressed || hovered {
                    p.face(
                        dc,
                        inset(bounds, 1),
                        self.px(17.),
                        if pressed || hovered {
                            Face::Selected
                        } else {
                            Face::Hover
                        },
                        focused,
                    );
                }
                let width = bounds.right - bounds.left;
                let glyph = self.px(48.);
                let point = bounds.left + (width - glyph) / 2;
                let top = bounds.top + self.px(14.);
                if entry.kind == Kind::Collection {
                    round(
                        dc,
                        rect(point, top, glyph, glyph),
                        self.px(14.),
                        p.hover,
                        Some(p.line),
                    );
                    let cell = self.px(18.);
                    for (slot, child) in self
                        .entries
                        .iter()
                        .filter(|child| self.assets.locations.get(&child.id) == Some(&entry.id))
                        .take(4)
                        .enumerate()
                    {
                        let Some(icon) = self.icons.get(&child.id) else {
                            continue;
                        };
                        let x = point + self.px(5.) + (slot % 2) as i32 * (cell + self.px(2.));
                        let y = top + self.px(5.) + (slot / 2) as i32 * (cell + self.px(2.));
                        unsafe {
                            let _ =
                                DrawIconEx(dc, x, y, icon.handle(), cell, cell, 0, None, DI_NORMAL);
                        }
                    }
                } else if let Some(icon) = self.icons.get(&entry.id) {
                    unsafe {
                        let _ = DrawIconEx(
                            dc,
                            point,
                            top,
                            icon.handle(),
                            glyph,
                            glyph,
                            0,
                            None,
                            DI_NORMAL,
                        );
                    }
                } else {
                    let symbol = match entry.kind {
                        Kind::Directory => "▰",
                        Kind::File => "▤",
                        Kind::Action => "⚙",
                        _ => "◇",
                    };
                    label(
                        dc,
                        rect(point, top, glyph, glyph),
                        symbol,
                        p.soft,
                        self.px(30.),
                        false,
                        DT_CENTER,
                    );
                }
                let title = rect(
                    bounds.left + self.px(5.),
                    bounds.top + self.px(72.),
                    width - self.px(10.),
                    self.px(22.),
                );
                label(
                    dc,
                    title,
                    &entry.title,
                    p.ink,
                    self.px(13.),
                    true,
                    DT_CENTER,
                );
                if !entry.available {
                    label(
                        dc,
                        rect(bounds.left, bounds.top + self.px(93.), width, self.px(17.)),
                        "不可用 · 可修复",
                        [255, 207, 155],
                        self.px(11.),
                        false,
                        DT_CENTER,
                    );
                } else if entry.kind == Kind::Collection {
                    label(
                        dc,
                        rect(bounds.left, bounds.top + self.px(93.), width, self.px(17.)),
                        &format!("{} 个项目", self.member_count(&entry.id)),
                        p.soft,
                        self.px(11.),
                        false,
                        DT_CENTER,
                    );
                } else if !self.query.is_empty() {
                    let category = match entry.kind {
                        Kind::Action => "系统操作",
                        Kind::Directory => "文件夹",
                        Kind::File => "文件",
                        _ => self.assets.category(entry),
                    };
                    label(
                        dc,
                        rect(bounds.left, bounds.top + self.px(93.), width, self.px(17.)),
                        category,
                        p.soft,
                        self.px(11.),
                        false,
                        DT_CENTER,
                    );
                }
            }
            return;
        }
        let modal = id >= ACTION;
        if modal {
            fill(dc, bounds, self.dialog_color(&p));
        } else {
            let location = self.controls.bounds.get(&id).copied().unwrap_or(bounds);
            let height = self.size[1].max(1) as f32;
            let top = paint::mix(p.top, p.bottom, location.top as f32 / height);
            let bottom = paint::mix(p.top, p.bottom, location.bottom as f32 / height);
            if let Some(glass) = &self.backdrop {
                glass.paint_child(dc, bounds, location, self.size);
            } else {
                gradient(dc, bounds, top, bottom);
            }
        }
        let selected = (TAB..TAB + TABS).contains(&id)
            && ((id == TAB && self.selected.is_none())
                || self
                    .selected
                    .as_ref()
                    .is_some_and(|title| self.tab_names().get(id - TAB) == Some(title)));
        let style = if disabled {
            None
        } else if pressed || selected {
            Some(Face::Selected)
        } else if focused {
            Some(Face::Hover)
        } else if modal || matches!(id, ADD | EDIT | CATEGORY_LIST | BACK) {
            Some(Face::Control)
        } else {
            None
        };
        if let Some(style) = style {
            p.face(
                dc,
                inset(bounds, 1),
                self.px(if modal { 11. } else { 17. }),
                style,
                focused,
            );
        }
        let caption = match id {
            PREV => "‹".into(),
            NEXT => "›".into(),
            _ => read_text(self.controls.hwnd(id)),
        };
        let align = if modal && caption != "关闭" && caption != "取消" {
            DT_LEFT
        } else {
            DT_CENTER
        };
        let inner = if align == DT_LEFT {
            RECT {
                left: bounds.left + self.px(12.),
                ..bounds
            }
        } else {
            bounds
        };
        label(
            dc,
            inner,
            &caption,
            ink,
            self.px(if matches!(id, PREV | NEXT) { 23. } else { 14. }),
            selected,
            align,
        );
    }

    fn print_children(&self, dc: HDC) {
        let focused = unsafe { GetFocus() };
        let p = Palette::new(self.theme);
        for (&id, &bounds) in &self.controls.bounds {
            let hwnd = self.controls.hwnd(id);
            if id == QUERY || id == NAME {
                let entered = read_text(hwnd);
                let caption = if entered.is_empty() && id == QUERY {
                    "搜索应用、收纳文件和系统操作"
                } else {
                    &entered
                };
                label(dc, bounds, caption, p.soft, self.px(14.), false, DT_LEFT);
            } else {
                let disabled = id == PREV && self.page == 0
                    || id == NEXT && self.page + 1 >= self.page_count()
                    || id >= ACTION
                        && self
                            .dialog_buttons()
                            .get(id - ACTION)
                            .is_some_and(|(_, enabled)| !enabled);
                self.paint_button(dc, id, bounds, focused == hwnd, false, disabled);
            }
        }
    }

    fn error(&mut self, error: impl std::fmt::Display) {
        self.notice = error.to_string();
        unsafe {
            let _ = InvalidateRect(Some(self.window), None, false);
        }
    }
}

fn inside(bounds: RECT, point: POINT) -> bool {
    (bounds.left..bounds.right).contains(&point.x) && (bounds.top..bounds.bottom).contains(&point.y)
}

fn client_point(value: LPARAM) -> POINT {
    POINT {
        x: i32::from(value.0 as i16),
        y: i32::from((value.0 >> 16) as i16),
    }
}

unsafe extern "system" fn tile_proc(
    window: HWND,
    message: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        if message == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(window, Some(tile_proc), id);
            return DefSubclassProc(window, message, wp, lp);
        }
        if matches!(
            message,
            WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP | WM_CAPTURECHANGED | WM_CANCELMODE
        ) && let Some(cell) = (data as *const RefCell<View>).as_ref()
            && let Ok(mut view) = cell.try_borrow_mut()
        {
            let mut at = client_point(lp);
            // The tile's client origin is a child rectangle of the catalog window.
            if let Some(bounds) = view.controls.bounds.get(&id) {
                at.x += bounds.left;
                at.y += bounds.top;
            }
            let result = match message {
                WM_LBUTTONDOWN => {
                    view.press_tile(id - TILE, at);
                    Ok(false)
                }
                WM_MOUSEMOVE => view.drag_motion(at, Instant::now()),
                WM_LBUTTONUP => view.release_tile(at, Instant::now()),
                WM_CAPTURECHANGED | WM_CANCELMODE => {
                    view.end_drag();
                    Ok(false)
                }
                _ => Ok(false),
            };
            match result {
                Ok(true) => return LRESULT(0),
                Err(error) => {
                    view.error(error);
                    return LRESULT(0);
                }
                Ok(false) => {}
            }
        }
        DefSubclassProc(window, message, wp, lp)
    }
}

unsafe extern "system" fn wnd_proc(window: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if message == WM_NCCREATE {
            let create = &*(lp.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(window, GWLP_USERDATA, create.lpCreateParams as isize);
        }
        let Some(cell) =
            (GetWindowLongPtrW(window, GWLP_USERDATA) as *const RefCell<View>).as_ref()
        else {
            return DefWindowProcW(window, message, wp, lp);
        };
        let Ok(mut view) = cell.try_borrow_mut() else {
            return DefWindowProcW(window, message, wp, lp);
        };
        let result = match message {
            WM_CLOSE => view.command(CLOSE, 0),
            WM_GETMINMAXINFO if lp.0 != 0 => {
                let info = &mut *(lp.0 as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT { x: 560, y: 420 };
                Ok(())
            }
            prismglass_display::chrome::LAYOUT_CHANGED
                if view.controls.fields.contains_key(&QUERY) =>
            {
                view.layout()
            }
            WM_SIZE
                if wp.0 != SIZE_MINIMIZED as usize && view.controls.fields.contains_key(&QUERY) =>
            {
                view.fit_client()
            }
            WM_DPICHANGED if lp.0 != 0 => {
                let bounds = *(lp.0 as *const RECT);
                drop(view);
                let _ = SetWindowPos(
                    window,
                    None,
                    bounds.left,
                    bounds.top,
                    bounds.right - bounds.left,
                    bounds.bottom - bounds.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                return LRESULT(0);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(window, &mut paint);
                view.paint(dc);
                let _ = EndPaint(window, &paint);
                Ok(())
            }
            WM_PRINTCLIENT => {
                let dc = HDC(wp.0 as _);
                view.paint(dc);
                view.print_children(dc);
                Ok(())
            }
            WM_DRAWITEM if lp.0 != 0 => {
                let item = &*(lp.0 as *const DRAWITEMSTRUCT);
                view.paint_button(
                    item.hDC,
                    item.CtlID as usize,
                    item.rcItem,
                    item.itemState.0 & ODS_FOCUS.0 != 0,
                    item.itemState.0 & ODS_SELECTED.0 != 0,
                    item.itemState.0 & ODS_DISABLED.0 != 0,
                );
                return LRESULT(1);
            }
            WM_CTLCOLOREDIT => {
                let dc = HDC(wp.0 as _);
                let colors = Palette::new(view.theme);
                let field = if GetDlgCtrlID(HWND(lp.0 as _)) == QUERY as i32 {
                    view.search_color(&colors)
                } else {
                    colors.edit
                };
                return LRESULT(colors.edit_brush(dc, field));
            }
            WM_COMMAND
                if wp.0 & 0xffff == QUERY
                    && matches!((wp.0 >> 16) as u32, EN_SETFOCUS | EN_KILLFOCUS) =>
            {
                let _ = InvalidateRect(Some(window), Some(&view.search_field()), false);
                return LRESULT(0);
            }
            WM_COMMAND => view.command(wp.0 & 0xffff, wp.0 >> 16),
            WM_TIMER if wp.0 == TIMER => view.poll(),
            WM_TIMER if wp.0 == DRAG_TIMER => view.drag_tick(Instant::now()),
            WM_MOUSEMOVE if view.dragging.is_some() => view
                .drag_motion(client_point(lp), Instant::now())
                .map(|_| ()),
            WM_LBUTTONUP if view.dragging.is_some() => view
                .release_tile(client_point(lp), Instant::now())
                .map(|_| ()),
            WM_CANCELMODE | WM_CAPTURECHANGED => {
                view.end_drag();
                Ok(())
            }
            WM_CONTEXTMENU if view.dialog.is_none() => {
                let source = HWND(wp.0 as _);
                let slot = (0..PAGE).find(|&row| view.controls.hwnd(TILE + row) == source);
                if let Some(index) = slot.and_then(|row| view.displayed(row)) {
                    view.show_dialog(Dialog::Details(index))
                } else {
                    Ok(())
                }
            }
            WM_LBUTTONUP if view.dialog.is_some() => {
                let point = POINT {
                    x: i32::from(lp.0 as i16),
                    y: i32::from((lp.0 >> 16) as i16),
                };
                let card = view.modal_bounds();
                if !(card.left..card.right).contains(&point.x)
                    || !(card.top..card.bottom).contains(&point.y)
                {
                    view.close_dialog()
                } else {
                    Ok(())
                }
            }
            _ => {
                drop(view);
                return DefWindowProcW(window, message, wp, lp);
            }
        };
        if let Err(error) = result {
            view.error(error);
        }
        LRESULT(0)
    }
}

impl AppCenter {
    pub fn new(owner: HWND, root: PathBuf) -> Result<Self> {
        let (assets, notice) = match Library::load(&root) {
            Ok(assets) => (assets, String::new()),
            Err(error) => (Library::default(), error.to_string()),
        };
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            if GetClassInfoW(Some(instance), CLASS, &mut WNDCLASSW::default()).is_err()
                && RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(wnd_proc),
                    hInstance: instance,
                    lpszClassName: CLASS,
                    hCursor: LoadCursorW(None, IDC_ARROW)?,
                    ..Default::default()
                }) == 0
            {
                return Err(windows::core::Error::from_win32().into());
            }
            let mut state = Box::new(RefCell::new(View {
                window: HWND::default(),
                owner,
                root,
                monitor: String::new(),
                theme: Theme::Sky,
                backdrop: None,
                backdrop_sample: None,
                size: [1000, 720],
                scale: 1.,
                assets,
                entries: Vec::new(),
                icons: BTreeMap::new(),
                selected: None,
                collection: None,
                filtered: Vec::new(),
                page: 0,
                query: String::new(),
                notice,
                dialog: None,
                focus_return: None,
                pending: None,
                last_scan: None,
                receipts: VecDeque::new(),
                pins: Vec::new(),
                dragging: None,
                pending_ole: None,
                controls: Controls::default(),
                edit_font: Font::new(14, false),
            }));
            let window = CreateWindowExW(
                WS_EX_APPWINDOW | WS_EX_CONTROLPARENT,
                CLASS,
                w!("PrismGlass 应用中心"),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                0,
                0,
                1000,
                720,
                Some(owner),
                None,
                Some(instance),
                Some((&mut *state as *mut RefCell<View>).cast()),
            )?;
            let app = Self {
                window,
                view: state,
            };
            prismglass_display::chrome::attach(window, false)?;
            prismglass_display::chrome::set_drag_height(window, 44);
            let mut view = app.view.borrow_mut();
            view.window = window;
            let ids = [
                QUERY,
                NAME,
                ADD,
                EDIT,
                SETTINGS,
                PREV,
                NEXT,
                CATEGORY_LIST,
                BACK,
            ]
            .into_iter()
            .chain(TAB..TAB + TABS)
            .chain(TILE..TILE + PAGE)
            .chain(ACTION..ACTION + ACTIONS);
            for id in ids {
                let edit = matches!(id, QUERY | NAME);
                let control = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    if edit { w!("Edit") } else { w!("Button") },
                    w!(""),
                    WS_CHILD
                        | WS_TABSTOP
                        | WINDOW_STYLE(if edit {
                            ES_AUTOHSCROLL as u32
                        } else {
                            BS_OWNERDRAW as u32
                        }),
                    0,
                    0,
                    10,
                    10,
                    Some(window),
                    Some(HMENU(id as _)),
                    Some(instance),
                    None,
                )?;
                view.controls.fields.insert(id, control);
                if (TILE..TILE + PAGE).contains(&id)
                    && !SetWindowSubclass(
                        control,
                        Some(tile_proc),
                        id,
                        (&*app.view as *const RefCell<View>) as usize,
                    )
                    .as_bool()
                {
                    return Err("无法建立应用图标的拖放输入。".into());
                }
                if edit {
                    let placeholder = if id == QUERY {
                        w!("搜索应用、收纳文件和系统操作")
                    } else {
                        w!("输入名称或别名")
                    };
                    SendMessageW(
                        control,
                        EM_SETCUEBANNER,
                        Some(WPARAM(1)),
                        Some(LPARAM(placeholder.as_ptr() as isize)),
                    );
                    SendMessageW(control, EM_LIMITTEXT, Some(WPARAM(256)), None);
                }
            }
            drop(view);
            Ok(app)
        }
    }

    pub fn show(&self, bounds: Rect, monitor: &str, theme: Theme) -> Result<()> {
        prismglass_display::chrome::set_dark(self.window, theme == Theme::Astro);
        let mut view = self.view.borrow_mut();
        view.monitor = monitor.to_owned();
        view.pins = DockSettings::load(&view.root, monitor)
            .map(|settings| settings.shortcuts)
            .unwrap_or_default();
        if view.theme != theme {
            view.theme = theme;
            view.backdrop = None;
            view.backdrop_sample = None;
        }
        view.dialog = None;
        view.search();
        if view
            .last_scan
            .is_none_or(|scan| scan.elapsed() > Duration::from_secs(60))
        {
            view.start_scan()?;
        }
        unsafe {
            if IsIconic(self.window).as_bool() || IsZoomed(self.window).as_bool() {
                let _ = ShowWindow(self.window, SW_RESTORE);
            }
            SetWindowPos(
                self.window,
                Some(HWND_TOPMOST),
                bounds.left.round() as i32,
                bounds.top.round() as i32,
                bounds.width().round() as i32,
                bounds.height().round() as i32,
                SWP_NOACTIVATE,
            )?;
        }
        view.fit_client()?;
        unsafe {
            let _ = ShowWindow(self.window, SW_SHOW);
            let _ = SetForegroundWindow(self.window);
        }
        view.focus(QUERY);
        Ok(())
    }

    pub(crate) fn backdrop_bounds(&self) -> Option<RECT> {
        if !unsafe { IsWindowVisible(self.window) }.as_bool()
            || unsafe { IsIconic(self.window) }.as_bool()
        {
            return None;
        }
        let mut area = RECT::default();
        let mut origin = POINT::default();
        unsafe {
            GetClientRect(self.window, &mut area).ok()?;
            ClientToScreen(self.window, &mut origin).ok().ok()?;
            let _ = OffsetRect(&mut area, origin.x, origin.y);
        }
        Some(area)
    }

    pub(crate) fn needs_backdrop(
        &self,
        area: RECT,
        generation: u64,
        theme: Theme,
        now: Instant,
    ) -> bool {
        self.view
            .borrow()
            .backdrop_sample
            .is_none_or(|(old, sampled, old_theme, at)| {
                area != old
                    || old_theme != theme
                    || sampled != generation
                        && now.saturating_duration_since(at) >= Duration::from_millis(250)
            })
    }

    pub(crate) fn set_backdrop(
        &self,
        area: RECT,
        generation: u64,
        theme: Theme,
        now: Instant,
        glass: Option<GlassBackdrop>,
    ) {
        prismglass_display::chrome::set_dark(self.window, theme == Theme::Astro);
        let mut view = self.view.borrow_mut();
        view.theme = theme;
        view.backdrop_sample = Some((area, generation, theme, now));
        view.backdrop = glass;
        drop(view);
        let _ = unsafe {
            RedrawWindow(
                Some(self.window),
                None,
                None,
                RDW_INVALIDATE | RDW_ALLCHILDREN,
            )
        };
    }

    pub fn handles(&self, message: &MSG) -> bool {
        if !unsafe {
            IsWindowVisible(self.window).as_bool()
                && (message.hwnd == self.window || IsChild(self.window, message.hwnd).as_bool())
        } {
            return false;
        }
        let handled = {
            let mut view = self.view.borrow_mut();
            match view.keyboard(message) {
                Ok(handled) => handled,
                Err(error) => {
                    view.error(error);
                    true
                }
            }
        };
        handled || unsafe { IsDialogMessageW(self.window, message).as_bool() }
    }

    pub fn take_launch_receipts(&self) -> Vec<LaunchReceipt> {
        self.view.borrow_mut().receipts.drain(..).collect()
    }

    pub fn prepare_app_drag(&self) -> Result<Option<PathBuf>> {
        let mut view = self.view.borrow_mut();
        view.pending_ole
            .take()
            .map(|entry| entry.pin_path(&view.root))
            .transpose()
    }

    pub fn report_app_drop(&self, result: Result<()>) {
        let mut view = self.view.borrow_mut();
        if let Err(error) = result {
            view.error(error);
        } else {
            if let Ok(settings) = DockSettings::load(&view.root, &view.monitor) {
                view.pins = settings.shortcuts;
            }
            view.notice = "应用已固定到放置位置的 Dock".into();
            view.repaint();
        }
    }

    pub fn verify_open_and_close(&self) -> Result<()> {
        if !unsafe { IsWindowVisible(self.window).as_bool() } {
            return Err("The App Center did not open from the native Dock click".into());
        }
        unsafe {
            SendMessageW(self.window, WM_CLOSE, None, None);
        }
        Ok(())
    }

    pub fn verify_reviews(
        &self,
        output: Option<&Path>,
        installed_link: Option<&Path>,
    ) -> Result<()> {
        crate::host::require_isolated_desktop()?;
        if output.is_none() && installed_link.is_none() {
            return self.verify_open_and_close();
        }
        let (mut bounds, monitor) = {
            let view = self.view.borrow();
            (RECT::default(), view.monitor.clone())
        };
        unsafe {
            GetWindowRect(self.window, &mut bounds)?;
        }
        let usable = Rect {
            left: bounds.left.into(),
            top: bounds.top.into(),
            right: bounds.right.into(),
            bottom: bounds.bottom.into(),
        };
        let starting = Instant::now();
        if let Some(path) = installed_link {
            let mut view = self.view.borrow_mut();
            view.assets.added.push(path.to_owned());
            view.pending = None;
            view.start_scan()?;
        }
        loop {
            {
                let mut view = self.view.borrow_mut();
                view.poll()?;
                let first_page = view.filtered.iter().take(PAGE);
                let icons_loaded = first_page
                    .clone()
                    .filter(|&&index| view.icons.contains_key(&view.entries[index].id))
                    .count();
                if view.filtered.len() >= 12
                    && icons_loaded >= 12
                    && (view.pending.is_none() || icons_loaded >= first_page.count())
                    && installed_link
                        .is_none_or(|link| view.entries.iter().any(|entry| entry.path == link))
                {
                    break;
                }
            }
            if starting.elapsed() > Duration::from_secs(6) {
                return Err(
                    "The native application catalog timed out during isolated verification.".into(),
                );
            }
            thread::sleep(Duration::from_millis(25));
        }
        if let Some(output) = output {
            fs::create_dir_all(output)?;
            for (theme, name) in [(Theme::Sky, "sky"), (Theme::Astro, "astro")] {
                self.show(usable, &monitor, theme)?;
                paint::capture(self.window, &output.join(format!("app-center-{name}.png")))?;
                let mut view = self.view.borrow_mut();
                let installed = view.filtered.iter().copied().take(PAGE).filter(|&index| {
                    let item = &view.entries[index];
                    matches!(item.kind, Kind::App | Kind::Packaged)
                        && view.icons.contains_key(&item.id)
                });
                let visible = installed
                    .clone()
                    .find(|&index| view.entries[index].title == "ChatGPT")
                    .or_else(|| installed.clone().next())
                    .ok_or("No extracted Shell icon was visible on the first page.")?;
                view.show_dialog(Dialog::Details(visible))?;
                drop(view);
                paint::capture(
                    self.window,
                    &output.join(format!("app-center-dialog-{name}.png")),
                )?;
                self.view.borrow_mut().close_dialog()?;
            }
        }
        if let Some(link) = installed_link {
            let view = self.view.borrow();
            let fixture = view
                .entries
                .iter()
                .position(|entry| entry.path == link)
                .ok_or("The catalog could not resolve its controlled shortcut.")?;
            let query = view.entries[fixture].title.clone();
            drop(view);
            let control = self.view.borrow().controls.hwnd(QUERY);
            window_text(control, &query)?;
            let mut filtered = self.view.borrow_mut();
            let slot = filtered
                .filtered
                .iter()
                .position(|&index| index == fixture)
                .filter(|&slot| slot < PAGE)
                .ok_or("The real native search edit did not find the controlled shortcut.")?;
            let path = filtered.entries[fixture].pin_destination(&filtered.root);
            let mut settings = DockSettings::load(&filtered.root, &filtered.monitor)?;
            if let Some(existing) = settings.shortcuts.iter().position(|saved| *saved == path) {
                settings.unpin(existing);
                settings.save(&filtered.root, &filtered.monitor)?;
            }
            filtered.pins = settings.shortcuts;
            let tile = filtered.controls.hwnd(TILE + slot);
            let pin = filtered.controls.hwnd(ACTION + 1);
            let move_to = filtered.controls.hwnd(ACTION + 4);
            let data_root = filtered.root.clone();
            let display = filtered.monitor.clone();
            let fixture_id = filtered.entries[fixture].id.clone();
            drop(filtered);
            unsafe {
                let _ = SetActiveWindow(self.window);
                let _ = SetFocus(Some(tile));
            }
            let context = MSG {
                hwnd: tile,
                message: WM_KEYDOWN,
                wParam: WPARAM(usize::from(VK_APPS.0)),
                ..Default::default()
            };
            if !self.handles(&context)
                || !matches!(self.view.borrow().dialog, Some(Dialog::Details(index)) if index == fixture)
            {
                return Err(
                    "The application tile keyboard menu did not open on its focused HWND.".into(),
                );
            }
            unsafe {
                SendMessageW(move_to, BM_CLICK, None, None);
            }
            let category = self.view.borrow().controls.hwnd(ACTION + 3);
            unsafe {
                SendMessageW(category, BM_CLICK, None, None);
            }
            let data = Library::load(&data_root)?;
            if !data
                .assignments
                .get(&fixture_id)
                .is_some_and(|name| name == "工作")
            {
                return Err(
                    "The native category menu did not save the window's chosen category.".into(),
                );
            }
            unsafe {
                let _ = SetFocus(Some(tile));
            }
            if !self.handles(&context)
                || !matches!(self.view.borrow().dialog, Some(Dialog::Details(index)) if index == fixture)
            {
                return Err(
                    "The application tile keyboard menu did not reopen after classification."
                        .into(),
                );
            }
            unsafe {
                SendMessageW(pin, BM_CLICK, None, None);
            }
            let saved = DockSettings::load(&data_root, &display)?;
            if !saved.shortcuts.contains(&path) {
                return Err("App Center did not pin to the selected screen.".into());
            }
            unsafe {
                SendMessageW(tile, BM_CLICK, None, None);
            }
            if !self
                .take_launch_receipts()
                .iter()
                .any(|receipt| receipt.succeeded && receipt.path == link)
            {
                return Err(
                    "The real application tile did not dispatch its original shortcut.".into(),
                );
            }
            println!(
                "Native app center · actual edit filtered the controlled shortcut · keyboard menu opened twice · 工作 category persisted · fixed on selected monitor · original launch path dispatched"
            );
            self.show(usable, &monitor, Theme::Astro)?;
            self.verify_collections(output)?;
        } else {
            self.view.borrow_mut().hide()?;
        }
        println!(
            "Native app center · {} discovered applications/files · {} actual Shell icons · two themes{}",
            self.view.borrow().entries.len(),
            self.view.borrow().icons.len(),
            if output.is_some() {
                " captured from HWND"
            } else {
                ""
            }
        );
        Ok(())
    }
}

impl Drop for AppCenter {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.window);
        }
    }
}
