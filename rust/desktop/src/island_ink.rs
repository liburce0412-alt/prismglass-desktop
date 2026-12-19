//! Direct2D ink for the workbench and the collapsed/expanded island.
//! The panel model owns both hit-testing and the logical-pixel layout.

use super::*;

impl Graphics {
    pub(crate) fn position_grip(&self, cx: f32, cy: f32, scale: f32, theme: Theme) -> Result<()> {
        let ink = self.brush(if theme == Theme::Sky {
            color(0.12, 0.25, 0.41, 0.58)
        } else {
            color(1., 1., 1., 0.58)
        })?;
        for col in -1..=1 {
            for row in [-1., 1.] {
                unsafe {
                    self.d2d.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 {
                                X: cx + col as f32 * 3.6 * scale,
                                Y: cy + row * 1.65 * scale,
                            },
                            radiusX: scale,
                            radiusY: scale,
                        },
                        &ink,
                    );
                }
            }
        }
        Ok(())
    }

    fn controls(&self) -> &rail_icons::Icons {
        self.controls.get_or_init(|| rail_icons::Icons::new(self))
    }

    pub fn draw_island_panel(
        &self,
        target: &Target,
        glass: &GlassFrame<'_>,
        _time: &str,
        visual: &Visual,
        pulse: u8,
        panel: &Panel,
        date: &str,
        disk: &str,
        hovered: Option<BarAction>,
        pressed: Option<BarAction>,
    ) -> Result<()> {
        let bounds = relative(panel.region, [0.; 2]);
        let scale = crate::island::panel_zoom(glass.dpi_scale);
        self.draw_top_optics(target, glass, bounds, panel.mode, panel.moving)?;
        let sky = glass.theme == Theme::Sky;
        self.controls().set_light(sky);
        self.paint_panel_ink(target, glass.theme, scale, || {
            let offset = if panel.mode == PanelMode::Bar {
                34.
            } else {
                40.
            };
            self.position_grip(
                bounds[0] + bounds[2] * 0.5,
                bounds[1] + offset * scale,
                scale,
                glass.theme,
            )?;
            if panel.mode == PanelMode::Bar {
                let layout = status_bar::Layout::for_panel(panel, f64::from(scale));
                let center_date = (panel.center_clock || !layout.has_calendar()).then_some(date);
                let ink = self.brush(if sky {
                    color(0.086, 0.173, 0.286, 1.)
                } else {
                    color(1., 1., 1., 1.)
                })?;
                for button in layout.buttons {
                    let action = button.action;
                    let region = physical(button.bounds);
                    if action == BarAction::Collapse {
                        let show_dot = panel.region.width() > 900.;
                        self.island_header_ink(
                            scale,
                            center_date,
                            visual,
                            pulse,
                            relative(button.bounds, [0.; 2]),
                            glass.theme,
                            show_dot,
                        )?;
                        continue;
                    }
                    let down = pressed == Some(action);
                    if down || hovered == Some(action) {
                        self.command_face(region, 16. * scale, if down { 0.22 } else { 0.14 })?;
                    }
                    let center = [
                        (region.left + region.right) * 0.5,
                        (region.top + region.bottom) * 0.5,
                    ];
                    match action {
                        BarAction::Workbench => {
                            let copy = button.bounds.width() > 75. * f64::from(scale);
                            let cx = if copy {
                                region.left + 7. + 9. * scale
                            } else {
                                center[0]
                            };
                            if !self
                                .controls()
                                .control("welcome", [cx, center[1]], 18. * scale)
                            {
                                self.text(
                                    "◈",
                                    w!("Segoe UI Symbol"),
                                    17. * scale,
                                    rect(
                                        cx - scale * 12.,
                                        region.top,
                                        cx + scale * 12.,
                                        region.bottom,
                                    ),
                                    &ink,
                                )?;
                            }
                            if copy {
                                self.aligned_text(
                                    "应用中心",
                                    w!("Microsoft YaHei UI"),
                                    14. * scale,
                                    D2D_RECT_F {
                                        left: cx + 9. * scale + 7.,
                                        ..region
                                    },
                                    &ink,
                                    DWRITE_TEXT_ALIGNMENT_LEADING,
                                )?;
                            }
                        }
                        BarAction::Calendar if !panel.center_clock => {
                            self.text(date, w!("Microsoft YaHei UI"), 12. * scale, region, &ink)?;
                        }
                        BarAction::Disk => {
                            self.text(disk, w!("Microsoft YaHei UI"), 12. * scale, region, &ink)?;
                        }
                        _ => {
                            if !action.icon(panel.paused).is_some_and(|name| {
                                self.controls().control(name, center, 18. * scale)
                            }) {
                                let glyph = if action == BarAction::Motion && panel.paused {
                                    "\u{e768}"
                                } else {
                                    action.glyph()
                                };
                                self.text(
                                    glyph,
                                    w!("Segoe MDL2 Assets"),
                                    14. * scale,
                                    region,
                                    &ink,
                                )?;
                            }
                        }
                    }
                }
                return Ok(());
            }
            let mut header = bounds;
            header[3] = header[3].min(48. * scale);
            self.top_bar_ink(scale, date, visual, pulse, header, glass.theme, true)?;
            if let Some(progress) = panel.progress.filter(|_| visual.notice.is_none()) {
                let x = header[0] + header[2] * 0.14;
                let y = header[1] + header[3];
                let width = header[2] * 0.72;
                let track = self.brush(color(0.39, 0.50, 0.62, 0.13))?;
                let bar = self.brush(if glass.theme == Theme::Sky {
                    color(0.26, 0.55, 0.40, 1.)
                } else {
                    color(0.62, 0.85, 0.71, 1.)
                })?;
                unsafe {
                    self.d2d
                        .FillRectangle(&rect(x, y - 3. * scale, x + width, y), &track);
                    self.d2d
                        .FillRectangle(&rect(x, y - 3. * scale, x + width * progress, y), &bar);
                }
            }
            self.island_details(panel, bounds, scale, sky)
        })
    }

    fn command_face(&self, extent: D2D_RECT_F, radius: f32, alpha: f32) -> Result<()> {
        let face = self.brush(color(1., 1., 1., alpha))?;
        unsafe {
            self.d2d.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: extent,
                    radiusX: radius,
                    radiusY: radius,
                },
                &face,
            );
        }
        Ok(())
    }

    fn island_details(
        &self,
        panel: &Panel,
        [x, y, w, h]: [f32; 4],
        scale: f32,
        sky: bool,
    ) -> Result<()> {
        use PanelRowRole::*;
        if panel.rows.is_empty() {
            return Ok(());
        }
        let sx = (w / crate::island::PANEL_WIDTH as f32).min(scale);
        let edge = x + (w - crate::island::PANEL_WIDTH as f32 * sx) * 0.5;
        let line = self.brush(color(0.39, 0.50, 0.62, 0.21))?;
        unsafe {
            if h > 93. * scale {
                self.d2d.FillRectangle(
                    &rect(
                        edge + sx * 302.,
                        y + scale * 93.,
                        edge + sx * 302. + 1.,
                        y + h.min(scale * 201.),
                    ),
                    &line,
                );
            }
            if h > 211. * scale {
                self.d2d.FillRectangle(
                    &rect(
                        edge + sx * 38.,
                        y + scale * 211.,
                        edge + sx * 502.,
                        y + scale * 211. + 1.,
                    ),
                    &line,
                );
            }
        }
        for (index, row) in panel.rows.iter().enumerate() {
            let extent = physical(row.bounds);
            let down = panel.pressed == Some(index);
            let hot = panel.hovered == Some(index);
            let transport = matches!(row.role, Transport(_));
            let opacity = match row.role {
                Transport("pause" | "play") => 0.21,
                Transport(_) | Control => 0.125,
                Secondary | Chevron => 0.095,
                _ => 0.,
            };
            if down || hot || opacity != 0. {
                self.command_face(
                    extent,
                    if transport { 15. } else { 12. } * scale,
                    if down {
                        0.26
                    } else if hot {
                        0.20
                    } else {
                        opacity
                    },
                )?;
            }
            if let Transport(symbol) = row.role {
                let center = [
                    (extent.left + extent.right) * 0.5,
                    (extent.top + extent.bottom) * 0.5,
                ];
                if self
                    .controls()
                    .control_with_state(symbol, center, 18. * sx, row.enabled)
                {
                    continue;
                }
            }
            let (size, alignment, alpha) = match row.role {
                Track => (17., DWRITE_TEXT_ALIGNMENT_LEADING, 1.),
                Clock => (29., DWRITE_TEXT_ALIGNMENT_LEADING, 1.),
                Caption => (12., DWRITE_TEXT_ALIGNMENT_LEADING, 0.85),
                Status => (12., DWRITE_TEXT_ALIGNMENT_LEADING, 0.65),
                Notice | Weather => (12., DWRITE_TEXT_ALIGNMENT_LEADING, 1.),
                Detail => (11., DWRITE_TEXT_ALIGNMENT_TRAILING, 0.85),
                Control | Transport(_) => (13., DWRITE_TEXT_ALIGNMENT_CENTER, 1.),
                Secondary => (12., DWRITE_TEXT_ALIGNMENT_CENTER, 1.),
                Chevron => (20., DWRITE_TEXT_ALIGNMENT_CENTER, 1.),
            };
            let alpha = if !row.enabled && opacity != 0. {
                0.4
            } else {
                alpha
            };
            let ink = self.brush(if sky {
                color(0.086, 0.173, 0.286, alpha)
            } else {
                color(1., 1., 1., alpha)
            })?;
            let font = if row.role == Clock {
                w!("Segoe UI Light")
            } else {
                w!("Microsoft YaHei UI")
            };
            self.aligned_text(&row.label, font, size * sx, extent, &ink, alignment)?;
        }
        Ok(())
    }

    pub(super) fn top_bar_ink(
        &self,
        scale: f32,
        date: &str,
        visual: &Visual,
        pulse: u8,
        bounds: [f32; 4],
        theme: Theme,
        show_dot: bool,
    ) -> Result<()> {
        self.island_header_ink(scale, Some(date), visual, pulse, bounds, theme, show_dot)
    }

    fn island_header_ink(
        &self,
        scale: f32,
        center_date: Option<&str>,
        visual: &Visual,
        pulse: u8,
        [x, y, width, height]: [f32; 4],
        theme: Theme,
        show_dot: bool,
    ) -> Result<()> {
        if width < scale || height < scale {
            return Ok(());
        }
        let (summary, detail) = status_bar::center_caption(visual, center_date, width / scale);
        let sky = theme == Theme::Sky;
        let dot = self.brush(match (visual.accent, sky) {
            (Accent::Attention, true) => color(0.78, 0.46, 0.19, 1.),
            (Accent::Attention, false) => color(1., 0.75, 0.46, 1.),
            (Accent::Music, true) => color(0.55, 0.43, 0.65, 1.),
            (Accent::Music, false) => color(0.84, 0.73, 0.94, 1.),
            (Accent::Notice, true) => color(0.26, 0.55, 0.40, 1.),
            (Accent::Notice, false) => color(0.62, 0.85, 0.71, 1.),
            (_, true) => color(0.38, 0.53, 0.62, 1.),
            (_, false) => color(0.69, 0.83, 0.91, 1.),
        })?;
        let text = self.brush(if sky {
            color(0.086, 0.173, 0.286, 1.)
        } else {
            color(1., 1., 1., 1.)
        })?;
        let meta = self.brush(if sky {
            color(0.15, 0.26, 0.40, 0.96)
        } else {
            color(1., 1., 1., 0.85)
        })?;
        let leading = if show_dot { 20. * scale } else { 0. };
        let remaining = (width - leading - 8. * scale).max(1.);
        let detail_width = if detail.is_empty() {
            0.
        } else {
            (detail
                .chars()
                .map(|ch| if ch.is_ascii() { 7 } else { 12 })
                .sum::<u32>() as f32
                + 12.)
                * scale
        };
        let caption = if center_date.is_some() && detail.is_empty() {
            summary.to_owned()
        } else {
            crate::island::compact(
                summary,
                ((remaining - detail_width).clamp(11. * scale, 180. * scale) / (11. * scale))
                    as usize,
            )
        };
        let mut line: Vec<u16> = caption.encode_utf16().collect();
        let split = line.len();
        if !detail.is_empty() {
            line.extend("   ".encode_utf16());
            line.extend(detail.encode_utf16());
        }
        unsafe {
            let format = self.write.CreateTextFormat(
                w!("Microsoft YaHei UI"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                13. * scale,
                w!("zh-CN"),
            )?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let layout = self
                .write
                .CreateTextLayout(&line, &format, remaining, height)?;
            if split < line.len() {
                let tail = DWRITE_TEXT_RANGE {
                    startPosition: split as u32,
                    length: (line.len() - split) as u32,
                };
                layout.SetDrawingEffect(&meta, tail)?;
                layout.SetFontSize(12. * scale, tail)?;
                layout.SetFontWeight(DWRITE_FONT_WEIGHT_NORMAL, tail)?;
            }
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            let start = x + (width - metrics.width.min(remaining) - leading) * 0.5;
            if show_dot {
                let radius = (4. + f32::from(pulse) * 0.19) * scale;
                self.d2d.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            X: start + 4. * scale,
                            Y: y + height * 0.5,
                        },
                        radiusX: radius,
                        radiusY: radius,
                    },
                    &dot,
                );
            }
            self.d2d.DrawTextLayout(
                Vector2 {
                    X: start + leading,
                    Y: y,
                },
                &layout,
                &text,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
        Ok(())
    }
}
