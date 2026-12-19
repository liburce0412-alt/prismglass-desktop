#[path = "stage_cards.rs"]
mod strip_cards;
use std::{
    rc::Rc,
    time::{Duration, Instant},
};
use strip_cards::application_icon;

use windows::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Direct2D::{
            Common::{D2D_RECT_F, D2D1_COLOR_F},
            D2D1_ANTIALIAS_MODE_ALIASED, D2D1_INTERPOLATION_MODE_LINEAR, ID2D1Bitmap1,
        },
        UI::{
            Controls::WM_MOUSELEAVE,
            Input::KeyboardAndMouse::{
                ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
            },
            WindowsAndMessaging::*,
        },
    },
    core::w,
};
use windows_numerics::Matrix4x4;

use crate::{
    Result,
    graphics::{Composition, Graphics, Target, WindowPreviewCapture},
    stage::Identity,
};

const CLASS: windows::core::PCWSTR = w!("PrismGlassRustStageCards");
pub const EVENT: u32 = WM_APP + 71;
const ROW: f32 = 136.;
const BAND: f32 = 36.;
const SPEED: f32 = 280.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pick {
    pub group: u32,
    pub window: Option<HWND>,
}

pub struct Group {
    pub id: u32,
    pub selected: bool,
    pub active: bool,
    pub members: Vec<(HWND, Identity)>,
}

struct Card {
    pick: Pick,
    rect: D2D_RECT_F,
    tilt: f32,
}

impl Card {
    fn hit(&self, x: f32, y: f32) -> bool {
        let r = &self.rect;
        let (cx, cy) = ((r.left + r.right) * 0.5, (r.top + r.bottom) * 0.5);
        let half = (r.right - r.left) * 0.5;
        let slope = self.tilt.sin() / (r.right - r.left).max(1.) * 0.72;
        let projected_x = x - cx;
        let local_x = projected_x / (self.tilt.cos() - projected_x * slope);
        local_x.abs() <= half && (y - cy).abs() * (1. + slope * local_x) <= (r.bottom - r.top) * 0.5
    }
}

#[derive(Default)]
struct Scroll {
    top: f32,
    target: f32,
    edge: f32,
}

impl Scroll {
    fn limit(height: f32, count: usize) -> f32 {
        (ROW * count as f32 - height).max(0.)
    }

    fn move_target(&mut self, delta: f32, limit: f32) {
        self.target = (self.target + delta).clamp(0., limit);
    }

    fn edge_at(&mut self, y: f32, height: f32) {
        let band = BAND.min(height * 0.35);
        self.edge = if (0. ..band).contains(&y) {
            -(1. - y / band)
        } else if (height - band..height).contains(&y) {
            1. - (height - y) / band
        } else {
            0.
        };
    }

    fn advance(&mut self, seconds: f32, limit: f32, reduced: bool) {
        self.top = self.top.clamp(0., limit);
        self.target = self.target.clamp(0., limit);
        if self.edge != 0. {
            // Integrate from the displayed position so leaving the edge stops immediately.
            self.top = (self.top + self.edge * seconds * SPEED).clamp(0., limit);
            self.target = self.top;
        } else {
            let difference = self.target - self.top;
            if reduced || difference.abs() <= 0.75 {
                self.top = self.target;
            } else {
                self.top += difference * (1. - (-14. * seconds).exp());
            }
        }
    }

    fn moving(&self, limit: f32) -> bool {
        self.top != self.target
            || (self.edge < 0. && self.top > 0.)
            || (self.edge > 0. && self.top < limit)
    }
}

struct Picture {
    source: HWND,
    identity: Identity,
    capture: Option<WindowPreviewCapture>,
    icon: Option<ID2D1Bitmap1>,
    cached: Option<ID2D1Bitmap1>,
    retry: Instant,
    revision: Option<u64>,
}

