use super::*;
use windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT;

pub(super) fn application_icon(gfx: &Graphics, hwnd: HWND) -> Option<ID2D1Bitmap1> {
    unsafe {
        let factory = crate::graphics::imaging_factory().ok()?;
        let mut icon = 0_usize;
        let _ = SendMessageTimeoutW(
            hwnd,
            WM_GETICON,
            WPARAM(ICON_SMALL2 as usize),
            LPARAM(0),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            20,
            Some(&mut icon),
        );
        if icon == 0 {
            icon = GetClassLongPtrW(hwnd, GCLP_HICON);
        }
        if icon == 0 {
            return None;
        }
        let copy = CopyIcon(HICON(icon as _)).ok()?;
        crate::graphics::bitmap_for_icon(&gfx.d2d, &factory, copy)
    }
}

impl Rail {
    pub(super) fn update_hover(&mut self, seconds: f32) -> bool {
        if !self.floating {
            return false;
        }
        let hovered = self
            .pointer
            .and_then(|at| self.hit(at))
            .map(|pick| pick.group);
        let step = if self.reduced {
            1.
        } else {
            1. - (-18. * seconds.min(0.05)).exp()
        };
        let mut moved = false;
        for item in &self.groups {
            let goal = f32::from(hovered == Some(item.id));
            let value = self.hover.entry(item.id).or_default();
            let old = *value;
            *value += (goal - old) * step;
            if (goal - *value).abs() < 0.001 {
                *value = goal;
            }
            moved |= old != *value;
        }
        moved
    }

    // Use the 220×112 viewport, 32° perspective and 7 DIP member offsets
    // in StageStrip.Pose, with positions measured in strip-local DIPs.
    pub(super) fn strip_cards(&self, group: &Group, y: f32) -> Vec<Card> {
        let hover = self.hover.get(&group.id).copied().unwrap_or(0.);
        let tilt = (32. - 22. * hover).to_radians();
        let k = 220. / (800. * 16_f32.to_radians().tan());
        group
            .members
            .iter()
            .take(3)
            .enumerate()
            .map(|(index, &(window, _))| {
                let ratio = crate::stage::placement(window).map_or(1.6, |placement| {
                    let normal = placement.rcNormalPosition;
                    (normal.right - normal.left).max(1) as f32
                        / (normal.bottom - normal.top).max(1) as f32
                });
                let shift = index as f32 * 7.;
                let perspective = k * 400. / (400. + shift * (tilt.sin() + tilt.cos()));
                let cx = 121. + (shift * (tilt.cos() - tilt.sin()) + 12. * hover) * perspective;
                let cy = y + 56. - shift * perspective;
                let half = (94. * ratio).min(182.) * perspective * 0.5;
                Card {
                    pick: Pick {
                        group: group.id,
                        window: Some(window),
                    },
                    rect: rectangle(cx - half, cy - half / ratio, cx + half, cy + half / ratio),
                    tilt,
                }
            })
            .collect()
    }

