use super::*;
use crate::personal::{DECOR_COSTS, DECORS, Garden, Link, Note, PLANT_COSTS, PLANTS, STAGES};
use manager::Palette;
use std::cell::Cell;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus};
use windows::Win32::{
    System::SystemServices::SS_OWNERDRAW,
    UI::Controls::{
        EM_GETLINECOUNT, EM_GETRECT, ODS_FOCUS, ODS_SELECTED, ODT_LISTBOX, ODT_STATIC,
        SetWindowTheme, ShowScrollBar,
    },
};

const CLASS_NAME: PCWSTR = w!("PrismGlassPersonalTools");
const DESIGN: (i32, i32) = (400, 612);
const TAB: usize = 1000;
const PRIMARY: usize = 1010;
const SECONDARY: usize = 1011;
const REMOVE: usize = 1012;
const RENAME: usize = 1013;
const DECOR: usize = 1014;
const CLAIM: usize = 1015;
const RESTORE: usize = 1016;
const EDIT_LINK: usize = 1017;
const CANCEL_LINK: usize = 1018;
const LIST: usize = 1020;
const EMPTY_HINT: usize = 1021;
const REFRESH_PAGE: u32 = WM_APP + 1;
const BG_BRUSH: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(0);
const FIELD_BRUSH: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(size_of::<isize>() as i32);
const BG_COLOR: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(2 * FIELD_BRUSH.0);
const FIELD_COLOR: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(3 * FIELD_BRUSH.0);
const LABEL_INK: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(4 * FIELD_BRUSH.0);
const FIELD_INK: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(5 * FIELD_BRUSH.0);
const PATTERN: WINDOW_LONG_PTR_INDEX = WINDOW_LONG_PTR_INDEX(6 * FIELD_BRUSH.0);

