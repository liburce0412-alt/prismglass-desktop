use super::*;

// Only physical coordinates and owned BGRA buffers cross the thread boundary.
// GDI objects, D2D resources and D3D readback remain on their owning threads.
#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
pub(super) enum Surface {
    Manager,
    Personal,
    Card(Kind),
}

impl Surface {
    pub(super) fn contrast(self) -> f32 {
        match self {
            Self::Card(kind) if !draw::uses_theme_ink(kind) => 0.82,
            // The compositor chooses foreground contrast from the active theme.
            _ => 0.,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Key {
    area: RECT,
    dark: bool,
    generation: u64,
}

struct Slot {
    window: isize,
    sent: Option<(Key, Instant)>,
    pending: Option<Vec<u8>>,
}

#[derive(Default)]
pub(super) struct Exchange {
    windows: Mutex<BTreeMap<Surface, Slot>>,
}

fn area(window: HWND) -> Option<RECT> {
    unsafe {
        if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
            return None;
        }
        let mut origin = POINT::default();
        let mut bounds = RECT::default();
        if !ClientToScreen(window, &mut origin).as_bool()
            || GetClientRect(window, &mut bounds).is_err()
        {
            return None;
        }
        if !(1..=8192).contains(&bounds.right) || !(1..=4096).contains(&bounds.bottom) {
            return None;
        }
        Some(RECT {
            left: origin.x,
            top: origin.y,
            right: origin.x + bounds.right,
            bottom: origin.y + bounds.bottom,
        })
    }
}

impl WidgetHandle {
    /// Called by the desktop renderer. At most one frame per surface waits
    /// for the UI thread, even during a drag or an open file dialog.
    pub fn refresh_backdrops(
        &self,
        now: Instant,
        dark: bool,
        generation: impl Fn(RECT) -> Option<u64>,
        mut render: impl FnMut(RECT, f32, f32) -> Option<Vec<u8>>,
    ) -> Option<Instant> {
        if self.bus.window.load(Ordering::Acquire) == 0 {
            return None;
        }
        let slots = &self.bus.backdrops.windows;
        let windows: Vec<_> = slots
            .lock()
            .ok()?
            .iter()
            .map(|(&surface, item)| (surface, item.window, item.sent))
            .collect();
        let mut next = None;
        let mut signal = false;
        for (surface, window, sent) in windows {
            let Some(area) = area(HWND(window as _)) else {
                continue;
            };
            let Some(generation) = generation(area) else {
                continue;
            };
            let key = Key {
                area,
                dark,
                generation,
            };
            if let Some((old, previous)) = sent {
                if old == key {
                    continue;
                }
                let delay = if old.dark != dark {
                    0
                } else if old.area != area {
                    16
                } else {
                    80
                };
                let due = previous + Duration::from_millis(delay);
                if now < due {
                    next = Some(next.map_or(due, |time: Instant| time.min(due)));
                    continue;
                }
            }
            let radius = match surface {
                Surface::Manager | Surface::Personal => 0.,
                Surface::Card(kind) => {
                    let width = (area.right - area.left) as f32;
                    let height = (area.bottom - area.top) as f32;
                    let (w, h) = kind.size();
                    let scale = (width / w as f32).min(height / h as f32);
                    23.5 * scale
                }
            };
            let Some(pixels) = render(area, radius, surface.contrast()) else {
                continue;
            };
            if pixels.len() != ((area.right - area.left) * (area.bottom - area.top) * 4) as usize {
                continue;
            }
            let mut entries = slots.lock().ok()?;
            let Some(slot) = entries.get_mut(&surface).filter(|s| s.window == window) else {
                continue;
            };
            slot.sent = Some((key, now));
            signal |= slot.pending.is_none();
            slot.pending = Some(pixels);
        }
        if signal && self.bus.post(Command::Backdrops).is_err() {
            for slot in slots.lock().ok()?.values_mut() {
                slot.sent = None;
                slot.pending = None;
            }
        }
        next
    }
}

impl Host {
    pub(super) fn reset_theme_glass(&mut self) {
        if let Ok(mut slots) = self.bus.backdrops.windows.lock() {
            for (&surface, slot) in slots.iter_mut() {
                if let Surface::Card(kind) = surface {
                    if !draw::uses_theme_ink(kind) {
                        continue;
                    }
                    art::invalidate_backdrop(kind);
                }
                self.backdrops.remove(&surface);
                slot.sent = None;
                slot.pending = None;
            }
        }
        self.wake_glass();
    }

    pub(super) fn track(&self, surface: Surface, window: HWND) {
        if self.renderer.is_none() {
            return;
        }
        if let Ok(mut slots) = self.bus.backdrops.windows.lock() {
            slots.entry(surface).or_insert(Slot {
                window: window.0 as isize,
                sent: None,
                pending: None,
            });
        }
        self.wake_glass();
    }

    pub(super) fn wake_glass(&self) {
        if let Some(renderer) = self.renderer {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(renderer as _)),
                    chrome::WAKE_RENDERER,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }

    pub(super) fn release_backdrop(&mut self, surface: Surface) {
        if let Ok(mut slots) = self.bus.backdrops.windows.lock() {
            slots.remove(&surface);
        }
        self.backdrops.remove(&surface);
        if let Surface::Card(kind) = surface {
            art::invalidate_backdrop(kind);
        }
    }

    pub(super) fn receive_backdrops(&mut self) -> io::Result<()> {
        let pending: Vec<_> = self
            .bus
            .backdrops
            .windows
            .lock()
            .map_err(error)?
            .iter_mut()
            .filter_map(|(&surface, item)| {
                Some((
                    surface,
                    HWND(item.window as _),
                    item.sent?.0,
                    item.pending.take()?,
                ))
            })
            .collect();
        for (surface, window, key, pixels) in pending {
            if area(window) != Some(key.area) || key.dark != (self.state.data.theme == Theme::Astro)
            {
                if let Ok(mut slots) = self.bus.backdrops.windows.lock()
                    && let Some(slot) = slots.get_mut(&surface)
                    && slot.sent.is_some_and(|(sent, _)| sent == key)
                {
                    slot.sent = None;
                }
                self.wake_glass();
                continue;
            }
            let width = key.area.right - key.area.left;
            let height = key.area.bottom - key.area.top;
            let image = Raster::backdrop(width, height, &pixels)?;
            if surface == Surface::Personal
                && let Some(panel) = &self.personal
            {
                let palette = manager::Palette::for_window(self.state.data.theme, Some(&image));
                panel.set_palette(palette, Some(&image));
            }
            if let Surface::Card(kind) = surface {
                art::invalidate_backdrop(kind);
            }
            self.backdrops.insert(surface, image);
            match surface {
                Surface::Card(_) => changed(window),
                _ => redraw_dialog(window),
            }
        }
        Ok(())
    }
}
