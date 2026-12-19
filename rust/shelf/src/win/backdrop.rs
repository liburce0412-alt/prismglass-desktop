//! The editor and its child controls share one sample in physical coordinates.
//! The color-key shelf samples only its visible toolbar. Crop and exported PNG
//! pixels never enter this exchange.
use super::*;

#[derive(Clone, Copy, PartialEq)]
struct Target {
    area: RECT,
    dark: bool,
    editor: bool,
}

#[derive(Default)]
struct Slot {
    target: Option<Target>,
    sent: Option<(Target, u64, Instant)>,
    changed: bool,
    pending: Option<Vec<u8>>,
}

#[derive(Default)]
pub(super) struct Exchange {
    renderer: AtomicIsize,
    slot: Mutex<Slot>,
}

pub(super) struct Frame {
    area: RECT,
    image: gdi::SurfaceDc,
}

impl ShelfHandle {
    /// The owner thread is notified when the editor moves or the toolbar opens.
    pub fn set_renderer(&self, window: isize) {
        self.backdrop.renderer.store(window, Ordering::Release);
    }

    pub fn refresh_backdrops(
        &self,
        now: Instant,
        dark: bool,
        generation: impl Fn(RECT) -> Option<u64>,
        mut render: impl FnMut(RECT, f32, f32) -> Option<Vec<u8>>,
    ) -> Option<Instant> {
        if self.window.load(Ordering::Acquire) == 0 {
            return None;
        }
        let (target, sent, changed) = {
            let slot = self.backdrop.slot.lock().ok()?;
            (
                slot.target.filter(|t| t.dark == dark)?,
                slot.sent,
                slot.changed,
            )
        };
        let version = generation(target.area)?;
        if let Some((last, serial, when)) = sent {
            if !changed && last == target && version == serial {
                return None;
            }
            if last.editor == target.editor && last.dark == target.dark {
                let delay = if target.area == last.area { 80 } else { 16 };
                let due = when + Duration::from_millis(delay);
                if now < due {
                    return Some(due);
                }
            }
        }
        let pixels = render(target.area, 0., 0.)?;
        let width = (target.area.right - target.area.left) as u32;
        let height = (target.area.bottom - target.area.top) as u32;
        if pixels.len() != crate::image::byte_len(width, height).ok()? {
            return None;
        }
        let mut slot = self.backdrop.slot.lock().ok()?;
        if slot.target != Some(target) {
            return None;
        }
        slot.sent = Some((target, version, now));
        slot.changed = false;
        if slot.pending.replace(pixels).is_none() && self.post(BACKDROP).is_err() {
            slot.sent = None;
            slot.pending = None;
        }
        None
    }
}

impl Ui {
    fn glass_target(&self, hwnd: HWND) -> Option<Target> {
        if self.suspended()
            || unsafe { !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() }
        {
            return None;
        }
        let area = match self.mode {
            Mode::Crop(_) => return None,
            Mode::Editor(_) => {
                let mut at = POINT::default();
                if !unsafe { ClientToScreen(hwnd, &mut at) }.as_bool() {
                    return None;
                }
                let rect = client(hwnd);
                RECT {
                    left: at.x,
                    top: at.y,
                    right: at.x + rect.right,
                    bottom: at.y + rect.bottom,
                }
            }
            Mode::Shelf => self
                .buttons
                .iter()
                .filter_map(|&(id, button)| {
                    if id >= 110 || !unsafe { IsWindowVisible(button) }.as_bool() {
                        return None;
                    }
                    let mut rect = RECT::default();
                    unsafe { GetWindowRect(button, &mut rect) }.ok()?;
                    Some(rect)
                })
                .reduce(|a, b| RECT {
                    left: a.left.min(b.left),
                    top: a.top.min(b.top),
                    right: a.right.max(b.right),
                    bottom: a.bottom.max(b.bottom),
                })?,
        };
        (!empty(area)).then_some(Target {
            area,
            editor: matches!(self.mode, Mode::Editor(_)),
            dark: self.options.dark,
        })
    }

    pub(super) fn request_glass(&self, hwnd: HWND) {
        let target = self.glass_target(hwnd);
        let Ok(mut slot) = self.backdrop.slot.lock() else {
            return;
        };
        if slot.target == target {
            return;
        }
        let translate = slot.target.zip(target).is_some_and(|(a, b)| {
            a.editor == b.editor
                && a.dark == b.dark
                && a.area.right - a.area.left == b.area.right - b.area.left
                && a.area.bottom - a.area.top == b.area.bottom - b.area.top
        });
        slot.target = target;
        slot.pending = None;
        slot.changed = true;
        if target.is_none() {
            slot.sent = None;
        }
        drop(slot);
        // Keep the last complete frame during a drag until the new sample
        // reaches the UI thread. Never stretch a texture after a DPI change.
        if let Some(target) = target.filter(|_| translate) {
            if let Some(frame) = self.glass.borrow_mut().as_mut() {
                frame.area = target.area;
            }
        } else {
            self.glass.take();
        }
        let renderer = self.backdrop.renderer.load(Ordering::Acquire);
        if renderer != 0 && target.is_some() {
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(renderer as _)),
                    chrome::WAKE_RENDERER,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
        }
    }

    pub(super) fn receive_glass(&self, hwnd: HWND) {
        let (target, pixels) = {
            let Ok(mut slot) = self.backdrop.slot.lock() else {
                return;
            };
            let (Some(target), Some(pixels)) = (slot.target, slot.pending.take()) else {
                return;
            };
            (target, pixels)
        };
        if self.glass_target(hwnd) != Some(target) {
            self.request_glass(hwnd);
            return;
        }
        let area = target.area;
        let Ok(image) = gdi::SurfaceDc::backdrop(
            (area.right - area.left) as u32,
            (area.bottom - area.top) as u32,
            &pixels,
        ) else {
            return;
        };
        self.glass.replace(Some(Frame { area, image }));
        if target.editor {
            repaint(hwnd);
        }
        for &(_, button) in &self.buttons {
            if unsafe { IsWindowVisible(button) }.as_bool() {
                repaint(button);
            }
        }
    }

    pub(super) fn paint_glass(&self, hwnd: HWND, dc: HDC, rect: RECT) -> bool {
        let glass = self.glass.borrow();
        let Some(frame) = glass.as_ref() else {
            return false;
        };
        let mut at = POINT {
            x: rect.left,
            y: rect.top,
        };
        if !unsafe { ClientToScreen(hwnd, &mut at) }.as_bool()
            || at.x < frame.area.left
            || at.y < frame.area.top
            || at.x + rect.right - rect.left > frame.area.right
            || at.y + rect.bottom - rect.top > frame.area.bottom
        {
            return false;
        }
        frame
            .image
            .paint_at(dc, rect, at.x - frame.area.left, at.y - frame.area.top)
    }
}