// WM_PRINT can offset a child's logical origin through either the window or
// the viewport. A pattern brush takes device coordinates on both paths.
fn align_pattern(parent: HWND, child: HWND, dc: HDC) {
    let mut at = POINT::default();
    let mut origin = [POINT::default()];
    unsafe {
        if ClientToScreen(child, &mut at).as_bool()
            && ScreenToClient(parent, &mut at).as_bool()
            && LPtoDP(dc, &mut origin).as_bool()
        {
            let _ = SetBrushOrgEx(dc, origin[0].x - at.x, origin[0].y - at.y, None);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Notes,
    Tasks,
    Countdown,
    Links,
    Garden,
}

const PAGES: [Page; 5] = [
    Page::Notes,
    Page::Tasks,
    Page::Countdown,
    Page::Links,
    Page::Garden,
];
const LABELS: [&str; 5] = ["随手记", "事项", "倒数日", "收藏链接", "生态瓶"];

#[derive(Clone, Copy, Default)]
pub(super) enum Update {
    #[default]
    None,
    Tasks,
    Countdown,
}

struct Control {
    handle: HWND,
    rect: (i32, i32, i32, i32),
}

pub(super) struct Panel {
    pub(super) hwnd: HWND,
    instance: HINSTANCE,
    tabs: Vec<Control>,
    body: Vec<Control>,
    page: Page,
    note: Option<Note>,
    draft: Option<String>,
    link_edit: Option<(usize, Link)>,
    input: HWND,
    second_input: HWND,
    list: HWND,
    decor: HWND,
    achievement: HWND,
    status: HWND,
    font: Cell<HFONT>,
    brushes: Cell<[HBRUSH; 2]>,
    palette: Cell<Option<Palette>>,
    garden_image: RefCell<Option<(i32, Raster)>>,
}

impl State {
    pub(super) fn add_task(&mut self, value: &str) -> io::Result<()> {
        let title = value.trim().to_owned();
        if !valid_title(&title) || self.data.tasks.len() >= 50 {
            return Err(io::Error::other("事项最多 50 条，每条不超过 120 字。"));
        }
        self.edit(|data| {
            data.tasks.push(Task { title, done: false });
            Ok(())
        })
    }

    fn set_date(&mut self, title: &str, date: Option<&str>) -> io::Result<()> {
        let title = title.trim();
        let date = date.map(str::trim);
        if date.is_some_and(|date| {
            parse_date(date).is_none() || !valid_title(title) || title.encode_utf16().count() > 60
        }) {
            return Err(io::Error::other("请选择有效日期并输入不超过 60 字符的名称"));
        }
        self.edit(|data| {
            data.target = date.map(str::to_owned);
            data.target_title = date.map_or_else(String::new, |_| title.to_owned());
            Ok(())
        })
    }

    fn restore_link(&mut self, expected: Option<(&str, &str)>) -> io::Result<()> {
        self.edit(|data| {
            if data.links.len() >= 60 {
                return Err(io::Error::other("最多收藏 60 项"));
            }
            let link = data
                .removed_link
                .as_ref()
                .filter(|l| expected.is_none_or(|(name, url)| l.title == name && l.url == url))
                .ok_or_else(|| io::Error::other("已移除的链接已变化，请刷新后重试"))?;
            data.links.push(link.clone());
            data.removed_link = None;
            Ok(())
        })
    }
}

#[cfg(test)]
#[test]
fn file_shelf_personal_limits_and_legacy_data() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut state = State::open(root).unwrap();
    let title = "题".repeat(60);
    let long = "题".repeat(61);
    let url = "https://example.org/本地";
    assert!(state.set_date("", Some("2028-02-29")).is_err());
    assert!(state.set_date(&long, Some("2028-02-29")).is_err());
    state.set_date(&title, Some("2028-02-29")).unwrap();
    assert!(state.add_link(&long, url).is_err());
    let link = crate::personal::Link {
        title: title.clone(),
        url: url.to_owned(),
    };
    state.data.links = vec![link; 59];
    state.add_link(&title, url).unwrap();
    assert!(state.add_link(&title, url).is_err());
    assert!(state.add_task(&"题".repeat(121)).is_err());
    let task = Task {
        title: title.clone(),
        done: false,
    };
    state.data.tasks = vec![task.clone(); 49];
    state.add_task(&"题".repeat(120)).unwrap();
    assert!(state.add_task(&title).is_err());
    state.data.tasks.push(task);
    state.save().unwrap();
    drop(state);
    let mut state = State::open(root).unwrap();
    assert_eq!(state.data.links.len(), 60);
    assert_eq!(state.data.tasks.len(), 51);
    assert!(state.add_task(&title).is_err());
}

impl Host {
    pub(super) fn sidebar_action(&mut self, action: SidebarAction) -> io::Result<Option<Page>> {
        let state = &mut self.state;
        let remove = matches!(
            &action,
            SidebarAction::RemoveTask { .. } | SidebarAction::RemoveLink { .. }
        );
        let page = match action {
            SidebarAction::SaveNote { previous, text } => {
                let mut note = Note::read(&state.notes())?;
                if note.text != previous {
                    return Err(io::Error::other("随手记已从其他入口更新，当前草稿已保留"));
                }
                note.save(&state.notes(), &text)?;
                Page::Notes
            }
            SidebarAction::AddTask(value) => {
                state.add_task(&value)?;
                Page::Tasks
            }
            SidebarAction::CompleteTask(value) => {
                state.edit(|data| {
                    let task = data
                        .tasks
                        .iter_mut()
                        .filter(|t| !t.done)
                        .take(3)
                        .find(|t| t.title == value)
                        .ok_or_else(|| io::Error::other("待办已更新，请刷新后重试"))?;
                    task.done = true;
                    Ok(())
                })?;
                Page::Tasks
            }
            SidebarAction::ToggleTask { index, title, done }
            | SidebarAction::RemoveTask { index, title, done } => {
                state.edit(|data| {
                    let task = data
                        .tasks
                        .get_mut(index)
                        .filter(|t| t.title == title && t.done == done)
                        .ok_or_else(|| io::Error::other("待办已更新，请刷新后重试"))?;
                    if remove {
                        data.tasks.remove(index);
                    } else {
                        task.done = !done;
                    }
                    Ok(())
                })?;
                Page::Tasks
            }
            SidebarAction::AddLink { title, url } => {
                state.add_link(&title, &url)?;
                Page::Links
            }
            SidebarAction::EditLink { index, previous_title, previous_url, title, url } => {
                state.edit_link(index, &Link { title: previous_title, url: previous_url }, &title, &url)?;
                Page::Links
            }
            SidebarAction::OpenLink(title) => {
                let mut matches = state
                    .data
                    .links
                    .iter()
                    .enumerate()
                    .filter(|(_, link)| link.title == title);
                let (_, link) = matches
                    .next()
                    .filter(|(index, _)| *index < 3)
                    .ok_or_else(|| io::Error::other("收藏链接已更新，请刷新后重试"))?;
                if matches.next().is_some() {
                    return Err(io::Error::other(
                        "有多个同名链接，请在个人工具的收藏链接页选择",
                    ));
                }
                platform::launch(self.manager, &link.url, None)?;
                return Ok(None);
            }
            SidebarAction::OpenLinkAt { index, title, url }
            | SidebarAction::RemoveLink { index, title, url } => {
                let link = state
                    .data
                    .links
                    .get(index)
                    .filter(|link| link.title == title && link.url == url)
                    .ok_or_else(|| io::Error::other("收藏链接已更新，请刷新后重试"))?;
                if !remove {
                    platform::launch(self.manager, &link.url, None)?;
                    return Ok(None);
                }
                state.edit(|data| {
                    data.removed_link = Some(data.links.remove(index));
                    Ok(())
                })?;
                Page::Links
            }
            SidebarAction::RestoreLink { title, url } => {
                state.restore_link(Some((&title, &url)))?;
                Page::Links
            }
            SidebarAction::SaveDate { title, date } => {
                state.set_date(&title, Some(&date))?;
                Page::Countdown
            }
            SidebarAction::Water => {
                state.edit(|data| data.garden.water())?;
                Page::Garden
            }
        };
        Ok(Some(page))
    }
}

impl Panel {
    pub(super) fn sync_page(&mut self, page: Page, state: &State) -> io::Result<()> {
        if page == Page::Notes {
            let draft = if self.page == Page::Notes {
                text(self.input)
            } else {
                self.draft.clone().unwrap_or_default()
            };
            if self
                .note
                .as_ref()
                .is_some_and(|old| edit_note(&old.text) != draft)
            {
                if self.page == Page::Notes {
                    self.report("侧栏已更新随手记 · 当前草稿已保留")?;
                }
                return Ok(());
            }
            let note = Note::read(&state.notes())?;
            let value = edit_note(&note.text);
            if self.page == Page::Notes {
                set_text(self.input, &value)?;
                self.update_note_scrollbar();
            }
            self.draft = Some(value);
            self.note = Some(note);
        } else if self.page == page {
            let draft = text(self.input);
            let second = if page == Page::Links {
                Some(text(self.second_input))
            } else {
                None
            };
            let link_edit = self.link_edit.take();
            self.select(page, state)?;
            if page == Page::Links && link_edit.is_some() {
                self.link_edit = link_edit;
                self.link_mode()?;
            }
            if page != Page::Countdown {
                set_text(self.input, &draft)?;
            }
            if let Some(value) = second {
                set_text(self.second_input, &value)?;
            }
        }
        Ok(())
    }

    pub(super) fn create(
        owner: HWND,
        instance: HINSTANCE,
        host: *mut RefCell<Host>,
        theme: Theme,
        scope: Option<RECT>,
    ) -> io::Result<Self> {
        let class = WNDCLASSW {
            hInstance: instance,
            cbWndExtra: 7 * FIELD_BRUSH.0,
            lpszClassName: CLASS_NAME,
            lpfnWndProc: Some(window_proc),
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.map_err(error)?,
            ..Default::default()
        };
        if unsafe { RegisterClassW(&class) } == 0
            && io::Error::last_os_error().raw_os_error() != Some(1410)
        {
            return Err(io::Error::last_os_error());
        }
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_CONTROLPARENT,
                CLASS_NAME,
                w!("PrismGlass 个人工具"),
                WS_OVERLAPPED | WS_CAPTION | WS_MINIMIZEBOX | WS_SYSMENU | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                552,
                483,
                Some(owner),
                None,
                Some(instance),
                Some(host.cast()),
            )
        }
        .map_err(error)?;
        let mut pane = Self {
            hwnd,
            instance,
            page: Page::Notes,
            tabs: vec![],
            body: vec![],
            note: None,
            draft: None,
            link_edit: None,
            input: HWND::default(),
            second_input: HWND::default(),
            list: HWND::default(),
            decor: HWND::default(),
            achievement: HWND::default(),
            status: HWND::default(),
            font: Cell::default(),
            // Multiline EDIT may erase using a different DC.
            brushes: Cell::default(),
            palette: Cell::default(),
            garden_image: RefCell::default(),
        };
        chrome::attach(hwnd, theme == Theme::Astro).map_err(error)?;
        chrome::set_header_height(hwnd, 44);
        chrome::set_drag_height(hwnd, 96);
        pane.set_palette(Palette::new(theme), None);
        size_dialog(hwnd, scope, DESIGN)?;
        for (index, label) in LABELS.iter().enumerate() {
            let rect = (0, 0, 0, 0);
            let handle = pane.make(
                w!("BUTTON"),
                label,
                WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
                TAB + index,
                rect,
            )?;
            pane.tabs.push(Control { handle, rect });
        }
        pane.arrange();
        Ok(pane)
    }

    pub(super) fn set_palette(&self, palette: Palette, image: Option<&Raster>) {
        if self.palette.get().is_none_or(|old| old.ink != palette.ink) {
            self.theme_scrollbars(palette);
        }
        // A new image can have the same mean color. Replace the brush even
        // when the palette did not change, including on a reverse drag.
        let background = unsafe { CreateSolidBrush(canvas::rgb(palette.bg)) };
        let pattern = image.and_then(|image| image.field_brush(palette.field_tint()).ok());
        let field =
            pattern.unwrap_or_else(|| unsafe { CreateSolidBrush(canvas::rgb(palette.field)) });
        unsafe {
            SetWindowLongPtrW(self.hwnd, PATTERN, pattern.is_some() as isize);
            SetWindowLongPtrW(self.hwnd, BG_BRUSH, background.0 as isize);
            SetWindowLongPtrW(self.hwnd, FIELD_BRUSH, field.0 as isize);
            for (index, color) in [
                (BG_COLOR, palette.bg),
                (FIELD_COLOR, palette.field),
                (LABEL_INK, palette.muted),
                (FIELD_INK, palette.ink),
            ] {
                SetWindowLongPtrW(self.hwnd, index, canvas::rgb(color).0 as isize);
            }
        }
        self.palette.set(Some(palette));
        for brush in self.brushes.replace([background, field]) {
            if !brush.is_invalid() {
                let _ = unsafe { DeleteObject(brush.into()) };
            }
        }
    }

    fn theme_scrollbars(&self, p: Palette) {
        let style = if p.ink.0 > 128 {
            w!("DarkMode_Explorer")
        } else {
            w!("Explorer")
        };
        for control in [
            self.input,
            self.second_input,
            self.list,
            self.decor,
            self.achievement,
        ] {
            if !control.is_invalid() {
                let _ = unsafe { SetWindowTheme(control, style, PCWSTR::null()) };
            }
        }
    }

    pub(super) fn show(&mut self, page: Page, state: &State) -> io::Result<()> {
        self.select(page, state)?;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(self.hwnd);
        }
        self.redraw();
        Ok(())
    }

    fn select(&mut self, page: Page, state: &State) -> io::Result<()> {
        if self.page == Page::Notes && !self.input.is_invalid() {
            self.draft = Some(text(self.input));
        }
        if page == Page::Notes && self.note.is_none() {
            let note = Note::read(&state.notes())?;
            self.draft = Some(edit_note(&note.text));
            self.note = Some(note);
        }
        self.page = page;
        self.link_edit = None;
        for control in self.body.drain(..) {
            let _ = unsafe { DestroyWindow(control.handle) };
        }
        self.input = HWND::default();
        self.second_input = HWND::default();
        self.list = HWND::default();
        self.decor = HWND::default();
        self.achievement = HWND::default();
        self.status = self.label("", (22, 577, 354, 22))?;
        match page {
            Page::Notes => {
                let value = self.draft.clone().unwrap_or_default();
                self.input = self.edit_box(&value, 32768, true, (35, 128, 330, 361))?;
                self.button("保存随手记", PRIMARY, (20, 520, 240, 39))?;
                self.button("重新载入", SECONDARY, (268, 520, 112, 39))?;
                self.report("手动保存 · 关闭面板保留当前草稿")?;
            }
            Page::Tasks => {
                self.input = self.edit_box("", 120, false, (32, 122, 234, 20))?;
                self.button("添加事项", PRIMARY, (288, 112, 92, 39))?;
                self.list = self.list_box((29, 177, 342, 317))?;
                for item in &state.data.tasks {
                    append(
                        self.list,
                        &format!("{}    {}", if item.done { "✓" } else { "○" }, item.title),
                    );
                }
                self.button("切换完成状态", SECONDARY, (20, 520, 177, 39))?;
                self.button("删除选中项", REMOVE, (205, 520, 175, 39))?;
                self.list_state(state.data.tasks.is_empty(), "暂无待办")?;
                self.report("本机保存 · 双击待办可切换完成状态")?;
            }
            Page::Countdown => {
                self.label("事件名称", (22, 333, 212, 21))?;
                self.input =
                    self.edit_box(&state.data.target_title, 60, false, (32, 368, 336, 20))?;
                self.label("目标日期  YYYY-MM-DD", (22, 415, 276, 21))?;
                self.second_input = self.edit_box(
                    state.data.target.as_deref().unwrap_or(""),
                    10,
                    false,
                    (32, 450, 336, 20),
                )?;
                self.button("保存倒数日", PRIMARY, (20, 510, 240, 39))?;
                self.button("清除倒数日", REMOVE, (268, 510, 112, 39))?;
            }
            Page::Links => {
                self.label("名称", (22, 108, 40, 21))?;
                self.input = self.edit_box("", 60, false, (32, 142, 336, 20))?;
                self.label("网址", (22, 182, 40, 21))?;
                self.second_input = self.edit_box("", 2048, false, (32, 216, 234, 20))?;
                self.button("添加链接", PRIMARY, (288, 206, 92, 39))?;
                self.list = self.list_box((29, 273, 342, 178))?;
                for link in &state.data.links {
                    append(self.list, &format!("{}    ·    {}", link.title, link.url));
                }
                self.button("打开", SECONDARY, (20, 475, 108, 39))?;
                self.button("编辑", EDIT_LINK, (139, 475, 122, 39))?;
                self.button("删除", REMOVE, (272, 475, 108, 39))?;
                self.button("取消编辑", CANCEL_LINK, (284, 237, 100, 29))?;
                self.link_mode()?;
                if let Some(link) = &state.data.removed_link {
                    self.button(
                        &format!("恢复最近移除的链接 · {}", link.title),
                        RESTORE,
                        (20, 524, 360, 34),
                    )?;
                }
                self.list_state(state.data.links.is_empty(), "暂无收藏链接")?;
                self.report("仅保存你添加的网页 · 用默认浏览器打开")?;
            }
            Page::Garden => self.garden(&state.data.garden)?,
        }
        if let Some(palette) = self.palette.get() {
            self.theme_scrollbars(palette);
        }
        self.arrange();
        Ok(())
    }

    fn list_state(&mut self, empty: bool, hint: &str) -> io::Result<()> {
        if empty {
            let _ = unsafe { ShowWindow(self.list, SW_HIDE) };
            let y = if self.page == Page::Tasks { 315 } else { 343 };
            self.add(
                w!("STATIC"),
                hint,
                WINDOW_STYLE(SS_OWNERDRAW.0),
                EMPTY_HINT,
                (30, y, 340, 24),
            )?;
        }
        for id in [SECONDARY, REMOVE] {
            if let Ok(button) = unsafe { GetDlgItem(Some(self.hwnd), id as i32) } {
                let _ = unsafe { EnableWindow(button, !empty) };
            }
        }
        Ok(())
    }

    fn garden(&mut self, garden: &Garden) -> io::Result<()> {
        let active = &garden.plants[garden.active];
        self.list = self.list_box((28, 131, 156, 129))?;
        for (i, name) in PLANTS.iter().enumerate() {
            append(
                self.list,
                &if garden.unlocked[i] {
                    let p = &garden.plants[i];
                    let label = if p.label.is_empty() {
                        *name
                    } else {
                        p.label.as_str()
                    };
                    format!("{label} · {}", STAGES[p.stage()])
                } else {
                    format!("{name} · {} 颗种子", PLANT_COSTS[i])
                },
            );
        }
        choose(self.list, garden.active);
        self.button("选中／解锁植物", SECONDARY, (20, 279, 172, 32))?;
        self.button("浇水 · 1 滴", PRIMARY, (202, 279, 178, 32))?;
        self.refresh_resources(garden);
        self.input = self.edit_box(&active.label, 12, false, (32, 332, 236, 20))?;
        self.button("命名", RENAME, (290, 324, 90, 35))?;
        self.decor = self.list_box((28, 385, 154, 87))?;
        for (i, name) in DECORS.iter().enumerate() {
            append(
                self.decor,
                &if garden.decor_unlocked[i] {
                    (*name).to_owned()
                } else {
                    format!("{name} · {} 种子", DECOR_COSTS[i])
                },
            );
        }
        choose(self.decor, active.decor);
        self.button("更换瓶景", DECOR, (20, 491, 172, 33))?;
        self.achievement = self.list_box((210, 385, 162, 87))?;
        for (title, available, claimed) in garden.achievements() {
            append(
                self.achievement,
                &format!(
                    "{title} · {}",
                    if claimed {
                        "已领取"
                    } else if available {
                        "可领取"
                    } else {
                        "未达成"
                    }
                ),
            );
        }
        self.button("领取种子", CLAIM, (202, 491, 178, 33))?;
        self.label(
            garden
                .log
                .last()
                .map_or("成长记录会保存在这里", String::as_str),
            (22, 541, 354, 22),
        )?;
        Ok(())
    }

    pub(super) fn refresh_resources(&self, garden: &Garden) {
        if self.page == Page::Garden {
            if let Ok(water) = unsafe { GetDlgItem(Some(self.hwnd), PRIMARY as i32) } {
                let _ = unsafe { EnableWindow(water, garden.drops > 0) };
                changed(water);
            }
            changed(self.hwnd);
        }
    }

    fn link_mode(&self) -> io::Result<()> {
        let editing = self.link_edit.is_some();
        let primary = unsafe { GetDlgItem(Some(self.hwnd), PRIMARY as i32) }.map_err(error)?;
        let cancel = unsafe { GetDlgItem(Some(self.hwnd), CANCEL_LINK as i32) }.map_err(error)?;
        set_text(primary, if editing { "保存修改" } else { "添加链接" })?;
        unsafe { let _ = ShowWindow(cancel, if editing { SW_SHOWNOACTIVATE } else { SW_HIDE }); }
        changed(primary);
        Ok(())
    }

    pub(super) fn command(&mut self, id: usize, state: &mut State) -> io::Result<Update> {
        if let Some(page) = id.checked_sub(TAB).and_then(|index| PAGES.get(index)) {
            self.select(*page, state)?;
            return Ok(Update::None);
        }
        let mut changed = Update::None;
        match (self.page, id) {
            (Page::Notes, PRIMARY) => {
                let value = text(self.input);
                let note = self.note.as_mut().expect("loaded note");
                // EDIT requires CRLF, but a note supplied by the sidebar may
                // use LF. Keep its existing representation on disk.
                let saved = if edit_note(&note.text) == value {
                    note.text.clone()
                } else if note.text.contains('\n') && !note.text.contains('\r') {
                    value.replace("\r\n", "\n")
                } else {
                    value.clone()
                };
                note.save(&state.notes(), &saved)?;
                self.draft = Some(value);
                return self.report("随手记已保存");
            }
            (Page::Notes, SECONDARY) => {
                let note = Note::read(&state.notes())?;
                let draft = text(self.input);
                if self
                    .note
                    .as_ref()
                    .is_some_and(|old| edit_note(&old.text) != draft)
                    && !confirm(self.hwnd, w!("放弃当前草稿，重新载入磁盘上的随手记？"))
                {
                    return Ok(changed);
                }
                let value = edit_note(&note.text);
                set_text(self.input, &value)?;
                self.update_note_scrollbar();
                self.draft = Some(value);
                self.note = Some(note);
                return self.report("已重新载入随手记");
            }
            (Page::Tasks, PRIMARY) => {
                state.add_task(&text(self.input))?;
                changed = Update::Tasks;
            }
            (Page::Tasks, SECONDARY | REMOVE) => {
                let selected = selected(self.list)?;
                if id == REMOVE && !confirm(self.hwnd, w!("删除选中的事项？")) {
                    return Ok(changed);
                }
                state.edit(|data| {
                    if id == REMOVE {
                        data.tasks.remove(selected);
                    } else {
                        data.tasks[selected].done ^= true;
                    }
                    Ok(())
                })?;
                changed = Update::Tasks;
            }
            (Page::Countdown, PRIMARY | REMOVE) => {
                state.set_date(
                    &text(self.input),
                    (id == PRIMARY).then(|| text(self.second_input)).as_deref(),
                )?;
                changed = Update::Countdown;
            }
            (Page::Links, PRIMARY) => {
                let title = text(self.input);
                let url = text(self.second_input);
                if let Some((index, expected)) = &self.link_edit {
                    state.edit_link(*index, expected, &title, &url)?;
                } else {
                    state.add_link(&title, &url)?;
                }
                self.link_edit = None;
            }
            (Page::Links, EDIT_LINK) => {
                if self.link_edit.is_some() {
                    return self.report("请先保存或取消当前链接修改");
                }
                let index = selected(self.list)?;
                let link = state.data.links.get(index)
                    .ok_or_else(|| io::Error::other("收藏链接已更新，请重新选择"))?.clone();
                set_text(self.input, &link.title)?;
                set_text(self.second_input, &link.url)?;
                self.link_edit = Some((index, link));
                self.link_mode()?;
                unsafe { let _ = SetFocus(Some(self.input)); }
                return self.report("编辑链接 · 保存后生效");
            }
            (Page::Links, CANCEL_LINK) => {
                self.link_edit = None;
                set_text(self.input, "")?;
                set_text(self.second_input, "")?;
                self.link_mode()?;
                return self.report("已取消修改");
            }
            (Page::Links, SECONDARY) => {
                let link = &state.data.links[selected(self.list)?];
                platform::launch(self.hwnd, &link.url, None)?;
                return Ok(changed);
            }
            (Page::Links, REMOVE | RESTORE) if self.link_edit.is_some() => {
                return self.report("请先保存或取消当前链接修改");
            }
            (Page::Links, REMOVE) => {
                let selected = selected(self.list)?;
                state.edit(|data| {
                    data.removed_link = Some(data.links.remove(selected));
                    Ok(())
                })?;
            }
            (Page::Links, RESTORE) => state.restore_link(None)?,
            (Page::Garden, PRIMARY) => state.edit(|data| data.garden.water())?,
            (Page::Garden, SECONDARY) => {
                state.edit(|data| data.garden.select(selected(self.list)?))?
            }
            (Page::Garden, RENAME) => state.edit(|data| data.garden.rename(&text(self.input)))?,
            (Page::Garden, DECOR) => {
                state.edit(|data| data.garden.decorate(selected(self.decor)?))?
            }
            (Page::Garden, CLAIM) => {
                state.edit(|data| data.garden.claim(selected(self.achievement)?))?
            }
            _ => return Ok(changed),
        }
        // The native button is still dispatching WM_COMMAND. Rebuild its page after that callback returns.
        unsafe {
            PostMessageW(
                Some(self.hwnd),
                REFRESH_PAGE,
                WPARAM(self.page as usize),
                LPARAM(0),
            )
        }
        .map_err(error)?;
        Ok(changed)
    }

    fn refresh(&mut self, page: usize, state: &State) -> io::Result<()> {
        if self.page as usize == page {
            self.select(self.page, state)?;
            self.report("已保存")?;
        }
        Ok(())
    }

    fn scale(&self) -> f64 {
        let rect = client(self.hwnd);
        (f64::from(rect.right) / f64::from(DESIGN.0))
            .min(f64::from(rect.bottom) / f64::from(DESIGN.1))
            .max(0.1)
    }

    pub(super) fn arrange(&self) {
        let scale = self.scale();
        let at = |value: i32| (f64::from(value) * scale).round() as i32;
        let font = unsafe {
            CreateFontW(
                -at(14),
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                DEFAULT_PITCH.0 as u32,
                w!("Microsoft YaHei UI"),
            )
        };
        let (left, right) = chrome::header_insets(self.hwnd);
        let available = (client(self.hwnd).right - left - right - at(24)).max(1);
        for (index, control) in self.tabs.iter().chain(&self.body).enumerate() {
            let (x, y, w, h) = control.rect;
            unsafe {
                if !font.is_invalid() {
                    SendMessageW(
                        control.handle,
                        WM_SETFONT,
                        Some(WPARAM(font.0 as usize)),
                        None,
                    );
                }
                let (x, y, w, h) = if index < self.tabs.len() {
                    // Leave room for the extra character in 收藏链接 while
                    // keeping all five tabs on the same row as the lamps.
                    let edge =
                        |n: usize| left + at(12) + available * [0, 59, 108, 170, 245, 306][n] / 306;
                    (edge(index), at(8), edge(index + 1) - edge(index), at(28))
                } else {
                    (at(x), at(y), at(w), at(h))
                };
                let rows = if control.handle == self.list {
                    match self.page {
                        Page::Garden => 6,
                        Page::Tasks => 9,
                        _ => 4,
                    }
                } else if control.handle == self.decor {
                    3
                } else if control.handle == self.achievement {
                    4
                } else {
                    0
                };
                let h = if rows > 0 {
                    let row = (h / rows).max(1);
                    SendMessageW(
                        control.handle,
                        LB_SETITEMHEIGHT,
                        Some(WPARAM(0)),
                        Some(LPARAM(row as isize)),
                    );
                    row * rows
                } else {
                    h
                };
                let _ = MoveWindow(control.handle, x, y, w, h, false);
            }
        }
        if !font.is_invalid() {
            let old = self.font.replace(font);
            if !old.is_invalid() {
                let _ = unsafe { DeleteObject(old.into()) };
            }
        }
        self.update_note_scrollbar();
        self.redraw();
    }

    fn update_note_scrollbar(&self) {
        if self.page != Page::Notes || self.input.is_invalid() {
            return;
        }
        unsafe {
            let mut rect = RECT::default();
            SendMessageW(
                self.input,
                EM_GETRECT,
                None,
                Some(LPARAM(&mut rect as *mut _ as isize)),
            );
            let dc = GetDC(Some(self.input));
            if dc.is_invalid() {
                return;
            }
            let old = SelectObject(dc, self.font.get().into());
            let mut metrics = TEXTMETRICW::default();
            let ok = GetTextMetricsW(dc, &mut metrics).as_bool();
            SelectObject(dc, old);
            ReleaseDC(Some(self.input), dc);
            if !ok || metrics.tmHeight <= 0 || rect.bottom <= rect.top {
                return;
            }
            let lines = SendMessageW(self.input, EM_GETLINECOUNT, None, None).0 as i32;
            let need = lines > (rect.bottom - rect.top) / metrics.tmHeight;
            let visible = GetWindowLongPtrW(self.input, GWL_STYLE) as u32 & WS_VSCROLL.0 != 0;
            if visible != need {
                let _ = ShowScrollBar(self.input, SB_VERT, need);
            }
        }
    }

    pub(super) fn redraw(&self) {
        redraw_dialog(self.hwnd);
    }

    fn make(
        &self,
        class: PCWSTR,
        value: &str,
        style: WINDOW_STYLE,
        id: usize,
        rect: (i32, i32, i32, i32),
    ) -> io::Result<HWND> {
        let value = wide(value);
        child(
            self.hwnd,
            self.instance,
            class,
            PCWSTR(value.as_ptr()),
            style,
            id,
            rect,
        )
    }

    fn add(
        &mut self,
        class: PCWSTR,
        value: &str,
        style: WINDOW_STYLE,
        id: usize,
        rect: (i32, i32, i32, i32),
    ) -> io::Result<HWND> {
        let handle = self.make(class, value, style, id, rect)?;
        self.body.push(Control { handle, rect });
        Ok(handle)
    }

    fn label(&mut self, value: &str, rect: (i32, i32, i32, i32)) -> io::Result<HWND> {
        self.add(w!("STATIC"), value, WINDOW_STYLE(SS_OWNERDRAW.0), 0, rect)
    }
    fn button(&mut self, value: &str, id: usize, rect: (i32, i32, i32, i32)) -> io::Result<HWND> {
        self.add(
            w!("BUTTON"),
            value,
            WS_TABSTOP | WINDOW_STYLE(BS_OWNERDRAW as u32),
            id,
            rect,
        )
    }

    fn edit_box(
        &mut self,
        value: &str,
        limit: usize,
        multiline: bool,
        rect: (i32, i32, i32, i32),
    ) -> io::Result<HWND> {
        let style = if multiline {
            WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32) | WS_VSCROLL
        } else {
            WINDOW_STYLE(ES_AUTOHSCROLL as u32)
        };
        let handle = self.add(w!("EDIT"), value, WS_TABSTOP | style, 0, rect)?;
        unsafe { SendMessageW(handle, 0x00c5, Some(WPARAM(limit)), None) };
        Ok(handle)
    }

    fn list_box(&mut self, rect: (i32, i32, i32, i32)) -> io::Result<HWND> {
        self.add(
            w!("LISTBOX"),
            "",
            WS_TABSTOP
                | WS_VSCROLL
                | WINDOW_STYLE(
                    (LBS_NOINTEGRALHEIGHT | LBS_NOTIFY | LBS_OWNERDRAWFIXED | LBS_HASSTRINGS)
                        as u32,
                ),
            if self.list.is_invalid() { LIST } else { 0 },
            rect,
        )
    }

    fn report(&self, value: &str) -> io::Result<Update> {
        set_text(self.status, value)?;
        changed(self.status);
        Ok(Update::None)
    }

    fn draw_row(&self, item: &DRAWITEMSTRUCT, p: Palette) {
        if item.itemID == u32::MAX {
            return;
        }
        let index = WPARAM(item.itemID as usize);
        let text = unsafe {
            let len = SendMessageW(item.hwndItem, LB_GETTEXTLEN, Some(index), None).0;
            if !(0..=32768).contains(&len) {
                return;
            }
            let mut units = vec![0u16; len as usize + 1];
            let count = SendMessageW(
                item.hwndItem,
                LB_GETTEXT,
                Some(index),
                Some(LPARAM(units.as_mut_ptr() as isize)),
            )
            .0;
            if !(0..=len).contains(&count) {
                return;
            }
            String::from_utf16_lossy(&units[..count as usize])
        };
        let selected = item.itemState.0 & ODS_SELECTED.0 != 0;
        let focus = item.itemState.0 & ODS_FOCUS.0 != 0;
        let (c, w, h) = manager::control_canvas(item, self.scale());
        let saved = unsafe { SaveDC(item.hDC) };
        unsafe {
            align_pattern(self.hwnd, item.hwndItem, item.hDC);
            FillRect(item.hDC, &item.rcItem, self.brushes.get()[1]);
            let _ = OffsetViewportOrgEx(item.hDC, item.rcItem.left, item.rcItem.top, None);
        }
        if selected || focus {
            let area = (0., 1., w, h - 2.);
            c.wash(area, 6., (p.accent(), if selected { 43 } else { 13 }));
            if focus {
                c.round(area, 6., None, Some(p.accent()));
            }
        }
        match self.page {
            Page::Tasks => {
                let (mark, title) = text.split_once("    ").unwrap_or(("", &text));
                let done = mark == "✓";
                let y = (h - 17.) / 2.;
                c.round(
                    (6., y, 17., 17.),
                    6.,
                    Some(if done { p.active } else { p.field }),
                    (!done).then_some(p.muted),
                );
                if done {
                    c.line(
                        &[(10., y + 8.), (13., y + 12.), (20., y + 5.)],
                        1.6,
                        (255, 255, 255),
                    );
                }
                c.text(
                    32.,
                    (h - 19.) / 2.,
                    w - 37.,
                    14.,
                    title,
                    if done { p.muted } else { p.ink },
                    false,
                );
            }
            Page::Links => {
                let (title, url) = text.split_once("    ·    ").unwrap_or((&text, ""));
                c.text(8., 2., w - 16., 14., title, p.ink, false);
                c.text(8., 22., w - 16., 12., url, p.muted, false);
            }
            _ => c.text(
                5.,
                (h - 17.) / 2.,
                w - 10.,
                12.5,
                &text,
                if selected { p.accent() } else { p.ink },
                false,
            ),
        }
        unsafe {
            let _ = RestoreDC(item.hDC, saved);
        }
    }

    fn draw_button(&self, item: &DRAWITEMSTRUCT, theme: Theme, image: Option<&Raster>) {
        let id = item.CtlID as usize;
        let palette = self.palette.get().unwrap_or_else(|| Palette::new(theme));
        if item.CtlType == ODT_LISTBOX {
            self.draw_row(item, palette);
            return;
        }
        if item.CtlType == ODT_STATIC {
            let (c, width, height) = manager::control_canvas(item, self.scale());
            manager::control_background(item, &c, width, height, palette.bg, image);
            let centered = id == EMPTY_HINT;
            let size = if centered { 15. } else { 13. };
            c.text(
                0.,
                (height - size * 1.35) / 2.,
                width,
                size,
                &text(item.hwndItem),
                palette.muted,
                centered,
            );
            return;
        }
        let action = if (TAB..TAB + PAGES.len()).contains(&id) {
            manager::Action::Tab(id == TAB + self.page as usize)
        } else if id == PRIMARY {
            manager::Action::Primary
        } else if id == REMOVE {
            manager::Action::Danger
        } else {
            manager::Action::Normal
        };
        manager::draw_action(
            item,
            self.scale(),
            &palette,
            &text(item.hwndItem),
            action,
            image,
        );
    }

    pub(super) fn paint(&self, dc: HDC, state: &State, image: Option<&Raster>) {
        let bounds = client(self.hwnd);
        if bounds.right < 1 || bounds.bottom < 1 {
            return;
        }
        let theme = state.data.theme;
        let p = self.palette.get().unwrap_or_else(|| Palette::new(theme));
        let scale = self.scale();
        let c = Canvas::new(
            dc,
            bounds.right,
            bounds.bottom,
            (
                (f64::from(bounds.right) / scale).round() as i32,
                (f64::from(bounds.bottom) / scale).round() as i32,
            ),
        );
        if let Some(image) = image.filter(|p| p.width == bounds.right && p.height == bounds.bottom)
        {
            image.paint_at(dc, 0, 0, bounds.right, bounds.bottom);
        } else {
            c.fill(
                0.,
                0.,
                f64::from(bounds.right) / scale,
                f64::from(bounds.bottom) / scale,
                p.bg,
            );
        }
        let title = LABELS[self.page as usize];
        c.text(20., 57., 200., 23., title, p.ink, false);
        let subtitle = match self.page {
            Page::Tasks => Some(format!(
                "{} 项未完成",
                state.data.tasks.iter().filter(|item| !item.done).count()
            )),
            Page::Links => Some(format!("{} 个链接", state.data.links.len())),
            Page::Garden => Some(format!(
                "{} 滴水   ·   {} 颗种子",
                state.data.garden.drops, state.data.garden.seeds
            )),
            _ => None,
        };
        if let Some(subtitle) = subtitle {
            c.text(180., 66., 200., 13., &subtitle, p.muted, true);
        }
        let focused = unsafe { GetFocus() };
        for control in &self.body {
            let hwnd = control.handle;
            let editable = hwnd == self.input || hwnd == self.second_input;
            let list = hwnd == self.list || hwnd == self.decor || hwnd == self.achievement;
            if !(editable || list) || !unsafe { IsWindowVisible(hwnd) }.as_bool() {
                continue;
            }
            let (x, y, w, h) = control.rect;
            let pad = if self.page == Page::Notes {
                14
            } else if list {
                8
            } else {
                9
            };
            let area = (
                f64::from(x - pad),
                f64::from(y - pad),
                f64::from(w + 2 * pad),
                f64::from(h + 2 * pad),
            );
            let patterned = unsafe { GetWindowLongPtrW(self.hwnd, PATTERN) } != 0;
            if patterned {
                c.wash(area, 12., p.field_tint());
            }
            c.round(
                area,
                12.,
                (!patterned).then_some(p.field),
                Some(if focused == hwnd { p.accent() } else { p.line }),
            );
        }
        if self.page == Page::Countdown {
            let days = state
                .data
                .target
                .as_deref()
                .and_then(parse_date)
                .zip(local_day())
                .map(|(target, today)| (target - today).num_days());
            let name = if days.is_none() {
                "尚未设置倒计时"
            } else {
                &state.data.target_title
            };
            let number = days.map_or_else(|| "—".to_owned(), |value| value.abs().to_string());
            let detail = match days {
                Some(value) if value > 0 => "天后到来",
                Some(value) if value < 0 => "天前已到来",
                Some(_) => "就是今天",
                None => "设置下方的名称和日期",
            };
            c.text(34., 128., 332., 16., name, p.ink, true);
            c.display((28., 152., 344., 74.), &number, p.accent(), true);
            c.text(32., 261., 336., 14., detail, p.muted, true);
        }
        if self.page != Page::Garden {
            return;
        }
        let garden = &state.data.garden;
        let plant = &garden.plants[garden.active];
        let species = PLANTS[garden.active];
        let name = if plant.label.is_empty() {
            species
        } else {
            plant.label.as_str()
        };
        let index = ((usize::from(theme == Theme::Astro) * 6 + garden.active) * 4 + plant.stage())
            * 3
            + plant.decor;
        let mut image = self.garden_image.borrow_mut();
        if image.as_ref().is_none_or(|(i, _)| *i != index as i32) {
            *image = Raster::garden(index as i32)
                .ok()
                .map(|raster| (index as i32, raster));
        }
        if let Some((_, image)) = image.as_ref() {
            c.image(image, (209., 103., 162., 145.), 255);
        }
        c.text(
            198.,
            251.,
            186.,
            12.,
            &format!(
                "{name} · {} · {}",
                STAGES[plant.stage()],
                DECORS[plant.decor]
            ),
            p.ink,
            true,
        );
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
        if !self.font.get().is_invalid() {
            let _ = unsafe { DeleteObject(self.font.get().into()) };
        }
        for brush in self.brushes.get() {
            if !brush.is_invalid() {
                let _ = unsafe { DeleteObject(brush.into()) };
            }
        }
    }
}

