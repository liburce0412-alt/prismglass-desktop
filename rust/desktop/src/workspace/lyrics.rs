use super::*;

impl Workspace {
    pub(super) fn publish_lyrics(&self, host: &Host<'_>, index: usize) -> Result<()> {
        let settings = &host.island.lyric_settings;
        let status = if !settings.enabled {
            "已关闭 Dock 歌词"
        } else if let Some(line) = host.island.current_lyric(Instant::now()) {
            if line.gap {
                "正在播放前奏或间奏"
            } else {
                "同步歌词已就绪"
            }
        } else if settings.online {
            "等待带进度的播放曲目"
        } else {
            "可导入当前曲目的 LRC，或开启在线匹配"
        };
        self.browser.send(json!({"type":"widgets","lyrics":{
            "enabled":settings.enabled,"online":settings.online,"holdGaps":settings.hold_gaps,
            "offsetMs":settings.offset_ms,"appearance":settings.style(),"status":status,
            "palette":host.screens[index].lyric_palette.borrow_mut().snapshot(&host.island)
        }}))
    }

    pub(super) fn lyric_action(
        &mut self,
        host: &mut Host<'_>,
        index: usize,
        action: &str,
    ) -> Result<()> {
        if action == "lyrics-online" {
            host.settings_owner = Some(self.browser.hwnd);
            let result = host.command(index, crate::lyrics::ONLINE);
            host.settings_owner = None;
            result?;
        } else {
            let mut settings = host.island.lyric_settings.clone();
            match action {
                "lyrics-toggle" => settings.enabled = !settings.enabled,
                "lyrics-gaps" => settings.hold_gaps = !settings.hold_gaps,
                "lyrics-earlier" => settings.offset_ms = (settings.offset_ms + 200).min(5000),
                "lyrics-later" => settings.offset_ms = (settings.offset_ms - 200).max(-5000),
                "lyrics-reset" => settings.offset_ms = 0,
                "lyrics-style-reset" => {
                    settings.appearance = Value::Null;
                    settings.preset = 0;
                }
                other => settings.set_style(
                    other
                        .strip_prefix("lyrics-style:")
                        .ok_or("无法识别歌词操作")?,
                )?,
            }
            host.island.lyrics_settings(&host.data_root, settings)?;
        }
        host.timer.schedule(host.owner.0, 1)?;
        self.publish_lyrics(host, index)
    }
}
