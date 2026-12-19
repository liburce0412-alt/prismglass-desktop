use super::*;
use crate::app_center::paint::Font;
use prismglass_widgets::SidebarAction;
use windows::Win32::UI::{
    Controls::{EM_SETLIMITTEXT, EM_SETSEL},
    Input::KeyboardAndMouse::VK_TAB,
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};

const EDIT_SUBCLASS: usize = 0x5053;

struct Edit {
    hwnd: HWND,
    field: usize,
    _font: Font,
}

impl Drop for Edit {
    fn drop(&mut self) {
        unsafe {
            let _ = RemoveWindowSubclass(self.hwnd, Some(edit_proc), EDIT_SUBCLASS);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    action: usize,
) -> LRESULT {
    unsafe {
        let submit = action & 0xffff;
        let second = action >> 16 != 0;
        let key = wp.0 as u16;
        let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
        if msg == WM_KEYDOWN {
            let dest = if key == VK_ESCAPE.0 {
                Some(END_INPUT)
            } else if key == VK_TAB.0 && matches!(submit, SAVE_DATE | ADD_LINK) {
                Some(if second { FIRST } else { SECOND_FIELD })
            } else if key == VK_RETURN.0 && (submit != SAVE_NOTE || ctrl) {
                Some(if !second && matches!(submit, SAVE_DATE | ADD_LINK) {
                    SECOND_FIELD
                } else {
                    submit
                })
            } else {
                None
            };
            if let Some(command) = dest {
                if let Ok(parent) = GetWindow(hwnd, GW_OWNER) {
                    let _ = PostMessageW(Some(parent), WM_COMMAND, WPARAM(command), LPARAM(0));
                }
                return LRESULT(0);
            }
        }
        if msg == WM_CHAR
            && (key == VK_ESCAPE.0
                || key == VK_TAB.0
                || key == VK_RETURN.0 && (submit != SAVE_NOTE || ctrl))
        {
            return LRESULT(0);
        }
        if msg == WM_CLOSE {
            if let Ok(parent) = GetWindow(hwnd, GW_OWNER) {
                let _ = PostMessageW(Some(parent), WM_COMMAND, WPARAM(END_INPUT), LPARAM(0));
            }
            return LRESULT(0);
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

#[derive(Default)]
pub(super) struct Forms {
    fields: [String; 6],
    original: String,
    date_source: Option<String>,
    editing: Option<Edit>,
    tasks: Vec<String>,
    links: Vec<String>,
    stamps: Option<[Option<std::time::SystemTime>; 2]>,
    pub(super) notice: Option<(usize, String)>,
}

fn box_at(panel: Rect, s: f64, left: f64, top: f64, width: f64, height: f64) -> Rect {
    area(
        panel.left + left * s,
        panel.top + top * s,
        width * s,
        height * s,
    )
}

fn field(mode: usize, index: usize) -> Option<(usize, usize, &'static str)> {
    match (mode, index) {
        (2, 0) => Some((0, SAVE_NOTE, "写下第一条随手记")),
        (3, 0) => Some((1, ADD_TASK, "添加待办")),
        (4, 0) => Some((2, SAVE_DATE, "事件名称")),
        (4, 1) => Some((3, SAVE_DATE, "YYYY-MM-DD")),
        (5, 0) => Some((4, ADD_LINK, "网站名称")),
        (5, 1) => Some((5, ADD_LINK, "https://")),
        _ => None,
    }
}

pub(super) fn input_box(p: Rect, s: f64, mode: usize, i: usize) -> Rect {
    let width = p.width() / s;
    match mode {
        2 => box_at(p, s, 22., 94., width - 44., 354.),
        3 => box_at(p, s, 22., 95., width - 123., 40.),
        4 => box_at(p, s, 22., 243. + 76. * i as f64, width - 44., 40.),
        _ => box_at(p, s, 22., 94. + 48. * i as f64, width - 44., 39.),
    }
}

fn item_box(p: Rect, s: f64, mode: usize, i: usize) -> Rect {
    let start = if mode == 3 { 156. } else { 248. };
    box_at(p, s, 22., start + 54. * i as f64, p.width() / s - 44., 46.)
}

impl Forms {
    pub(super) fn is_editing(&self) -> bool {
        self.editing.is_some()
    }
    pub(super) fn sync(&mut self, data: &SidebarData) {
        let Some(summary) = &data.personal else {
            return;
        };
        if self.stamps == Some(data.personal_stamps) {
            return;
        }
        self.stamps = Some(data.personal_stamps);
        if self.fields[0] == self.original
            && !self.editing.as_ref().is_some_and(|edit| edit.field == 0)
        {
            self.fields[0].clone_from(&summary.note_text);
            self.original.clone_from(&summary.note_text);
        }
        if self.date_source != summary.date
            && !self
                .editing
                .as_ref()
                .is_some_and(|edit| matches!(edit.field, 2 | 3))
        {
            let (title, date) = summary
                .date
                .as_deref()
                .and_then(|date| date.rsplit_once("  "))
                .unwrap_or_default();
            self.fields[2] = title.into();
            self.fields[3] = date.into();
            self.date_source.clone_from(&summary.date);
        }
        self.tasks.clone_from(&summary.tasks);
        self.links.clone_from(&summary.links);
    }

    pub(super) fn hit(&self, p: Rect, s: f64, mode: usize, x: f64, y: f64) -> Option<usize> {
        for i in 0..2 {
            if field(mode, i).is_some() && input_box(p, s, mode, i).contains(x, y) {
                return Some(FIRST + i);
            }
        }
        let (base, count) = match mode {
            3 => (COMPLETE_TASK, self.tasks.len()),
            5 => (OPEN_LINK, self.links.len()),
            _ => return None,
        };
        (0..count.min(3))
            .find(|&i| item_box(p, s, mode, i).contains(x, y))
            .map(|i| base + i)
    }

    pub(super) fn end_input(&mut self) {
        if let Some(edit) = self.editing.take() {
            unsafe {
                let length = GetWindowTextLengthW(edit.hwnd).max(0) as usize;
                let mut value = vec![0; length + 1];
                let n = GetWindowTextW(edit.hwnd, &mut value).max(0) as usize;
                self.fields[edit.field] = String::from_utf16_lossy(&value[..n]);
            }
        }
    }

    fn begin(&mut self, parent: HWND, p: Rect, s: f64, mode: usize, i: usize) -> Result<()> {
        self.end_input();
        let Some((slot, action, _)) = field(mode, i) else {
            return Ok(());
        };
        self.notice = None;
        let bounds = input_box(p, s, mode, i);
        let font = Font::new((14. * s).round() as i32, false);
        let multiline = slot == 0;
        let style = if multiline {
            WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32) | WS_VSCROLL
        } else {
            WINDOW_STYLE(ES_AUTOHSCROLL as u32)
        };
        let value: Vec<u16> = self.fields[slot].encode_utf16().chain([0]).collect();
        let top = if multiline { 9. } else { 8. };
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                w!("Edit"),
                PCWSTR(value.as_ptr()),
                WS_POPUP | style,
                (bounds.left + 9. * s).round() as i32,
                (bounds.top + top * s).round() as i32,
                (bounds.width() - 18. * s).round() as i32,
                (bounds.height() - 2. * top * s).round() as i32,
                Some(parent),
                None,
                None,
                None,
            )?;
            let edit = Edit {
                hwnd,
                field: slot,
                _font: font,
            };
            if !SetWindowSubclass(hwnd, Some(edit_proc), EDIT_SUBCLASS, action | i << 16).as_bool()
            {
                return Err(windows::core::Error::from_win32().into());
            }
            SendMessageW(
                hwnd,
                WM_SETFONT,
                Some(WPARAM(edit._font.0.0 as usize)),
                Some(LPARAM(1)),
            );
            SendMessageW(
                hwnd,
                EM_SETLIMITTEXT,
                Some(WPARAM(if multiline { 32768 } else { 2048 })),
                None,
            );
            SendMessageW(
                hwnd,
                EM_SETSEL,
                Some(WPARAM(0)),
                Some(LPARAM(if multiline { 0 } else { -1 })),
            );
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
            self.editing = Some(edit);
        }
        Ok(())
    }

    fn perform(
        &mut self,
        widgets: &prismglass_widgets::WidgetHandle,
        command: usize,
    ) -> Result<&'static str> {
        self.end_input();
        let (action, done) = match command {
            SAVE_NOTE => (
                SidebarAction::SaveNote {
                    previous: self.original.clone(),
                    text: self.fields[0].clone(),
                },
                "已保存",
            ),
            ADD_TASK => (SidebarAction::AddTask(self.fields[1].clone()), "已添加待办"),
            SAVE_DATE => (
                SidebarAction::SaveDate {
                    title: self.fields[2].clone(),
                    date: self.fields[3].clone(),
                },
                "倒计时已保存",
            ),
            ADD_LINK => (
                SidebarAction::AddLink {
                    title: self.fields[4].clone(),
                    url: self.fields[5].clone(),
                },
                "已添加收藏链接",
            ),
            WATER => (SidebarAction::Water, "已浇水"),
            COMPLETE_TASK..=580 => (
                SidebarAction::CompleteTask(
                    self.tasks
                        .get(command - COMPLETE_TASK)
                        .ok_or("待办已变化")?
                        .clone(),
                ),
                "已完成",
            ),
            OPEN_LINK..=583 => (
                SidebarAction::OpenLink(
                    self.links
                        .get(command - OPEN_LINK)
                        .ok_or("链接已变化")?
                        .clone(),
                ),
                "已交给默认浏览器",
            ),
            _ => return Err("未知侧栏操作".into()),
        };
        widgets.sidebar_action(action)?;
        match command {
            SAVE_NOTE => self.original.clone_from(&self.fields[0]),
            ADD_TASK => self.fields[1].clear(),
            ADD_LINK => {
                self.fields[4].clear();
                self.fields[5].clear();
            }
            _ => {}
        }
        Ok(done)
    }

    pub(super) fn paint(
        &self,
        gfx: &Graphics,
        p: Rect,
        s: f64,
        i: usize,
        data: &SidebarData,
        theme: Theme,
    ) -> Result<()> {
        let (main, dim) = lettering(theme);
        let fg = gfx.brush(color(main, 1.))?;
        let soft = gfx.brush(color(dim, 0.95))?;
        let face = gfx.brush(color(
            [1.; 3],
            if theme == Theme::Sky { 0.52 } else { 0.115 },
        ))?;
        let panel = |r: Rect| unsafe {
            gfx.d2d.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: bounds(r),
                    radiusX: (12. * s) as f32,
                    radiusY: (12. * s) as f32,
                },
                &face,
            );
        };
        let line = |label: &str, r: Rect, bold: bool| {
            gfx.aligned_text(
                label,
                w!("Microsoft YaHei UI"),
                ((if bold { 14. } else { 12. }) * s) as f32,
                bounds(r),
                if bold { &fg } else { &soft },
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )
        };
        let width = p.width() / s - 44.;
        if i == 4 {
            let label = self
                .date_source
                .as_deref()
                .and_then(|value| value.rsplit_once("  "))
                .map_or("尚未设置倒计时", |(title, _)| title);
            line(label, box_at(p, s, 22., 89., width, 28.), true)?;
            gfx.aligned_text(
                &data.caption(true, 4),
                w!("Microsoft YaHei UI Light"),
                (34. * s) as f32,
                bounds(box_at(p, s, 22., 118., width, 56.)),
                &fg,
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )?;
            line(
                if self.fields[3].is_empty() {
                    "设置下方的名称和日期"
                } else {
                    &self.fields[3]
                },
                box_at(p, s, 22., 177., width, 24.),
                false,
            )?;
        }
        for slot in 0..2 {
            let Some((key, _, empty)) = field(i, slot) else {
                break;
            };
            let r = input_box(p, s, i, slot);
            panel(r);
            if i == 4 {
                line(
                    if slot == 0 {
                        "事件名称"
                    } else {
                        "目标日期"
                    },
                    area(r.left, r.top - 26. * s, r.width(), 24. * s),
                    false,
                )?;
            }
            if self.editing.as_ref().is_some_and(|edit| edit.field == key) {
                continue;
            }
            let text = &self.fields[key];
            let content = if text.is_empty() {
                empty
            } else {
                text.as_str()
            };
            if i == 2 {
                for (n, part) in content.lines().take(15).enumerate() {
                    line(
                        part,
                        area(
                            r.left + 12. * s,
                            r.top + (10. + n as f64 * 22.) * s,
                            r.width() - 24. * s,
                            22. * s,
                        ),
                        !text.is_empty(),
                    )?;
                }
            } else {
                line(
                    content,
                    area(r.left + 10. * s, r.top, r.width() - 20. * s, r.height()),
                    !text.is_empty(),
                )?;
            }
        }
        if matches!(i, 3 | 5) {
            let list = if i == 3 { &self.tasks } else { &self.links };
            if list.is_empty() {
                let message = if i == 3 {
                    "暂无待办"
                } else {
                    "暂无收藏链接"
                };
                gfx.text(
                    message,
                    w!("Microsoft YaHei UI"),
                    (14. * s) as f32,
                    bounds(box_at(p, s, 22., 288., width, 46.)),
                    &soft,
                )?;
            }
            for (n, item) in list.iter().take(3).enumerate() {
                let r = item_box(p, s, i, n);
                panel(r);
                line(
                    &format!("{}   {}", if i == 3 { "○" } else { "↗" }, item),
                    area(r.left + 12. * s, r.top, r.width() - 24. * s, r.height()),
                    true,
                )?;
            }
        }
        let footnote = self.notice.as_ref().filter(|(mode, _)| *mode == i).map_or(
            match i {
                2 => "手动保存",
                3 => "本机保存 · 不读取其他应用的任务",
                5 => "仅保存你添加的网页 · 用默认浏览器打开",
                _ => "",
            },
            |(_, note)| note.as_str(),
        );
        line(footnote, box_at(p, s, 22., 556., width, 32.), false)
    }
}