fn edit_note(value: &str) -> String {
    value
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n")
}

fn text(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize;
    let mut units = vec![0; len + 1];
    let count = unsafe { GetWindowTextW(hwnd, &mut units) }.max(0) as usize;
    String::from_utf16_lossy(&units[..count])
}

fn set_text(hwnd: HWND, value: &str) -> io::Result<()> {
    let value = wide(value);
    unsafe { SetWindowTextW(hwnd, PCWSTR(value.as_ptr())) }.map_err(error)
}

fn append(hwnd: HWND, value: &str) {
    let value = wide(value);
    unsafe {
        SendMessageW(
            hwnd,
            LB_ADDSTRING,
            None,
            Some(LPARAM(value.as_ptr() as isize)),
        )
    };
}

fn choose(hwnd: HWND, index: usize) {
    unsafe { SendMessageW(hwnd, LB_SETCURSEL, Some(WPARAM(index)), None) };
}

fn selected(hwnd: HWND) -> io::Result<usize> {
    usize::try_from(unsafe { SendMessageW(hwnd, LB_GETCURSEL, None, None) }.0)
        .map_err(|_| io::Error::other("请选择一项"))
}

fn confirm(hwnd: HWND, value: PCWSTR) -> bool {
    (unsafe {
        MessageBoxW(
            Some(hwnd),
            value,
            w!("PrismGlass"),
            MB_YESNO | MB_DEFBUTTON2,
        )
    }) == IDYES
}