impl Picture {
    fn bitmap(&mut self, graphics: &Graphics, now: Instant) -> Option<ID2D1Bitmap1> {
        if Identity::of(self.source) != Some(self.identity)
            || crate::stage::Thumbnail::protected(self.source)
        {
            self.capture = None;
            self.cached = None;
            return None;
        }
        if unsafe { IsIconic(self.source).as_bool() } {
            self.capture = None;
            return self.cached.clone();
        }
        if self.capture.is_none() && now >= self.retry {
            self.retry = now + Duration::from_secs(1);
            self.capture = WindowPreviewCapture::open(graphics, self.source).ok();
        }
        if let Some(capture) = &mut self.capture {
            match capture.frame(graphics) {
                Ok(bitmap) => {
                    if bitmap.is_some() {
                        self.cached = bitmap;
                    }
                    return self.cached.clone();
                }
                Err(_) => {
                    self.capture = None;
                    self.retry = now + Duration::from_secs(1);
                }
            }
        }
        None
    }
}

pub struct Rail {
    window: HWND,
    graphics: Rc<Graphics>,
    surface: Option<Composition>,
    target: Option<Target>,
    groups: Vec<Group>,
    pictures: Vec<Picture>,
    scroll: Scroll,
    pointer: Option<(f32, f32)>,
    press: Option<Pick>,
    scale: f32,
    last: Instant,
    reduced: bool,
    dirty: bool,
    floating: bool,
    hover: std::collections::BTreeMap<u32, f32>,
    dragging: Option<(u32, f32, f32)>,
    destination: Option<u32>,
}

unsafe extern "system" fn procedure(hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_MOUSEMOVE => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut track);
            }
            WM_LBUTTONDOWN => {
                SetCapture(hwnd);
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MOUSELEAVE | WM_MOUSEWHEEL | WM_CAPTURECHANGED => {}
            _ => return DefWindowProcW(hwnd, message, wp, lp),
        }
        if let Ok(parent) = GetParent(hwnd) {
            let payload = if message == WM_MOUSEWHEEL {
                LPARAM(wp.0 as isize)
            } else {
                lp
            };
            SendMessageW(parent, EVENT, Some(WPARAM(message as usize)), Some(payload));
        }
        if message == WM_LBUTTONUP {
            let _ = ReleaseCapture();
        }
        LRESULT(0)
    }
}

fn rectangle(left: f32, top: f32, right: f32, bottom: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left,
        top,
        right,
        bottom,
    }
}

fn ink(r: f32, g: f32, b: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a: 1. }
}

fn perspective(bounds: &D2D_RECT_F, angle: f32) -> Matrix4x4 {
    let x = (bounds.left + bounds.right) * 0.5;
    let y = (bounds.top + bounds.bottom) * 0.5;
    let slope = angle.sin() / (bounds.right - bounds.left).max(1.) * 0.72;
    let horizontal = angle.cos() + x * slope;
    let vertical = y * slope;
    Matrix4x4 {
        M11: horizontal,
        M12: vertical,
        M13: 0.,
        M14: slope,
        M21: 0.,
        M22: 1.,
        M23: 0.,
        M24: 0.,
        M31: 0.,
        M32: 0.,
        M33: 1.,
        M34: 0.,
        M41: x - horizontal * x,
        M42: -vertical * x,
        M43: 0.,
        M44: 1. - slope * x,
    }
}

fn card_size(rect: &D2D_RECT_F, bitmap: &ID2D1Bitmap1) -> D2D_RECT_F {
    let size = unsafe { bitmap.GetSize() };
    if size.width <= 0. || size.height <= 0. {
        return *rect;
    }
    let k = ((rect.right - rect.left) / size.width).min((rect.bottom - rect.top) / size.height);
    let (x, y) = ((rect.left + rect.right) / 2., (rect.top + rect.bottom) / 2.);
    rectangle(
        x - k * size.width / 2.,
        y - k * size.height / 2.,
        x + k * size.width / 2.,
        y + k * size.height / 2.,
    )
}