impl Host<'_> {
    pub(in crate::host) fn side_command(&mut self, index: usize, command: usize) -> Result<()> {
        let owner = self.screens[index].menu_owner();
        match command {
            FIRST | SECOND_FIELD | END_INPUT => {
                let rail = &mut self.screens[index].rails[1];
                rail.dirty = true;
                if command == END_INPUT {
                    rail.forms.end_input();
                } else if let (Some(panel), Some(mode)) = (rail.panel(), rail.selected) {
                    rail.pinned = true;
                    rail.forms.begin(
                        rail.layer.window.0,
                        panel,
                        rail.scale,
                        mode,
                        command - FIRST,
                    )?;
                }
            }
            SAVE_NOTE..=583 => {
                let widgets = self.tools.widgets_handle(self.owner.0, &self.data_root)?;
                let rail = &mut self.screens[index].rails[usize::from(command != WATER)];
                let mode = rail.selected.unwrap_or_default();
                let message = match rail.forms.perform(widgets, command) {
                    Ok(text) => {
                        self.side_data.personal_changed();
                        text.into()
                    }
                    Err(error) => error.to_string(),
                };
                rail.forms.notice = Some((mode, message));
                rail.dirty = true;
            }
            WIFI => crate::local_tools::shell(owner, "ms-availablenetworks:")
                .or_else(|_| crate::local_tools::shell(owner, "ms-settings:network-wifi"))?,
            POWER => crate::local_tools::shell(owner, "ms-settings:powersleep")?,
            DESKTOP => crate::local_tools::shell(owner, "shell:Desktop")?,
            DOWNLOADS => crate::local_tools::shell(owner, "shell:Downloads")?,
            DOCUMENTS => crate::local_tools::shell(owner, "shell:Personal")?,
            TASK_MANAGER => crate::local_tools::shell(owner, "taskmgr.exe")?,
            MIXER => crate::local_tools::shell(owner, "ms-settings:apps-volume")?,
            PREVIOUS..=NEXT => {
                if let crate::island_media::Reading::Active(track) = &self.island.media.reading
                    && let Some(action) = track.controls[command - PREVIOUS]
                {
                    self.island.media.control(track.clone(), action);
                }
            }
            COMPONENTS => self.workspace_section(index, "components")?,
            LYRICS => self.workspace_section(index, "lyrics")?,
            WEATHER_SETTINGS => self.workspace_section(index, "weather")?,
            LEFT_PAGE | RIGHT_PAGE => {
                self.page_events(index, usize::from(command == RIGHT_PAGE))?
            }
            CLOSE_PAGE => {
                for rail in &mut self.screens[index].rails {
                    rail.close();
                }
            }
            _ => return Ok(()),
        }
        self.timer.schedule(self.owner.0, INPUT_WAKE_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prismglass_widgets::{WidgetOptions, sidebar_summary};

    #[test]
    #[ignore = "Creates native text fields on a non-input Windows desktop"]
    fn native_fields_keep_drafts_and_submit_to_the_shared_widget_store() -> Result<()> {
        let root = tempfile::tempdir()?;
        let _desktop = crate::addons::IsolatedDesktop::open()?;
        let owner = Native(unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("Static"),
                w!("PrismGlass test rail"),
                WS_POPUP | WS_VISIBLE,
                40,
                40,
                400,
                620,
                None,
                None,
                None,
                None,
            )?
        });
        let mut options = WidgetOptions::new(root.path().to_owned());
        options.display_scope = Some(RECT::default());
        let widgets = prismglass_widgets::start(options)?;
        let panel = area(40., 40., 400., 620.);
        let mut forms = Forms::default();
        let input = |forms: &mut Forms, mode, slot, value: &str| -> Result<HWND> {
            forms.begin(owner.0, panel, 1., mode, slot)?;
            let edit = forms.editing.as_ref().unwrap().hwnd;
            let value = value.encode_utf16().chain([0]).collect::<Vec<_>>();
            unsafe {
                assert!(IsWindowVisible(edit).as_bool());
                assert_eq!(GetWindow(edit, GW_OWNER)?, owner.0);
                SetWindowTextW(edit, PCWSTR(value.as_ptr()))?;
            }
            Ok(edit)
        };
        let command = |edit, key, expected| {
            let mut message = MSG::default();
            unsafe {
                SendMessageW(edit, WM_KEYDOWN, Some(WPARAM(key)), None);
                assert!(
                    PeekMessageW(
                        &mut message,
                        Some(owner.0),
                        WM_COMMAND,
                        WM_COMMAND,
                        PM_REMOVE
                    )
                    .as_bool()
                );
            }
            assert_eq!(message.wParam.0, expected);
        };
        let note = "侧栏编辑\r\n第二行";
        let edit = input(&mut forms, 2, 0, note)?;
        command(edit, VK_ESCAPE.0 as usize, END_INPUT);
        forms.end_input();
        assert_eq!(forms.fields[0], note);
        assert!(sidebar_summary(root.path())?.note_text.is_empty());
        forms.perform(&widgets, SAVE_NOTE)?;
        assert_eq!(sidebar_summary(root.path())?.note_text, note);
        input(&mut forms, 2, 0, "本地草稿")?;
        widgets.sidebar_action(SidebarAction::SaveNote {
            previous: note.into(),
            text: "其他窗口".into(),
        })?;
        assert!(forms.perform(&widgets, SAVE_NOTE).is_err());
        assert_eq!(forms.fields[0], "本地草稿");
        assert_eq!(sidebar_summary(root.path())?.note_text, "其他窗口");
        let edit = input(&mut forms, 3, 0, "收取快递")?;
        command(edit, VK_RETURN.0 as usize, ADD_TASK);
        forms.perform(&widgets, ADD_TASK)?;
        let data = SidebarData {
            personal: Some(sidebar_summary(root.path())?),
            ..Default::default()
        };
        forms.sync(&data);
        assert_eq!(forms.tasks, ["收取快递"]);
        forms.perform(&widgets, COMPLETE_TASK)?;
        assert_eq!(sidebar_summary(root.path())?.open_tasks, 0);
        let edit = input(&mut forms, 4, 0, "闰日")?;
        command(edit, VK_TAB.0 as usize, SECOND_FIELD);
        input(&mut forms, 4, 1, "2028-02-30")?;
        assert!(forms.perform(&widgets, SAVE_DATE).is_err());
        input(&mut forms, 4, 1, "2028-02-29")?;
        forms.perform(&widgets, SAVE_DATE)?;
        assert_eq!(
            sidebar_summary(root.path())?.date.as_deref(),
            Some("闰日  2028-02-29")
        );
        let edit = input(&mut forms, 5, 0, "示例")?;
        command(edit, VK_RETURN.0 as usize, SECOND_FIELD);
        let edit = input(&mut forms, 5, 1, "https://example.org/")?;
        command(edit, VK_RETURN.0 as usize, ADD_LINK);
        forms.perform(&widgets, ADD_LINK)?;
        assert_eq!(sidebar_summary(root.path())?.links, ["示例"]);
        assert!(forms.editing.is_none());
        Ok(())
    }
}