fn local_day() -> Option<NaiveDate> {
    let value = unsafe { GetLocalTime() };
    NaiveDate::from_ymd_opt(
        i32::from(value.wYear),
        u32::from(value.wMonth),
        u32::from(value.wDay),
    )
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                (*(l.0 as *const CREATESTRUCTW)).lpCreateParams as isize,
            );
        }
        if msg == WM_PRINT {
            return DefWindowProcW(hwnd, msg, w, l);
        }
        if msg == WM_ERASEBKGND {
            return LRESULT(1);
        }
        // Windows requests the edit background synchronously from the parent
        // during ShowWindow and while the host is building a new page.
        if matches!(
            msg,
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX
        ) {
            let label = msg == WM_CTLCOLORSTATIC;
            let dc = HDC(w.0 as _);
            let read =
                |slot| windows::Win32::Foundation::COLORREF(GetWindowLongPtrW(hwnd, slot) as u32);
            let color = read(if label { BG_COLOR } else { FIELD_COLOR });
            SetTextColor(dc, read(if label { LABEL_INK } else { FIELD_INK }));
            SetBkColor(dc, color);
            if !label && GetWindowLongPtrW(hwnd, PATTERN) != 0 {
                SetBkMode(dc, TRANSPARENT);
                align_pattern(hwnd, HWND(l.0 as _), dc);
            }
            let brush = GetWindowLongPtrW(hwnd, if label { BG_BRUSH } else { FIELD_BRUSH });
            if brush != 0 {
                return LRESULT(brush);
            }
            SetDCBrushColor(dc, color);
            return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
        }
        let pointer = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<Host>;
        let Some(state) = pointer.as_ref() else {
            return DefWindowProcW(hwnd, msg, w, l);
        };
        let Ok(mut host) = state.try_borrow_mut() else {
            return DefWindowProcW(hwnd, msg, w, l);
        };
        match msg {
            WM_DRAWITEM if l.0 != 0 => {
                if let Some(panel) = &host.personal {
                    panel.draw_button(
                        &*(l.0 as *const DRAWITEMSTRUCT),
                        host.state.data.theme,
                        host.backdrops.get(&Surface::Personal),
                    );
                    return LRESULT(1);
                }
            }
            WM_CLOSE => {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            WM_COMMAND
                if w.0 >> 16 == 0 || (w.0 & 0xffff == LIST && w.0 >> 16 == LBN_DBLCLK as usize) =>
            {
                let h = &mut *host;
                if let Some(panel) = h.personal.as_mut() {
                    let id = match w.0 & 0xffff {
                        LIST => SECONDARY,
                        value if value == IDOK.0 as usize => PRIMARY,
                        value if value == IDCANCEL.0 as usize => {
                            let _ = ShowWindow(hwnd, SW_HIDE);
                            return LRESULT(0);
                        }
                        value => value,
                    };
                    match panel.command(id, &mut h.state) {
                        Ok(Update::Tasks) => h.tasks_changed(),
                        Ok(Update::Countdown) => h.repaint(Kind::YearDots),
                        Ok(Update::None) => {}
                        Err(error) => notice(hwnd, &error),
                    }
                }
            }
            WM_COMMAND if (w.0 >> 16) as u32 == EN_CHANGE => {
                if let Some(panel) = &host.personal {
                    panel.update_note_scrollbar();
                }
            }
            WM_COMMAND if matches!((w.0 >> 16) as u32, EN_SETFOCUS | EN_KILLFOCUS) => {
                changed(hwnd);
            }
            REFRESH_PAGE => {
                let h = &mut *host;
                if let Some(panel) = h.personal.as_mut() {
                    if let Err(error) = panel.refresh(w.0, &h.state) {
                        notice(hwnd, &error);
                    }
                }
            }
            WM_PAINT | WM_PRINTCLIENT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = if msg == WM_PAINT {
                    BeginPaint(hwnd, &mut paint)
                } else {
                    HDC(w.0 as _)
                };
                if let Some(panel) = host.personal.as_ref() {
                    panel.paint(dc, &host.state, host.backdrops.get(&Surface::Personal));
                    #[cfg(test)]
                    host.bus.personal_paints.fetch_add(1, Ordering::AcqRel);
                }
                if msg == WM_PAINT {
                    let _ = EndPaint(hwnd, &paint);
                }
            }
            WM_MOVING | WM_SIZING if host.display_scope.is_some() => {
                super::fit_in(host.display_scope.unwrap(), &mut *(l.0 as *mut RECT));
                return LRESULT(1);
            }
            WM_MOVE => host.wake_glass(),
            chrome::LAYOUT_CHANGED => {
                if let Some(panel) = host.personal.as_ref() {
                    panel.arrange();
                }
            }
            WM_DPICHANGED => {
                let area = *(l.0 as *const RECT);
                let _ = super::place_aux(hwnd, host.display_scope, Some(area));
                if let Some(panel) = host.personal.as_ref() {
                    panel.arrange();
                }
            }
            _ => {
                drop(host);
                return DefWindowProcW(hwnd, msg, w, l);
            }
        }
        LRESULT(0)
    }
}
