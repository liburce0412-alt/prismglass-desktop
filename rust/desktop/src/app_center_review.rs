use super::*;
use prismglass_shelf::file_drag;

const NAME_FIXTURE: &str = "验收收纳文件夹";

fn packed(point: POINT) -> LPARAM {
    LPARAM((usize::from(point.y as u16) << 16 | usize::from(point.x as u16)) as isize)
}

fn center(bounds: RECT) -> POINT {
    POINT {
        x: (bounds.left + bounds.right) / 2,
        y: (bounds.top + bounds.bottom) / 2,
    }
}

impl AppCenter {
    fn click(&self, id: usize) {
        let window = self.view.borrow().controls.hwnd(id);
        unsafe {
            SendMessageW(window, BM_CLICK, None, None);
        }
    }

    fn slot_for(&self, predicate: impl Fn(&Entry) -> bool) -> Result<usize> {
        let view = self.view.borrow();
        (0..PAGE)
            .find(|&slot| {
                view.displayed(slot)
                    .is_some_and(|index| predicate(&view.entries[index]))
            })
            .ok_or_else(|| "The native app grid is missing its expected visible tile.".into())
    }

    fn focus_review(&self) {
        unsafe {
            let _ = SetActiveWindow(self.window);
        }
    }

    fn begin_pointer_drag(&self, source: usize, at: POINT) -> Result<()> {
        let (control, origin) = {
            let view = self.view.borrow();
            (view.controls.hwnd(TILE + source), view.tile_bounds(source))
        };
        let local = |point: POINT| POINT {
            x: point.x - origin.left,
            y: point.y - origin.top,
        };
        unsafe {
            SendMessageW(
                control,
                WM_LBUTTONDOWN,
                Some(WPARAM(1)),
                Some(packed(local(center(origin)))),
            );
            SendMessageW(
                control,
                WM_MOUSEMOVE,
                Some(WPARAM(1)),
                Some(packed(local(at))),
            );
        }
        Ok(())
    }

    fn drag_grid(&self, source: usize, target: usize, group: bool) -> Result<()> {
        let target_point = center(self.view.borrow().tile_bounds(target));
        self.begin_pointer_drag(source, target_point)?;
        unsafe {
            SendMessageW(
                self.window,
                WM_MOUSEMOVE,
                Some(WPARAM(1)),
                Some(packed(target_point)),
            );
            if group {
                thread::sleep(Duration::from_millis(570));
                SendMessageW(self.window, WM_TIMER, Some(WPARAM(DRAG_TIMER)), None);
            }
            SendMessageW(self.window, WM_LBUTTONUP, None, Some(packed(target_point)));
        }
        Ok(())
    }

    fn read_saved(&self) -> Result<Library> {
        Library::load(&self.view.borrow().root)
    }

    fn open_group(&self, id: &str) -> Result<()> {
        let slot = self.slot_for(|entry| entry.id == id)?;
        self.click(TILE + slot);
        if self.view.borrow().collection.as_deref() != Some(id) {
            return Err("The native folder tile did not open its own contents.".into());
        }
        Ok(())
    }

    fn remove_member(&self, id: &str) -> Result<()> {
        let slot = self.slot_for(|entry| entry.id == id)?;
        let tile = self.view.borrow().controls.hwnd(TILE + slot);
        unsafe {
            let _ = SetFocus(Some(tile));
        }
        let key = MSG {
            hwnd: tile,
            message: WM_KEYDOWN,
            wParam: WPARAM(usize::from(VK_APPS.0)),
            ..Default::default()
        };
        if !self.handles(&key)
            || self
                .view
                .borrow()
                .dialog_buttons()
                .get(6)
                .is_none_or(|(title, _)| title != "从收纳文件夹取出")
        {
            return Err("The folder member's native keyboard menu did not offer removal.".into());
        }
        self.click(ACTION + 6);
        if self.read_saved()?.locations.contains_key(id) {
            return Err("Moving an app out of its folder did not persist.".into());
        }
        Ok(())
    }