    pub(super) fn paint_strip(
        &self,
        target: &Target,
        rows: &[(u32, bool, bool, f32, Vec<Card>)],
        photos: &[(HWND, Option<ID2D1Bitmap1>)],
    ) -> Result<()> {
        let gfx = &self.graphics;
        let s = self.scale;
        let width = target.width as f32;
        let height = target.height as f32;
        let font = w!("Microsoft YaHei UI");
        let px = |left, top, right, bottom| rectangle(left * s, top * s, right * s, bottom * s);
        let round = |rect, radius| D2D1_ROUNDED_RECT {
            rect,
            radiusX: radius * s,
            radiusY: radius * s,
        };
        let translucent = |r, g, b, a| gfx.brush(D2D1_COLOR_F { r, g, b, a });
        gfx.paint_overlay(target, || {
            unsafe {
                gfx.d2d.Clear(None);
            }
            let grip = translucent(0.78, 0.86, 1., 0.12)?;
            let white = translucent(1., 1., 1., 0.72)?;
            let highlight = translucent(0.48, 0.75, 1., 0.17)?;
            let blank = translucent(0.24, 0.29, 0.36, 0.95)?;
            let shadow = translucent(0.05, 0.09, 0.12, 0.28)?;
            let grip_box = px(67., 0., 175., 24.);
            unsafe {
                gfx.d2d.FillRoundedRectangle(&round(grip_box, 12.), &grip);
            }
            gfx.text("⠿  拖动区域", font, 11. * s, grip_box, &white)?;
            unsafe {
                gfx.d2d.PushAxisAlignedClip(
                    &rectangle(0., s * 24., width, height),
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
            }
            let result = (|| -> Result<()> {
                for (id, _, active, y, cards) in rows {
                    let at = *y;
                    let drag = self.dragging.filter(|(source, _, _)| source == id);
                    let target = self.destination == Some(*id);
                    let opacity = if drag.is_some() {
                        0.25
                    } else if *active {
                        0.48
                    } else {
                        1.
                    };
                    if target {
                        unsafe {
                            gfx.d2d
                                .FillRectangle(&px(5., at, 237., at + ROW), &highlight);
                        }
                    }
                    let Some(window) = cards.first().and_then(|card| card.pick.window) else {
                        continue;
                    };
                    let mut title = [0u16; 256];
                    let count = unsafe { GetWindowTextW(window, &mut title) }.max(0) as usize;
                    let title = String::from_utf16_lossy(&title[..count]);
                    let count = self
                        .groups
                        .iter()
                        .find(|g| g.id == *id)
                        .map_or(0, |g| g.members.len());
                    let mut label = crate::island::compact(&title, if count > 1 { 12 } else { 15 });
                    if target {
                        label = format!("松开合并 · {label}");
                    } else if count > 1 {
                        label.push_str(&format!("  ·  {count}"));
                    }
                    let mut ready = false;
                    for card in cards.iter().rev() {
                        let r = card.rect;
                        let frame = px(r.left, r.top, r.right, r.bottom);
                        let bitmap = photos.iter().find_map(|(hwnd, bitmap)| {
                            (Some(*hwnd) == card.pick.window)
                                .then_some(bitmap.as_ref())
                                .flatten()
                        });
                        if let Some(bitmap) = bitmap {
                            ready = true;
                            let image = card_size(&frame, bitmap);
                            let matrix = perspective(&frame, card.tilt);
                            unsafe {
                                gfx.d2d.DrawBitmap(
                                    bitmap,
                                    Some(&image),
                                    opacity,
                                    D2D1_INTERPOLATION_MODE_LINEAR,
                                    None,
                                    Some(&matrix),
                                );
                                if let Some((_, dx, dy)) = drag {
                                    let shifted = rectangle(
                                        image.left + dx,
                                        image.top + dy,
                                        image.right + dx,
                                        image.bottom + dy,
                                    );
                                    gfx.d2d.DrawBitmap(
                                        bitmap,
                                        Some(&shifted),
                                        0.94,
                                        D2D1_INTERPOLATION_MODE_LINEAR,
                                        None,
                                        Some(&perspective(&shifted, card.tilt)),
                                    );
                                }
                            }
                        } else {
                            unsafe {
                                gfx.d2d.FillRoundedRectangle(&round(frame, 6.), &blank);
                            }
                        }
                    }
                    if !ready {
                        let text = if crate::stage::Thumbnail::protected(window) {
                            "此窗口不提供预览"
                        } else {
                            "窗口预览暂不可用"
                        };
                        gfx.text(
                            text,
                            font,
                            11. * s,
                            px(48., at + 38., 194., at + 70.),
                            &white,
                        )?;
                    }
                    if let Some(icon) = self
                        .pictures
                        .iter()
                        .find(|p| p.source == window)
                        .and_then(|p| p.icon.as_ref())
                    {
                        unsafe {
                            gfx.d2d.DrawBitmap(
                                icon,
                                Some(&px(35., at + 84., 59., at + 108.)),
                                opacity,
                                D2D1_INTERPOLATION_MODE_LINEAR,
                                None,
                                None,
                            );
                        }
                    }
                    let hover = self.hover.get(id).copied().unwrap_or_default();
                    let ink = translucent(1., 1., 1., opacity * (0.78 + 0.22 * hover))?;
                    gfx.text(
                        &label,
                        font,
                        12. * s,
                        px(25., at + 113., 217., at + 133.),
                        &shadow,
                    )?;
                    gfx.text(
                        &label,
                        font,
                        12. * s,
                        px(25., at + 111., 217., at + 131.),
                        &ink,
                    )?;
                }
                Ok(())
            })();
            unsafe {
                gfx.d2d.PopAxisAlignedClip();
            }
            result
        })
    }
}
