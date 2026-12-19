use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Edge {
    Bottom,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Rect {
    pub fn width(self) -> f64 {
        self.right - self.left
    }

    pub fn height(self) -> f64 {
        self.bottom - self.top
    }

    pub fn contains(self, x: f64, y: f64) -> bool {
        (self.left..self.right).contains(&x) && (self.top..self.bottom).contains(&y)
    }
}

#[derive(Clone, Debug)]
pub struct Slot {
    pub icon: Rect,
    pub hit: Rect,
}

#[derive(Default)]
pub struct Visibility {
    covered_since: Option<Instant>,
    edge_since: Option<Instant>,
    revealed_until: Option<Instant>,
}

impl Visibility {
    pub fn tick(
        &mut self,
        enabled: bool,
        covered: bool,
        at_edge: bool,
        inside: bool,
        now: Instant,
    ) -> bool {
        if !enabled {
            *self = Self::default();
            return false;
        }
        if at_edge {
            let since = *self.edge_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= Duration::from_millis(180) {
                self.revealed_until = Some(now + Duration::from_millis(900));
            }
        } else {
            self.edge_since = None;
        }
        if inside {
            self.revealed_until = Some(now + Duration::from_millis(900));
        }
        if !covered {
            self.covered_since = None;
            return true;
        }
        let since = *self.covered_since.get_or_insert(now);
        now.saturating_duration_since(since) < Duration::from_millis(350)
            || self.revealed_until.is_some_and(|until| until > now)
    }
}

pub struct Layout {
    pub edge: Edge,
    pub work: Rect,
    pub window: Rect,
    pub scale: f64,
    pub span: f64,
    pub cell: f64,
    base: f64,
    centers: Vec<f64>,
    running_divider: Option<usize>,
    trash_divider: Option<usize>,
}

impl Layout {
    #[allow(dead_code)] // Used by the legacy Dock geometry comparison.
    pub fn new(
        work: Rect,
        edge: Edge,
        dpi: u32,
        margin_px: u32,
        icon_dip: u32,
        pinned: &[bool],
        trash_last: bool,
    ) -> Option<Self> {
        Self::measure(
            work, edge, dpi, margin_px, icon_dip, pinned, trash_last, false,
        )
    }

    pub fn for_desktop(
        work: Rect,
        edge: Edge,
        dpi: u32,
        margin_px: u32,
        icon_dip: u32,
        pinned: &[bool],
    ) -> Option<Self> {
        Self::measure(
            work,
            edge,
            dpi,
            margin_px,
            icon_dip,
            pinned,
            true,
            edge != Edge::Bottom,
        )
    }

    fn measure(
        work: Rect,
        edge: Edge,
        dpi: u32,
        margin_px: u32,
        icon_dip: u32,
        pinned: &[bool],
        trash_last: bool,
        compact: bool,
    ) -> Option<Self> {
        let scale = f64::from(dpi.max(1)) / 96.;
        let rail = ((work.height() - 240.) / 680.)
            .min((work.width() - 48.) / 852.)
            .clamp(0.5, 1.25);
        let pad = ((16. + 92. * rail) / scale).ceil();
        let axis = if edge == Edge::Bottom {
            work.width()
        } else {
            work.height()
        };
        let cross = if edge == Edge::Bottom {
            work.height()
        } else {
            work.width()
        };
        let available = axis / scale - 2. * pad;
        let span = if compact {
            available.min(52. + 72. * pinned.len() as f64)
        } else {
            available
        };
        let band = 104. * scale;
        if pinned.is_empty() || span <= 52. || cross < band {
            return None;
        }
        let margin = f64::from(margin_px).min(cross - band);
        let p = (axis - span * scale) * 0.5;
        let window = match edge {
            Edge::Bottom => Rect {
                left: work.left + p,
                top: work.bottom - margin - band,
                right: work.right - p,
                bottom: work.bottom - margin,
            },
            Edge::Left => Rect {
                left: work.left + margin,
                top: work.top + p,
                right: work.left + margin + band,
                bottom: work.bottom - p,
            },
            Edge::Right => Rect {
                left: work.right - margin - band,
                top: work.top + p,
                right: work.right - margin,
                bottom: work.bottom - p,
            },
        };
        let running_divider = pinned
            .windows(2)
            .position(|pair| pair[0] && !pair[1])
            .map(|index| index + 1);
        let trash_divider =
            (pinned.len() > 1 && trash_last && running_divider != Some(pinned.len() - 1))
                .then_some(pinned.len() - 1);
        let dividers =
            usize::from(running_divider.is_some()) + usize::from(trash_divider.is_some());
        let cell = (span - 52.) / pinned.len() as f64;
        let base = f64::from(icon_dip).min(cell - 10.).max(16.);
        let mut center = 26. - dividers as f64 * 10. + cell / 2.;
        let centers = (0..pinned.len())
            .map(|i| {
                if running_divider == Some(i) || trash_divider == Some(i) {
                    center += 20.;
                }
                let position = center;
                center += cell;
                position
            })
            .collect();
        Some(Self {
            edge,
            work,
            window,
            scale,
            span,
            cell,
            base,
            centers,
            running_divider,
            trash_divider,
        })
    }

    fn project(&self, a: f64, near: f64, b: f64, far: f64) -> Rect {
        let [a, near, b, far] = [a, near, b, far].map(|x| x * self.scale);
        let w = self.window;
        match self.edge {
            Edge::Bottom => Rect {
                left: w.left + a,
                top: w.top + near,
                right: w.left + b,
                bottom: w.top + far,
            },
            Edge::Left => Rect {
                left: w.right - far,
                top: w.top + a,
                right: w.right - near,
                bottom: w.top + b,
            },
            Edge::Right => Rect {
                left: w.left + near,
                top: w.top + a,
                right: w.left + far,
                bottom: w.top + b,
            },
        }
    }

    fn axis_at(&self, x: f64, y: f64) -> f64 {
        (match self.edge {
            Edge::Bottom => x - self.window.left,
            _ => y - self.window.top,
        }) / self.scale
    }

    pub fn plate(&self) -> Rect {
        // The original optical card begins 16 physical pixels inside the skin window.
        self.project(0., 16. / self.scale, self.span, 104.)
    }

    pub fn dividers<'a>(&'a self, slots: &'a [Slot]) -> impl Iterator<Item = Rect> + 'a {
        let center = |slot: &Slot| {
            self.axis_at(
                (slot.icon.left + slot.icon.right) * 0.5,
                (slot.icon.top + slot.icon.bottom) * 0.5,
            )
        };
        [self.running_divider, self.trash_divider]
            .into_iter()
            .flatten()
            .filter_map(move |at| {
                let boundary = (center(slots.get(at - 1)?) + center(slots.get(at)?)) / 2.;
                Some(self.project(boundary - 0.5, 41., boundary + 0.5, 92.))
            })
    }

    pub fn running_mark(&self, icon: Rect, active: bool) -> Rect {
        let center = self.axis_at(
            (icon.left + icon.right) * 0.5,
            (icon.top + icon.bottom) * 0.5,
        );
        let radius = if active { 5. } else { 1.7 };
        self.project(center - radius, 91., center + radius, 94.)
    }

    pub fn slots(&self, pointer: Option<(f64, f64)>, wave: f64) -> Vec<Slot> {
        let count = self.centers.len();
        let coordinate = pointer.map(|(x, y)| self.axis_at(x, y));
        let progress = coordinate.map(|position| {
            let above = self.centers.partition_point(|center| *center < position);
            if above == 0 || above == count {
                return above.saturating_sub(1) as f64;
            }
            let lower = self.centers[above - 1];
            (above - 1) as f64 + (position - lower) / (self.centers[above] - lower)
        });
        let growth = (self.base * 0.85)
            .min(82. - self.base)
            .min(((self.span - 52. - self.base * count as f64) / (count as f64).min(2.5)).max(0.));
        let sizes: Vec<_> = self
            .centers
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let distance = progress.map_or(1., |slot| ((i as f64 - slot) / 2.5).abs().min(1.));
                self.base + growth * (1. + (distance * std::f64::consts::PI).cos()) * 0.5 * wave
            })
            .collect();
        let reserved = 20.
            * (usize::from(self.running_divider.is_some())
                + usize::from(self.trash_divider.is_some())) as f64;
        let total = sizes.iter().sum::<f64>();
        let gaps = count.saturating_sub(1) as f64;
        let gap = (self.cell - self.base)
            .max(0.)
            .min(((self.span - 52. - total - reserved) / gaps.max(1.)).max(0.));
        let mut x = (self.span - total - gaps * gap - reserved) * 0.5;
        let centers: Vec<_> = self
            .centers
            .iter()
            .zip(&sizes)
            .enumerate()
            .map(|(i, (base, size))| {
                if self.running_divider == Some(i) || self.trash_divider == Some(i) {
                    x += 20.;
                }
                let draw_x = base + (x + size.round() * 0.5 - base) * wave;
                x += size.round() + gap;
                draw_x
            })
            .collect();
        centers
            .iter()
            .zip(&sizes)
            .enumerate()
            .map(|(i, (center, size))| {
                let pixels = size.round();
                let left = (center - pixels * 0.5).floor();
                let hit_left = if i == 0 {
                    0.
                } else {
                    (centers[i - 1] + center) * 0.5
                };
                let hit_right = if i + 1 == count {
                    self.span
                } else {
                    (centers[i + 1] + center) * 0.5
                };
                Slot {
                    icon: self.project(left, 84. - pixels, left + pixels, 84.),
                    hit: self.project(hit_left, 0., hit_right, 96.),
                }
            })
            .collect()
    }

    pub fn icon_motion(&self, icon: Rect, pressed: bool, lift_dip: f64) -> Rect {
        let inset = if pressed { icon.width() * 0.04 } else { 0. };
        let mut result = Rect {
            left: icon.left + inset,
            top: icon.top + inset,
            right: icon.right - inset,
            bottom: icon.bottom - inset,
        };
        let lift = lift_dip * self.scale;
        match self.edge {
            Edge::Bottom => {
                let offset = lift.min(result.top - self.window.top).max(0.);
                result.top -= offset;
                result.bottom -= offset;
            }
            Edge::Left => {
                let offset = lift.min(self.window.right - result.right).max(0.);
                result.left += offset;
                result.right += offset;
            }
            Edge::Right => {
                let offset = lift.min(result.left - self.window.left).max(0.);
                result.left -= offset;
                result.right -= offset;
            }
        }
        result
    }

    pub fn popup(&self, icon: Rect, width: f64, height: f64) -> Rect {
        let width = width.min(self.work.width());
        let height = height.min(self.work.height());
        let spacing = 12. * self.scale;
        let center_x = (icon.left + icon.right) * 0.5;
        let center_y = (icon.top + icon.bottom) * 0.5;
        let (x, y) = match self.edge {
            Edge::Bottom => (center_x - width * 0.5, self.window.top - spacing - height),
            Edge::Left => (self.window.right + spacing, center_y - height * 0.5),
            Edge::Right => (self.window.left - spacing - width, center_y - height * 0.5),
        };
        let left = x.clamp(self.work.left, self.work.right - width);
        let top = y.clamp(self.work.top, self.work.bottom - height);
        Rect {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    pub fn reveal_zone(&self) -> Rect {
        let thickness = 3. * self.scale;
        let w = self.window;
        let work = self.work;
        match self.edge {
            Edge::Bottom => Rect {
                left: w.left,
                top: work.bottom - thickness,
                right: w.right,
                bottom: work.bottom,
            },
            Edge::Left => Rect {
                left: work.left,
                top: w.top,
                right: work.left + thickness,
                bottom: w.bottom,
            },
            Edge::Right => Rect {
                left: work.right - thickness,
                top: w.top,
                right: work.right,
                bottom: w.bottom,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foreground_occlusion_and_edge_dwell_keep_the_legacy_delays() {
        let start = Instant::now();
        let now = |ms| start + Duration::from_millis(ms);
        let mut view = Visibility::default();
        assert!(view.tick(true, true, false, false, now(0)));
        assert!(view.tick(true, true, false, false, now(349)));
        assert!(!view.tick(true, true, false, false, now(350)));
        assert!(!view.tick(true, true, true, false, now(400)));
        assert!(!view.tick(true, true, true, false, now(579)));
        assert!(view.tick(true, true, true, false, now(580)));
        assert!(view.tick(true, true, false, true, now(700)));
        assert!(!view.tick(true, true, false, false, now(1600)));
        assert!(view.tick(true, false, false, false, now(1700)));
        assert!(!view.tick(false, false, true, true, now(1750)));
    }

    #[test]
    fn orientation_and_dpi_share_the_icon_and_hit_geometry() {
        let work = Rect {
            left: -2560.,
            top: -440.,
            right: 0.,
            bottom: 1000.,
        };
        for edge in [Edge::Bottom, Edge::Left, Edge::Right] {
            let dock =
                Layout::new(work, edge, 144, 18, 48, &[true, true, false, false], true).unwrap();
            assert!(dock.window.contains(dock.plate().left, dock.plate().top));
            let slots = dock.slots(None, 0.);
            let center = |r: Rect| ((r.left + r.right) * 0.5, (r.top + r.bottom) * 0.5);
            for slot in &slots {
                let (x, y) = center(slot.icon);
                assert!(slot.hit.contains(x, y));
                assert_eq!(slot.icon.width(), 72.);
            }
            let enlarged = dock.slots(Some(center(slots[1].icon)), 1.);
            assert!(enlarged[1].icon.width() > slots[1].icon.width());
            let popup = dock.popup(slots[0].icon, 220., 96.);
            let reveal = dock.reveal_zone();
            assert!(work.contains(popup.left, popup.top));
            match edge {
                Edge::Bottom => {
                    assert!(popup.bottom < dock.window.top);
                    assert_eq!(reveal.bottom, work.bottom);
                }
                Edge::Left => {
                    assert!(popup.left > dock.window.right);
                    assert_eq!(reveal.left, work.left);
                }
                Edge::Right => {
                    assert!(popup.right < dock.window.left);
                    assert_eq!(reveal.right, work.right);
                }
            }
        }
    }
}