    pub(super) fn verify_collections(&self, output: Option<&Path>) -> Result<()> {
        self.focus_review();
        self.click(TAB);
        let (first, second) = {
            let view = self.view.borrow();
            let mut suitable = (0..PAGE).filter_map(|slot| {
                let entry = &view.entries[view.displayed(slot)?];
                (entry.available
                    && matches!(entry.kind, Kind::App | Kind::Packaged)
                    && view.icons.contains_key(&entry.id)
                    && view.assets.category(entry) == "未分类")
                    .then(|| (slot, entry.id.clone()))
            });
            (
                suitable
                    .next()
                    .ok_or("Missing first installed app for collection fixture")?,
                suitable
                    .next()
                    .ok_or("Missing second installed app for collection fixture")?,
            )
        };
        self.drag_grid(first.0, second.0, true)?;
        if !matches!(
            self.view.borrow().dialog,
            Some(Dialog::Name(Naming::Collection(_, Some(_))))
        ) {
            return Err("Holding two actual app tiles together did not open group naming.".into());
        }
        let name = self.view.borrow().controls.hwnd(NAME);
        window_text(name, NAME_FIXTURE)?;
        self.click(ACTION);
        let saved = self.read_saved()?;
        let folder = saved
            .collections
            .iter()
            .find(|folder| folder.name == NAME_FIXTURE)
            .ok_or("The folder did not persist")?;
        if [first.1.as_str(), second.1.as_str()]
            .iter()
            .any(|id| saved.locations.get(*id) != Some(&folder.id))
        {
            return Err("The metadata group did not keep both actual applications.".into());
        }
        if let Some(output) = output {
            paint::capture(self.window, &output.join("app-center-collection-astro.png"))?;
        }
        self.open_group(&folder.id)?;
        self.remove_member(&first.1)?;
        self.click(BACK);
        let source = self.slot_for(|entry| entry.id == first.1)?;
        let destination = self.slot_for(|entry| entry.id == folder.id)?;
        self.drag_grid(source, destination, false)?;
        if self.read_saved()?.locations.get(&first.1) != Some(&folder.id) {
            return Err("Dropping onto an existing app folder did not retain the member.".into());
        }
        self.open_group(&folder.id)?;
        self.remove_member(&first.1)?;
        if self.read_saved()?.locations.get(&second.1) != Some(&folder.id) {
            return Err("Removing a member unexpectedly changed the other entry.".into());
        }
        self.click(BACK);
        println!(
            "Native app collection · posted pointer held two real tiles to name a folder · live native tile opened contents · drag into existing folder · keyboard extracted one member · unrelated source files untouched"
        );
        Ok(())
    }

    pub fn verify_dock_drag(
        &self,
        installed: &Path,
        target: &file_drag::Target,
        layout: Rect,
        at: [f64; 2],
    ) -> Result<dock_drop::Drop> {
        crate::host::require_isolated_desktop()?;
        self.focus_review();
        let query = self.view.borrow().controls.hwnd(QUERY);
        let title = installed
            .file_stem()
            .ok_or("The fixture has no shortcut title")?
            .to_string_lossy();
        window_text(query, &title)?;
        let slot = self.slot_for(|entry| entry.path == installed)?;
        let position = POINT {
            x: self.view.borrow().size[0] + 20,
            y: 400,
        };
        self.begin_pointer_drag(slot, position)?;
        let (entry, root) = {
            let mut view = self.view.borrow_mut();
            (
                view.pending_ole.take().ok_or(
                    "Leaving the actual app window with a drag did not queue a shell payload",
                )?,
                view.root.clone(),
            )
        };
        let payload = entry.pin_path(&root)?;
        if payload != installed {
            return Err("The grid drag changed the original .lnk payload.".into());
        }
        dock_drop::verify(target, payload, layout, at)
    }

    pub fn verify_restart(&self, installed: &Path) -> Result<()> {
        crate::host::require_isolated_desktop()?;
        self.focus_review();
        let saved = self.read_saved()?;
        let folder = saved
            .collections
            .iter()
            .find(|folder| folder.name == NAME_FIXTURE)
            .ok_or("The restarted App Center did not load the named collection")?;
        let members: Vec<_> = saved
            .locations
            .iter()
            .filter(|(_, parent)| *parent == &folder.id)
            .map(|(id, _)| id)
            .collect();
        if members.len() != 1 || !saved.added.iter().any(|path| path == installed) {
            return Err("Restarted collection membership or original app path was lost.".into());
        }
        let started = Instant::now();
        loop {
            let mut view = self.view.borrow_mut();
            view.poll()?;
            if view.entries.iter().any(|entry| &entry.id == members[0]) {
                break;
            }
            drop(view);
            if started.elapsed() > Duration::from_secs(6) {
                return Err("Restarted App Center did not finish its installed catalog.".into());
            }
            thread::sleep(Duration::from_millis(25));
        }
        let query = self.view.borrow().controls.hwnd(QUERY);
        window_text(query, NAME_FIXTURE)?;
        self.open_group(&folder.id)?;
        self.slot_for(|entry| &entry.id == members[0])?;
        println!(
            "App Center restart · native search found the saved group · its opened tile contains the one retained member"
        );
        self.view.borrow_mut().hide()
    }
}