impl Rail {
    pub fn new(
        parent: HWND,
        instance: HINSTANCE,
        graphics: Rc<Graphics>,
        reduced: bool,
    ) -> Result<Self> {
        let window = unsafe {
            if GetClassInfoW(Some(instance), CLASS, &mut WNDCLASSW::default()).is_err()
                && RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(procedure),
                    hInstance: instance,
                    lpszClassName: CLASS,
                    hCursor: LoadCursorW(None, IDC_HAND)?,
                    ..Default::default()
                }) == 0
            {
                return Err(windows::core::Error::from_win32().into());
            }
            CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP,
                CLASS,
                w!("窗口组预览"),
                WS_CHILD,
                0,
                0,
                1,
                1,
                Some(parent),
                None,
                Some(instance),
                None,
            )?
        };
        Ok(Self {
            window,
            graphics,
            surface: None,
            target: None,
            groups: Vec::new(),
            pictures: Vec::new(),
            scroll: Scroll::default(),
            pointer: None,
            press: None,
            scale: 1.,
            last: Instant::now(),
            reduced,
            dirty: true,
            floating: false,
            hover: std::collections::BTreeMap::new(),
            dragging: None,
            destination: None,
        })
    }

    pub fn floating(mut self) -> Self {
        self.floating = true;
        self
    }

    pub fn set_drag(&mut self, drag: Option<(u32, f32, f32)>, destination: Option<u32>) {
        self.dragging = drag;
        self.destination = destination;
        self.scroll.edge = 0.;
        self.dirty = true;
    }

    pub fn pick(&self, payload: LPARAM) -> Option<Pick> {
        self.hit(self.point(payload))
    }

    fn inset(&self) -> f32 {
        if self.floating { 24. } else { 0. }
    }

    pub fn resize(&mut self, rect: RECT, scale: f64) -> Result<()> {
        let width = (rect.right - rect.left).max(1) as u32;
        let height = (rect.bottom - rect.top).max(1) as u32;
        unsafe {
            SetWindowPos(
                self.window,
                None,
                rect.left,
                rect.top,
                width as i32,
                height as i32,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )?;
        }
        self.scale = scale as f32;
        self.dirty = true;
        if self
            .target
            .as_ref()
            .is_some_and(|view| view.width == width && view.height == height)
        {
            return Ok(());
        }
        let buffer = self.graphics.target(width, height)?;
        if let Some(surface) = &self.surface {
            surface.resize(width, height)?;
        } else {
            self.surface = Some(self.graphics.compose_layer(self.window, width, height)?);
        }
        self.target = Some(buffer);
        Ok(())
    }

    pub fn groups(&mut self, groups: Vec<Group>, reveal: bool) {
        self.dirty = true;
        self.hover
            .retain(|id, _| groups.iter().any(|group| group.id == *id));
        self.groups = groups;
        let height = self.height();
        let limit = Scroll::limit(height, self.groups.len());
        self.scroll.move_target(0., limit);
        if let Some(index) = self
            .groups
            .iter()
            .position(|group| group.selected)
            .filter(|_| reveal)
        {
            let y = index as f32 * ROW;
            self.scroll.target = self
                .scroll
                .target
                .clamp((y + ROW - height).min(y), y)
                .clamp(0., limit);
        }
    }

    pub fn hide(&mut self) {
        unsafe {
            let _ = ShowWindow(self.window, SW_HIDE);
        }
        self.press = None;
        self.pointer = None;
        self.pictures.clear();
        self.scroll = Scroll::default();
        self.surface = None;
        self.target = None;
    }

    pub fn accepts_wheel(&self, location: LPARAM) -> bool {
        let x = i32::from(location.0 as i16);
        let y = i32::from((location.0 >> 16) as i16);
        let mut bounds = RECT::default();
        (unsafe { GetWindowRect(self.window, &mut bounds).is_ok() })
            && (bounds.left..bounds.right).contains(&x)
            && (bounds.top..bounds.bottom).contains(&y)
    }

    fn height(&self) -> f32 {
        self.target.as_ref().map_or(1., |view| {
            (view.height as f32 / self.scale - self.inset()).max(1.)
        })
    }

    fn rows(&self) -> impl Iterator<Item = (&Group, f32)> {
        let height = self.height();
        let first = (self.scroll.top / ROW).floor() as usize;
        self.groups
            .iter()
            .enumerate()
            .skip(first)
            .take_while(move |(index, _)| (*index as f32 * ROW - self.scroll.top) < height)
            .map(move |(index, group)| (group, self.inset() + index as f32 * ROW - self.scroll.top))
    }

    fn cards(&self, group: &Group, y: f32) -> Vec<Card> {
        if self.floating {
            return self.strip_cards(group, y);
        }
        let width = self
            .target
            .as_ref()
            .map_or(300., |view| view.width as f32 / self.scale);
        let gap = 7.;
        let cell = (width - 2. * gap) / 3.;
        let pictures = group.members.iter().copied().take(3);
        pictures
            .enumerate()
            .map(|(index, (window, _))| {
                let left = gap + index as f32 * cell;
                let rect = rectangle(left + 2., y + 27., left + cell - 4., y + ROW - 7.);
                let tilt = if self.reduced {
                    0.
                } else {
                    let initial = [0.19, 0.12, -0.19][index];
                    self.pointer.map_or(initial, |(x, y)| {
                        let center = (rect.left + rect.right) * 0.5;
                        let height = (rect.top + rect.bottom) * 0.5;
                        let relative = (x - center) / (cell * 0.53);
                        let influence =
                            (1. - relative.abs()).max(0.) * (1. - (y - height).abs() / 55.).max(0.);
                        initial + (-relative.clamp(-1., 1.) * 0.30 - initial) * influence
                    })
                };
                Card {
                    pick: Pick {
                        group: group.id,
                        window: Some(window),
                    },
                    rect,
                    tilt,
                }
            })
            .collect()
    }

    fn point(&self, lparam: LPARAM) -> (f32, f32) {
        (
            (lparam.0 as i16) as f32 / self.scale,
            ((lparam.0 >> 16) as i16) as f32 / self.scale,
        )
    }

    fn hit(&self, at: (f32, f32)) -> Option<Pick> {
        let (x, y) = at;
        let width = self
            .target
            .as_ref()
            .map_or(1., |view| view.width as f32 / self.scale);
        if !(0. ..width).contains(&x) || !(self.inset()..self.inset() + self.height()).contains(&y)
        {
            return None;
        }
        let (group, top) = self
            .rows()
            .find(|(_, top)| (*top..*top + ROW).contains(&y))?;
        Some(
            self.cards(group, top)
                .iter()
                .find(|card| card.hit(x, y))
                .map_or(
                    Pick {
                        group: group.id,
                        window: None,
                    },
                    |card| card.pick,
                ),
        )
    }

    pub fn input(&mut self, message: u32, payload: LPARAM) -> Option<Pick> {
        match message {
            WM_MOUSEMOVE => {
                let at = self.point(payload);
                self.dirty |= self.pointer != Some(at);
                self.pointer = Some(at);
                self.scroll.edge_at(at.1 - self.inset(), self.height());
            }
            WM_MOUSELEAVE => {
                self.dirty |= self.pointer.is_some();
                self.pointer = None;
                self.scroll.edge = 0.;
            }
            WM_MOUSEWHEEL => {
                let delta = (payload.0 >> 16) as i16 as f32;
                self.scroll.edge = 0.;
                self.scroll.move_target(
                    -delta * 0.75,
                    Scroll::limit(self.height(), self.groups.len()),
                );
            }
            WM_LBUTTONDOWN => self.press = self.hit(self.point(payload)),
            WM_LBUTTONUP => {
                let up = self.hit(self.point(payload));
                return self.press.take().filter(|pressed| Some(*pressed) == up);
            }
            WM_CAPTURECHANGED => self.press = None,
            _ => {}
        }
        None
    }

    pub fn frame(&mut self, now: Instant) -> Result<u32> {
        let height = self.height();
        let limit = Scroll::limit(height, self.groups.len());
        let seconds = now
            .saturating_duration_since(self.last)
            .as_secs_f32()
            .min(0.06);
        self.last = now;
        let previous = self.scroll.top;
        self.scroll.advance(seconds, limit, self.reduced);
        let hover = self.update_hover(seconds);
        let mut dirty = self.dirty || hover || previous != self.scroll.top;
        let interval = if self.scroll.moving(limit) || hover {
            16
        } else {
            120
        };
        let (Some(target), Some(surface)) = (&self.target, &self.surface) else {
            return Ok(120);
        };
        let rows: Vec<_> = self
            .rows()
            .map(|(group, y)| {
                (
                    group.id,
                    group.selected,
                    group.active,
                    y,
                    self.cards(group, y),
                )
            })
            .collect();
        let sources: Vec<_> = self
            .rows()
            .flat_map(|(group, _)| group.members.iter().copied().take(3))
            .collect();
        let picture_count = self.pictures.len();
        self.pictures
            .retain(|picture| sources.contains(&(picture.source, picture.identity)));
        dirty |= picture_count != self.pictures.len();
        for (source, identity) in sources {
            if !self.pictures.iter().any(|picture| picture.source == source) {
                self.pictures.push(Picture {
                    source,
                    identity,
                    capture: None,
                    icon: if self.floating {
                        application_icon(&self.graphics, source)
                    } else {
                        None
                    },
                    cached: None,
                    retry: now,
                    revision: None,
                });
            }
        }
        let photos: Vec<_> = self
            .pictures
            .iter_mut()
            .map(|picture| {
                let bitmap = picture.bitmap(&self.graphics, now);
                let revision = if bitmap.is_some() {
                    picture.capture.as_ref().map(WindowPreviewCapture::revision)
                } else {
                    None
                };
                dirty |= revision != picture.revision;
                picture.revision = revision;
                (picture.source, bitmap)
            })
            .collect();
        if !dirty {
            return Ok(interval);
        }
        self.paint(target, &rows, &photos)?;
        self.graphics.flip(surface, target, 0)?;
        self.dirty = false;
        unsafe {
            if !IsWindowVisible(self.window).as_bool() {
                let _ = ShowWindow(self.window, SW_SHOWNA);
            }
        }
        Ok(interval)
    }

    pub fn input_deadline(&self, now: Instant, period: Duration) -> Instant {
        (self.last + period).max(now)
    }

    fn paint(
        &self,
        target: &Target,
        rows: &[(u32, bool, bool, f32, Vec<Card>)],
        photos: &[(HWND, Option<ID2D1Bitmap1>)],
    ) -> Result<()> {
        let gfx = &self.graphics;
        if self.floating {
            return self.paint_strip(target, rows, photos);
        }
        let scale = self.scale;
        let width = target.width as f32;
        let height = target.height as f32;
        let font = w!("Segoe UI Variable Display");
        let hovered = self.pointer.and_then(|at| self.hit(at));
        gfx.paint_overlay(target, || {
            let text = gfx.brush(ink(0.87, 0.91, 0.98))?;
            let blank = gfx.brush(ink(0.21, 0.24, 0.30))?;
            let normal = gfx.brush(ink(0.12, 0.16, 0.22))?;
            let selected = gfx.brush(ink(0.16, 0.24, 0.34))?;
            let viewport = rectangle(0., 0., width, height);
            unsafe {
                gfx.d2d.Clear(Some(&ink(0.08, 0.11, 0.16)));
                gfx.d2d
                    .PushAxisAlignedClip(&viewport, D2D1_ANTIALIAS_MODE_ALIASED);
            }
            let drawn = (|| -> Result<()> {
                if rows.is_empty() {
                    gfx.text(
                        "将应用窗口合并为组后，可在这里切换。",
                        font,
                        13. * scale,
                        viewport,
                        &text,
                    )?;
                }
                for (id, chosen, active, y, cards) in rows {
                    let y = *y * scale;
                    unsafe {
                        gfx.d2d.FillRectangle(
                            &rectangle(2., y + 1., width - 2., y + (ROW - 2.) * scale),
                            if *chosen { &selected } else { &normal },
                        );
                    }
                    let caption = format!("第 {id} 组{}", if *active { " · 已展开" } else { "" });
                    gfx.text(
                        &caption,
                        font,
                        12. * scale,
                        rectangle(0., y + 3. * scale, width, y + 25. * scale),
                        &text,
                    )?;
                    for card in cards {
                        let r = &card.rect;
                        let frame = rectangle(
                            r.left * scale,
                            r.top * scale,
                            r.right * scale,
                            r.bottom * scale,
                        );
                        let bitmap = photos.iter().find_map(|(hwnd, bitmap)| {
                            (Some(*hwnd) == card.pick.window)
                                .then_some(bitmap.as_ref())
                                .flatten()
                        });
                        unsafe {
                            gfx.d2d.FillRectangle(&frame, &blank);
                        }
                        if let Some(bitmap) = bitmap {
                            let image = card_size(&frame, bitmap);
                            let matrix = perspective(&frame, card.tilt);
                            unsafe {
                                gfx.d2d.DrawBitmap(
                                    bitmap,
                                    Some(&image),
                                    if hovered == Some(card.pick) { 1. } else { 0.94 },
                                    D2D1_INTERPOLATION_MODE_LINEAR,
                                    None,
                                    Some(&matrix),
                                );
                            }
                        } else {
                            gfx.text("窗口预览暂不可用", font, 10. * scale, frame, &text)?;
                        }
                    }
                }
                Ok(())
            })();
            unsafe {
                gfx.d2d.PopAxisAlignedClip();
            }
            drawn
        })
    }

    pub fn verify(&mut self, first: u32, second: u32, windows: [HWND; 4]) -> Result<()> {
        use windows::Win32::Graphics::{
            Direct2D::{
                Common::{D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT},
                D2D1_BITMAP_PROPERTIES1,
            },
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        };
        let initial: Vec<_> = self.rows().map(|(group, _)| group.id).collect();
        if initial != [first, second] || self.pictures.len() != 4 {
            return Err("The Stage rail did not lay out the real two fixture groups".into());
        }
        let first_window = self.groups[0].members[0].0;
        let second_window = self.groups[1].members[0].0;
        if !windows[..2].contains(&first_window) || !windows[2..].contains(&second_window) {
            return Err("Stage associated a card with the wrong source window".into());
        }
        let pack =
            |x: i32, y: i32| LPARAM(((y as u16 as usize) << 16 | x as u16 as usize) as isize);
        let first_card = pack(52, 60);
        self.input(WM_LBUTTONDOWN, first_card);
        if self.input(WM_LBUTTONUP, first_card)
            != Some(Pick {
                group: first,
                window: Some(first_window),
            })
        {
            return Err("Stage first group did not resolve its actual window card".into());
        }
        let now = self.last;
        self.input(WM_MOUSEMOVE, pack(51, self.height() as i32 - 1));
        let period = self.frame(now + Duration::from_millis(30))?;
        let eased = self.scroll.top;
        self.input(WM_MOUSELEAVE, LPARAM(0));
        self.frame(now + Duration::from_millis(60))?;
        if period != 16 || eased <= 0. || self.scroll.top != eased {
            return Err("Stage edge scrolling did not move and stop when the pointer left".into());
        }
        self.input(
            WM_MOUSEWHEEL,
            LPARAM((-120i32 as u16 as usize as isize) << 16),
        );
        for step in 3..32 {
            self.frame(now + Duration::from_millis(step * 16))?;
        }
        let y = (ROW - self.scroll.top + 63.).round() as i32;
        let later = pack(52, y);
        self.input(WM_LBUTTONDOWN, later);
        if self.input(WM_LBUTTONUP, later)
            != Some(Pick {
                group: second,
                window: Some(second_window),
            })
        {
            return Err("Stage did not resolve the newer card after real wheel scrolling".into());
        }
        let target = self.target.as_ref().ok_or("Stage card frame disappeared")?;
        let base = [37_u8, 95, 228, 255].repeat(16 * 14);
        let bitmap = unsafe {
            self.graphics.d2d.CreateBitmap(
                D2D_SIZE_U {
                    width: 16,
                    height: 14,
                },
                Some(base.as_ptr().cast()),
                16 * 4,
                &D2D1_BITMAP_PROPERTIES1 {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.,
                    dpiY: 96.,
                    ..Default::default()
                },
            )?
        };
        let rows: Vec<_> = self
            .rows()
            .map(|(group, y)| {
                (
                    group.id,
                    group.selected,
                    group.active,
                    y,
                    self.cards(group, y),
                )
            })
            .collect();
        self.paint(target, &rows, &[(second_window, Some(bitmap))])?;
        let staging = self.graphics.capture_buffer(target)?;
        let mut pixels = Vec::new();
        self.graphics.read_pixels(target, &staging, &mut pixels)?;
        let at = (y as usize * target.width as usize + 52) * 4;
        if !pixels
            .get(at..at + 4)
            .is_some_and(|bgra| bgra[2] > 180 && u16::from(bgra[2]) > u16::from(bgra[1]) * 2)
        {
            return Err(
                "The Direct2D perspective card did not render the supplied test image".into(),
            );
        }
        self.hide();
        if !self.pictures.is_empty() || self.target.is_some() || self.surface.is_some() {
            return Err("Stage preview sessions survived the closing of their visible rail".into());
        }
        println!(
            "Stage preview · native rail showed two real group IDs · card hits followed wheel/edge scrolling · Direct2D rendered the perspective sample · closing released previews"
        );
        Ok(())
    }
}

