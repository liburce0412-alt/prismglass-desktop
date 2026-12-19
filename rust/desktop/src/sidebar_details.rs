use super::*;
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT_CENTER;

impl Rail {
    pub(super) fn details(
        &self,
        gfx: &Graphics,
        theme: Theme,
        p: Rect,
        i: usize,
        data: &SidebarData,
        description: &str,
    ) -> Result<()> {
        let s = self.scale;
        let w = p.width() / s;
        let at = |x: f64, y: f64, width: f64, height: f64| {
            bounds(area(p.left + x * s, p.top + y * s, width * s, height * s))
        };
        let (fg, dim) = lettering(theme);
        let ink = gfx.brush(color(fg, 1.))?;
        let soft = gfx.brush(color(dim, 0.95))?;
        let rule = gfx.brush(color(fg, 0.16))?;
        let scene = gfx.brush(color([1.; 3], 1.))?;
        let label = |text: &str, size: f64, x: f64, y: f64, width: f64, height: f64, dim: bool| {
            gfx.aligned_text(
                text,
                w!("Microsoft YaHei UI"),
                (size * s) as f32,
                at(x, y, width, height),
                if dim { &soft } else { &ink },
                DWRITE_TEXT_ALIGNMENT_LEADING,
            )
        };
        let center = |text: &str, size: f64, y: f64, height: f64, dim: bool| {
            let font = if size >= 35. {
                w!("Segoe UI Light")
            } else {
                w!("Microsoft YaHei UI")
            };
            gfx.aligned_text(
                text,
                font,
                (size * s) as f32,
                at(22., y, w - 44., height),
                if !self.right && i == 1 && y < 360. {
                    &scene
                } else if dim {
                    &soft
                } else {
                    &ink
                },
                DWRITE_TEXT_ALIGNMENT_CENTER,
            )
        };
        let name = match (self.right, i) {
            (false, 0) => "当前网络",
            (false, BATTERY) => "电池状态",
            (true, 0) => "Codex 额度",
            _ => self.items()[i].title,
        };
        label(name, 18., 20., 14., w - 84., 32., false)?;
        gfx.text(
            "×",
            w!("Segoe UI Light"),
            (20. * s) as f32,
            bounds(self.close_button(p)),
            &soft,
        )?;
        match (self.right, i) {
            (true, 0) => {
                label(
                    "Codex 账户额度 · 显示剩余比例",
                    12.,
                    22.,
                    78.,
                    w - 44.,
                    22.,
                    true,
                )?;
                center(&data.quota, 65., 105., 82., false)?;
                center("本周剩余", 13., 183., 24., true)?;
                unsafe {
                    gfx.d2d.FillRectangle(&at(22., 224., w - 44., 1.), &rule);
                }
                let lines: Vec<_> = description
                    .split(['\n', '·'])
                    .map(str::trim)
                    .filter(|part| !part.is_empty())
                    .collect();
                for (index, line) in lines.iter().take(5).enumerate() {
                    label(
                        line,
                        13.,
                        22.,
                        236. + index as f64 * 30.,
                        w - 44.,
                        26.,
                        index > 0,
                    )?;
                }
                label(
                    "读取失败时显示上次记录。",
                    12.,
                    22.,
                    467.,
                    w - 44.,
                    26.,
                    true,
                )?;
            }
            (true, 2..=5) => self.forms.paint(gfx, p, s, i, data, theme)?,
            (true, 6) => {
                center(
                    "支持小数、负数、括号与四则运算 · 回车计算",
                    11.,
                    548.,
                    29.,
                    true,
                )?;
            }
            (true, MANAGE) => {
                label("侧栏卡片", 15., 22., 207., w - 44., 26., false)?;
                for (side, title) in ["左侧栏", "右侧栏"].iter().enumerate() {
                    let names = if side == 0 { LEFT } else { RIGHT };
                    let entries = data.cards.sides[side]
                        .iter()
                        .filter(|&&id| side == 0 || id != MANAGE)
                        .map(|&id| names[id].title)
                        .collect::<Vec<_>>();
                    let list = if entries.is_empty() {
                        "全部隐藏".into()
                    } else {
                        entries.join(" · ")
                    };
                    label(
                        &format!("{title}    {}", crate::island::compact(&list, 27)),
                        12.,
                        22.,
                        239. + side as f64 * 34.,
                        w - 44.,
                        28.,
                        true,
                    )?;
                }
                label(
                    "右侧至少保留一个入口，管理始终可达。",
                    11.,
                    22.,
                    534.,
                    w - 44.,
                    26.,
                    true,
                )?;
            }
            (false, 0) => {
                center(&data.network, 24., 102., 45., false)?;
                center("连接状态", 12., 147., 24., true)?;
                for (j, value) in data.network_details.iter().enumerate() {
                    label(value, 13., 22., 201. + j as f64 * 38., w - 44., 32., j != 0)?;
                }
            }
            (false, BATTERY) => {
                center(
                    data.charge.trim_start_matches("电量 "),
                    52.,
                    101.,
                    75.,
                    false,
                )?;
                center(&data.battery, 13., 186., 27., true)?;
                center("电量记录会随使用逐步积累。", 12., 271., 27., true)?;
            }
            (false, 1) => {
                let tile = data.weather_tile.as_ref();
                let degrees =
                    |value: Option<f64>| value.map_or_else(|| "—".into(), |v| format!("{v:.0}°"));
                center(
                    tile.map_or("天气位置未提供", |w| &w.city),
                    17.,
                    96.,
                    33.,
                    false,
                )?;
                center(
                    &degrees(tile.and_then(|w| w.temperature)),
                    64.,
                    123.,
                    92.,
                    false,
                )?;
                center(
                    tile.filter(|w| w.ready)
                        .map_or("天气暂不可用", |w| &w.condition),
                    17.,
                    217.,
                    29.,
                    false,
                )?;
                center(
                    &format!(
                        "最高 {}     最低 {}",
                        degrees(tile.and_then(|w| w.high)),
                        degrees(tile.and_then(|w| w.low))
                    ),
                    13.,
                    254.,
                    24.,
                    false,
                )?;
                if let Some(humidity) = tile.and_then(|w| w.humidity) {
                    center(&format!("相对湿度 {humidity:.0}%"), 12., 285., 22., true)?;
                }
                center(
                    tile.map_or("等待有效数据", |w| w.status),
                    11.,
                    317.,
                    24.,
                    true,
                )?;
                center(
                    tile.map_or("请在天气设置中检查位置与网络。", |w| {
                        &w.source
                    }),
                    12.,
                    369.,
                    33.,
                    true,
                )?;
            }
            (false, 2) => {
                center("♫", 38., 80., 54., false)?;
                center(
                    &crate::island::compact(&data.music, 21),
                    16.,
                    143.,
                    32.,
                    false,
                )?;
                center(
                    if data.music.is_empty() {
                        "等待播放"
                    } else {
                        &data.music_status
                    },
                    12.,
                    180.,
                    23.,
                    true,
                )?;
            }
            (false, 3) => {
                let focus = data.focus_state();
                center(&data.focus, 58., 95., 88., false)?;
                center(
                    &focus.map_or_else(|| "专注组件尚未就绪".into(), island::FocusState::state),
                    14.,
                    188.,
                    27.,
                    true,
                )?;
                let progress = focus.map_or(0., island::FocusState::progress) as f64;
                unsafe {
                    gfx.d2d.FillRectangle(&at(40., 237., w - 80., 3.), &rule);
                    gfx.d2d
                        .FillRectangle(&at(40., 237., progress * (w - 80.), 3.), &ink);
                }
                if let Some(state) = focus.filter(|f| f.completed > 0) {
                    center(
                        &format!("累计 {} 轮专注", state.completed),
                        12.,
                        455.,
                        24.,
                        true,
                    )?;
                }
            }
            (false, 5) => {
                for (n, (title, value)) in [("CPU", data.cpu), ("内存", data.ram)]
                    .into_iter()
                    .enumerate()
                {
                    let y = 94. + 65. * n as f64;
                    let value_text = value.map_or_else(|| "—".into(), |v| format!("{v}%"));
                    label(
                        &format!("{title}     {value_text}"),
                        15.,
                        22.,
                        y,
                        w - 44.,
                        26.,
                        false,
                    )?;
                    unsafe {
                        gfx.d2d.FillRectangle(&at(22., y + 34., w - 44., 4.), &rule);
                        gfx.d2d.FillRectangle(
                            &at(
                                22.,
                                y + 34.,
                                (w - 44.) * f64::from(value.unwrap_or(0)) / 100.,
                                4.,
                            ),
                            &ink,
                        );
                    }
                }
                label(description, 11., 22., 204., w - 44., 26., true)?;
            }
            (false, 6) => {
                label("显示设置", 14., 22., 85., w - 44., 22., false)?;
                label("亮度、截图与剪贴板工具", 12., 22., 111., w - 44., 22., true)?;
            }
            (false, 7) => {
                let (plant, stage, decor) = data
                    .personal
                    .as_ref()
                    .map_or((0, 0, 0), |p| (p.plant, p.growth, p.decor));
                center("生态瓶", 15., 72., 24., false)?;
                gfx.draw_garden(
                    theme,
                    plant,
                    stage,
                    decor,
                    at((w - 184.) / 2., 101., 184., 218.),
                )?;
                center(description, 12., 324., 30., true)?;
                if let Some((7, message)) = &self.forms.notice {
                    center(message, 12., 477., 32., true)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}
