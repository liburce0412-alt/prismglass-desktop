use super::*;
use std::{fs, io::BufWriter, path::Path};

fn center(r: Rect) -> POINT {
    POINT {
        x: ((r.left + r.right) * 0.5).round() as i32,
        y: ((r.top + r.bottom) * 0.5).round() as i32,
    }
}

// Only the generated reference wallpaper and textures submitted by this host enter a saved review.
fn export(screen: &Screen, gfx: &Graphics, theme: Theme, path: &Path) -> Result<()> {
    let bounds = screen.display.bounds;
    let (width, height) = size(bounds);
    let base = gfx.target(width, height)?;
    gfx.paint_reference(&base, theme);
    let mut pixels = Vec::new();
    gfx.read_pixels(&base, &gfx.capture_buffer(&base)?, &mut pixels)?;
    let mut stack = Vec::new();
    if screen.dock_visible {
        stack.push(&screen.dock);
    }
    if screen.top_bar_visible {
        stack.push(&screen.top_bar);
    }
    for r in &screen.rails {
        if r.visible {
            stack.push(&r.layer);
        }
    }
    for layer in stack {
        let (lw, lh) = size(layer.bounds);
        let mut front = Vec::new();
        gfx.read_pixels(&layer.frame, &gfx.capture_buffer(&layer.frame)?, &mut front)?;
        for y in 0..lh as i32 {
            let by = y + layer.bounds.top - bounds.top;
            if !(0..height as i32).contains(&by) {
                continue;
            }
            for x in 0..lw as i32 {
                let bx = x + layer.bounds.left - bounds.left;
                if !(0..width as i32).contains(&bx) {
                    continue;
                }
                let top = ((y as u32 * lw + x as u32) * 4) as usize;
                let a = u32::from(front[top + 3]);
                if a == 0 {
                    continue;
                }
                let bottom = ((by as u32 * width + bx as u32) * 4) as usize;
                for c in 0..3 {
                    pixels[bottom + c] = (u32::from(front[top + c])
                        + (u32::from(pixels[bottom + c]) * (255 - a) + 127) / 255)
                        .min(255) as u8;
                }
            }
        }
    }
    for px in pixels.chunks_exact_mut(4) {
        px.swap(0, 2);
        px[3] = 255;
    }
    write_rgba(path, width, height, &pixels)
}

fn write_rgba(path: &Path, width: u32, height: u32, pixels: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().ok_or("缺少截图输出目录")?)?;
    let mut encoder = png::Encoder::new(BufWriter::new(fs::File::create(path)?), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder.write_header()?.write_image_data(pixels)?;
    Ok(())
}

impl Screen {
    fn review_frames(
        &self,
        gfx: &Graphics,
        theme: Theme,
        data: &SidebarData,
        dir: &Path,
        prefix: &str,
    ) -> Result<()> {
        let reference = gfx.target(1280, 720)?;
        gfx.paint_reference(&reference, theme);
        self.export_dock_proof(
            gfx,
            &reference,
            &dir.join(format!("{prefix}-reference.png")),
        )?;
        let mut model = Island::default();
        model.focus = data.focus_state();
        let now = Instant::now();
        let scale = island::panel_scale(self.dpi);
        let layer = &self.top_bar;
        let width = layer.frame.width;
        let height = layer.frame.height;
        let target = gfx.target(width, height)?;
        let mut motion = PanelMotion::new(now, f64::from(width) / scale);
        let glass = self.window_glass(layer.bounds, theme);
        let mut geometry = std::collections::BTreeMap::new();
        for (mode, label) in [
            (PanelMode::Bar, "bar"),
            (PanelMode::Pill, "pill"),
            (PanelMode::Expanded, "expanded"),
        ] {
            motion.set(mode);
            motion.tick(now, true);
            let (_, region) = motion.geometry(f64::from(width), f64::from(height), scale);
            geometry.insert(
                format!("top-{label}"),
                [
                    f64::from(layer.bounds.left - self.display.bounds.left) + region.left,
                    f64::from(layer.bounds.top - self.display.bounds.top) + region.top,
                    region.width(),
                    region.height(),
                ],
            );
            let panel = model.panel(mode, region, scale, now);
            gfx.draw_island_panel(
                &target,
                &glass,
                &self.view.clock,
                &model.visual(now),
                0,
                &panel,
                &status_bar::date(&self.view.clock),
                &self.disk_caption,
                None,
                None,
            )?;
            self.export_dock_proof(gfx, &target, &dir.join(format!("{prefix}-top-{label}.png")))?;
        }
        fs::write(
            dir.join(format!("{prefix}-top-geometry.json")),
            serde_json::to_vec_pretty(&geometry)?,
        )?;
        Ok(())
    }