impl Drop for Rail {
    fn drop(&mut self) {
        self.pictures.clear();
        if unsafe { IsWindow(Some(self.window)).as_bool() } {
            unsafe {
                let _ = DestroyWindow(self.window);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rails_scroll_at_dip_speed_stop_on_leave_and_clamp_at_both_edges() {
        let mut scroll = Scroll::default();
        scroll.edge_at(170. - 1., 170.);
        scroll.advance(0.05, 200., false);
        assert!(scroll.top > 13. && scroll.top < 14.);
        scroll.edge = 0.;
        let stopped = scroll.top;
        scroll.advance(0.2, 200., false);
        assert_eq!(scroll.top, stopped);
        scroll.move_target(84., 200.);
        scroll.advance(0.016, 200., false);
        assert!(scroll.top > stopped && scroll.top < scroll.target);
        scroll.move_target(1000., 200.);
        scroll.advance(0.016, 200., true);
        assert_eq!(scroll.top, 200.);
        scroll.edge_at(0., 170.);
        for _ in 0..20 {
            scroll.advance(0.05, 200., false);
        }
        assert_eq!(scroll.top, 0.);
    }

    #[test]
    fn perspective_changes_the_two_edges_and_preserves_the_card_center() {
        let rect = rectangle(30., 54., 130., 134.);
        let m = perspective(&rect, 0.19);
        let y = |x: f32, y: f32| (x * m.M12 + y * m.M22 + m.M42) / (x * m.M14 + m.M44);
        assert!((y(80., 94.) - 94.).abs() < 0.001);
        assert!(y(30., 134.) - y(30., 54.) > y(130., 134.) - y(130., 54.));
        let card = Card {
            pick: Pick {
                group: 3,
                window: None,
            },
            rect,
            tilt: 0.19,
        };
        assert!(card.hit(80., 94.));
        assert!(!card.hit(143., 145.));
    }
}