    pub(in crate::host) fn export_dock_proof(
        &self,
        gfx: &Graphics,
        target: &Target,
        path: &Path,
    ) -> Result<()> {
        self.export_width(gfx, target, path, target.width)
    }

    fn export_width(&self, gfx: &Graphics, target: &Target, path: &Path, width: u32) -> Result<()> {
        let mut pixels = Vec::new();
        gfx.read_pixels(target, &gfx.capture_buffer(target)?, &mut pixels)?;
        let width = width.min(target.width);
        if width < target.width {
            let stride = 4 * target.width as usize;
            let cropped = 4 * width as usize;
            for row in 1..target.height as usize {
                pixels.copy_within(row * stride..row * stride + cropped, row * cropped);
            }
            pixels.truncate(cropped * target.height as usize);
        }
        for pixel in pixels.chunks_exact_mut(4) {
            let alpha = u32::from(pixel[3]);
            if alpha != 0 {
                for channel in &mut pixel[..3] {
                    *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
            pixel.swap(0, 2);
        }
        write_rgba(path, width, target.height, &pixels)
    }

    pub(in crate::host) fn verify_sidebars(
        &mut self,
        gfx: &Graphics,
        theme: Theme,
        data: &SidebarData,
        physical: bool,
        output: Option<&Path>,
    ) -> Result<()> {
        let actual = Instant::now();
        let mut t = actual;
        let work = to_rect(self.display.work);
        let outside = center(work);
        let states = [true; 4];
        self.side_frame(gfx, theme, states, None, outside, None, data, true, t)?;
        // This export is explicit. Normal host startup, timing and idle probes
        // must not acquire a readback buffer or encode extra review images.
        let capture = std::env::var_os("PRISMGLASS_SIDEBAR_CAPTURE_DIR")
            .map(std::path::PathBuf::from)
            .filter(|folder| folder.is_absolute());
        let glass_only =
            capture.is_some() && std::env::var_os("PRISMGLASS_SIDEBAR_GLASS_ONLY").is_some();
        let bounds = self.display.bounds;
        let label_theme = if theme == Theme::Sky { "Sky" } else { "Astro" };
        let prefix = format!(
            "{}-x{}-y{}-{}dpi",
            label_theme.to_ascii_lowercase(),
            bounds.left,
            bounds.top,
            self.dpi
        );
        let rectangle = |r: Rect| {
            [
                r.left - f64::from(bounds.left),
                r.top - f64::from(bounds.top),
                r.width(),
                r.height(),
            ]
        };
        let mut panels = std::collections::BTreeMap::new();
        if let Some(dir) = &capture {
            self.review_frames(gfx, theme, data, dir, &prefix)?;
        }
        let mut reviewed = 0;
        let mut hit_count = 0;
        for (i, item, command, label) in [
            (0, 7, 511, "left-garden"),
            (1, 0, 514, "right-quota"),
            (0, 0, WIFI, "left-network"),
            (0, BATTERY, POWER, "left-battery"),
            (0, 1, WEATHER_SETTINGS, "left-weather"),
            (0, 2, PREVIOUS, "left-music"),
            (0, 3, island::FOCUS_TOGGLE, "left-focus"),
            (0, 4, DESKTOP, "left-folders"),
            (0, 6, 4, "left-tools"),
            (0, 5, TASK_MANAGER, "left-performance"),
            (1, 2, SAVE_NOTE, "right-notes"),
            (1, 3, ADD_TASK, "right-tasks"),
            (1, 4, SAVE_DATE, "right-countdown"),
            (1, 5, ADD_LINK, "right-links"),
            (1, 6, crate::calculator::OPEN, "right-calculator"),
            (1, MANAGE, 507, "right-manage"),
        ] {
            if reviewed >= 2 && capture.is_none() {
                break;
            }
            let p = center(self.rails[i].slot(item));
            self.side_frame(gfx, theme, states, None, p, None, data, true, t)?;
            t += Duration::from_millis(220);
            self.side_frame(gfx, theme, states, None, p, None, data, true, t)?;
            let rail = &mut self.rails[i];
            let panel = rail.panel().ok_or("侧栏停留未展开")?;
            if rail.selected != Some(item) {
                return Err("侧栏选择与屏幕坐标不符".into());
            }
            let action = center(rail.link(panel, 0));
            rail.press(action);
            if rail.release(action) != Some(command) {
                return Err(format!("{label} 侧栏详情按钮未命中对应动作").into());
            }
            hit_count += 1;
            for (row, &(_, expected)) in rail.items()[item].links.iter().enumerate().skip(1) {
                let action = center(rail.link(panel, row));
                if !panel.contains(action.x.into(), action.y.into()) {
                    return Err(format!("{label} 第 {} 个按钮超出面板", row + 1).into());
                }
                rail.press(action);
                if rail.release(action) != Some(expected) {
                    return Err(format!("{label} 第 {} 个按钮的命令不符", row + 1).into());
                }
                hit_count += 1;
            }
            if i == 1 && matches!(item, 2..=5) {
                for field in 0..if matches!(item, 4 | 5) { 2 } else { 1 } {
                    let point = center(forms::input_box(panel, rail.scale, item, field));
                    rail.press(point);
                    if rail.release(point) != Some(FIRST + field) {
                        return Err(
                            format!("{label} 第 {} 个文本输入区域命中错误", field + 1).into()
                        );
                    }
                    hit_count += 1;
                }
            }
            let window = rail.layer.window.0;
            if physical {
                gfx.acknowledge(&rail.layer.surface)?;
                if unsafe { WindowFromPoint(p) } != window
                    || unsafe { WindowFromPoint(action) } != window
                {
                    return Err("实体内屏侧栏型号或详情的 Windows 命中不符".into());
                }
            }
            if let Some(dir) = &capture {
                let name = format!("{prefix}-{label}.png");
                // Test native hit targets at their own dimensions above, then
                // size the GPU backing to the actual hosted page being compared.
                let hosted = glass_only && web::name(rail.right, item, false).is_some();
                if glass_only && i == 0 {
                    self.rails[i].page_height = Some(rail.page_height_hint(item));
                }
                let rail = &self.rails[i];
                let panel = rail.panel().ok_or("侧栏内容尺寸无效")?;
                let mut record = serde_json::json!({
                    "layer": rectangle(to_rect(rail.layer.bounds)),
                    "rail": rectangle(rail.anchor), "panel": rectangle(panel),
                    "trigger": rectangle(rail.slot(item))
                });
                // Native fallback hit boxes are meaningless for a hosted page.
                // Its close button and individual controls are measured in WebView2.
                if !hosted {
                    record["close"] = serde_json::json!(rectangle(rail.close_button(panel)));
                    record["buttons"] = serde_json::json!(
                        (0..rail.items()[item].links.len())
                            .map(|row| rectangle(rail.link(panel, row))).collect::<Vec<_>>()
                    );
                }
                panels.insert(label, record);
                let width = if rail.right {
                    rail.layer.frame.width
                } else {
                    (panel.right - f64::from(rail.layer.bounds.left)).ceil() as u32
                };
                if hosted {
                    let mut glass = self.window_glass(rail.layer.bounds, theme);
                    glass.motion = rail.glass_motion.input;
                    rail.draw_surface(gfx, &glass, theme, data, "", true, false)?;
                }
                self.export_width(gfx, &rail.layer.frame, &dir.join(name), width)?;
                if glass_only && i == 0 && matches!(item, 0 | 7) {
                    let extra = if item == 0 {
                        &[("left-both", 552.)][..]
                    } else {
                        &[
                            ("life-garden", 640.),
                            ("life-gallery", 506.),
                            ("life-quote", 325.),
                        ][..]
                    };
                    for &(key, height) in extra {
                        self.rails[i].page_height = Some(height);
                        self.rails[i].both = item == 0;
                        let rail = &self.rails[i];
                        let panel = rail.panel().ok_or("侧栏子页面尚未展开")?;
                        panels.insert(key,serde_json::json!({"layer":rectangle(to_rect(rail.layer.bounds)),"rail":rectangle(rail.anchor),"panel":rectangle(panel)}));
                        let mut glass = self.window_glass(rail.layer.bounds, theme);
                        glass.motion = rail.glass_motion.input;
                        rail.draw_surface(gfx, &glass, theme, data, "", true, false)?;
                        self.export_width(
                            gfx,
                            &rail.layer.frame,
                            &dir.join(format!("{prefix}-{key}.png")),
                            (panel.right - f64::from(rail.layer.bounds.left)).ceil() as u32,
                        )?;
                    }
                    self.rails[i].both = false;
                }
                self.rails[i].page_height = None;
            }
            if let Some(dir) = output.filter(|_| reviewed < 2) {
                export(
                    self,
                    gfx,
                    theme,
                    &dir.join(format!(
                        "{}-{label}.png",
                        if theme == Theme::Sky { "sky" } else { "astro" }
                    )),
                )?;
            }
            t += Duration::from_millis(400);
            self.side_frame(gfx, theme, states, None, outside, None, data, true, t)?;
            if self.rails[i].panel().is_some() {
                return Err("侧栏退出后仍截获详情区域".into());
            }
            reviewed += 1;
        }
        if let Some(dir) = &capture {
            // Only public geometry, the generated scene, and non-identifying metrics
            // enter the installed renderer's offline fixture.
            let report = serde_json::json!({
                "prefix":prefix, "theme":label_theme, "dpi": self.dpi,
                "screen":[bounds.left,bounds.top,bounds.right - bounds.left,bounds.bottom - bounds.top],
                "top":rectangle(to_rect(self.top_bar.bounds)), "panels":panels,
                "cpu":data.cpu, "ram":data.ram, "disk":self.disk_caption,
                "power":data.charge.strip_prefix("电量 ").and_then(|v| v.trim_end_matches('%').parse::<u8>().ok()),
                "plugged":data.battery.contains("已接通电源")
            });
            fs::write(
                dir.join(format!("{prefix}-layout.json")),
                serde_json::to_vec_pretty(&report)?,
            )?;
        }
        println!(
            "Native sidebar review · {reviewed} panels · {hit_count} command and edit targets · {} DPI · physical={physical}",
            self.dpi
        );
        let rail = &mut self.rails[0];
        let slot = center(rail.slot(7));
        rail.press(slot);
        rail.release(slot);
        t += Duration::from_millis(500);
        self.side_frame(gfx, theme, states, None, outside, None, data, true, t)?;
        let rail = &mut self.rails[0];
        let open = rail.panel().ok_or("已固定的侧栏在离开时消失")?;
        let close = center(rail.close_button(open));
        rail.press(close);
        rail.release(close);
        self.side_frame(gfx, theme, states, None, outside, None, data, true, t)?;
        if self.rails[0].panel().is_some() {
            return Err("关闭按钮未释放侧栏详情区域".into());
        }
        let anchor = self.rails[0].anchor;
        self.side_frame(
            gfx,
            theme,
            states,
            Some(anchor),
            outside,
            None,
            data,
            true,
            t,
        )?;
        t += Duration::from_millis(370);
        self.side_frame(
            gfx,
            theme,
            states,
            Some(anchor),
            outside,
            None,
            data,
            true,
            t,
        )?;
        if self.rails[0].visible || !self.rails[1].visible {
            return Err("被遮挡的侧栏未独立隐藏".into());
        }
        let edge = POINT {
            x: work.left as i32 + 1,
            y: center(anchor).y,
        };
        self.side_frame(gfx, theme, states, Some(anchor), edge, None, data, true, t)?;
        t += Duration::from_millis(190);
        self.side_frame(gfx, theme, states, Some(anchor), edge, None, data, true, t)?;
        if !self.rails[0].visible {
            return Err("屏幕边缘未重新唤起被遮挡侧栏".into());
        }
        for r in &mut self.rails {
            r.last_over = actual;
            r.last_frame = actual;
            r.covered = None;
            r.until = None;
            r.edge = None;
        }
        println!(
            "Native sidebars · left garden and right quota · both commands mapped · collapse/pass-through · independent obstruction and edge reveal passed"
        );
        Ok(())
    }
}
