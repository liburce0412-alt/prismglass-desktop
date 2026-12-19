use std::{
    fs, io,
    io::{Read, Write},
    path::Path,
    time::SystemTime,
};

use serde::{Deserialize, Serialize};

use crate::model::valid_title;

const NOTE_LIMIT: usize = 32_768;
const NOTE_BYTES: u64 = 128 * 1024;

#[derive(Clone, Default, Eq, PartialEq)]
pub(crate) struct Note {
    pub(crate) text: String,
    modified: Option<SystemTime>,
}

impl Note {
    pub(crate) fn read(path: &Path) -> io::Result<Self> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        let modified = file.metadata()?.modified()?;
        let mut contents = Vec::new();
        file.take(NOTE_BYTES + 1).read_to_end(&mut contents)?;
        if contents.len() as u64 > NOTE_BYTES {
            return Err(io::Error::other("随手记超过 128 KiB"));
        }
        if fs::metadata(path)?.modified()? != modified {
            return Err(io::Error::other("随手记已变化，请重新载入"));
        }
        let utf8 = contents.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&contents);
        let text = String::from_utf8(utf8.to_vec()).map_err(io::Error::other)?;
        Ok(Self {
            text,
            modified: Some(modified),
        })
    }

    pub(crate) fn save(&mut self, path: &Path, value: &str) -> io::Result<()> {
        if value.encode_utf16().count() > NOTE_LIMIT {
            return Err(io::Error::other("随手记最多 32768 字符"));
        }
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("随手记目录不可用"))?;
        let mut draft = tempfile::NamedTempFile::new_in(parent)?;
        draft.write_all(value.as_bytes())?;
        draft.as_file().sync_all()?;
        if &Self::read(path)? != self {
            return Err(io::Error::other("随手记已从其他入口更新，当前草稿已保留"));
        }
        draft.persist(path).map_err(|e| e.error)?;
        *self = Self::read(path)?;
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct Link {
    pub(crate) title: String,
    pub(crate) url: String,
}

impl Link {
    pub(crate) fn from_fields(title: &str, url: &str) -> io::Result<Self> {
        let link = Self { title: title.trim().into(), url: url.trim().into() };
        if !link.valid() || link.title.encode_utf16().count() > 60 {
            return Err(io::Error::other("名称最多 60 字，且只接受 HTTP 或 HTTPS 网页地址"));
        }
        Ok(link)
    }

    pub(crate) fn valid(&self) -> bool {
        let Some((scheme, rest)) = self.url.split_once("://") else {
            return false;
        };
        let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
        valid_title(&self.title)
            && (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
            && !host.is_empty()
            && !host.contains(['@', '\\'])
            && self.url.encode_utf16().count() <= 2048
            && !self
                .url
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
    }
}

pub(crate) const PLANTS: [&str; 6] = ["蕨叶", "多肉", "细竹", "兰草", "红枫", "松柏"];
pub(crate) const DECORS: [&str; 3] = ["溪石", "苔丘", "白砂"];
pub(crate) const PLANT_COSTS: [u32; 6] = [0, 0, 0, 2, 3, 4];
pub(crate) const DECOR_COSTS: [u32; 3] = [0, 2, 3];
pub(crate) const STAGES: [&str; 4] = ["萌芽", "展叶", "繁茂", "成株"];

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Plant {
    pub(crate) label: String,
    pub(crate) waterings: u32,
    pub(crate) decor: usize,
}

impl Plant {
    pub(crate) fn stage(&self) -> usize {
        [3, 8, 16]
            .into_iter()
            .filter(|threshold| self.waterings >= *threshold)
            .count()
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Garden {
    pub(crate) active: usize,
    pub(crate) drops: u32,
    pub(crate) seeds: u32,
    pub(crate) plants: [Plant; 6],
    pub(crate) unlocked: [bool; 6],
    pub(crate) decor_unlocked: [bool; 3],
    pub(crate) log: Vec<String>,
    credited: u32,
    seed_progress: u32,
    care: u32,
    claimed: [bool; 6],
}

impl Default for Garden {
    fn default() -> Self {
        Self {
            active: 0,
            drops: 0,
            seeds: 0,
            plants: Default::default(),
            unlocked: [true, true, true, false, false, false],
            decor_unlocked: [true, false, false],
            credited: 0,
            seed_progress: 0,
            care: 0,
            claimed: [false; 6],
            log: Vec::new(),
        }
    }
}

impl Garden {
    pub(crate) fn valid(&self) -> bool {
        self.unlocked.get(self.active) == Some(&true)
            && self.seed_progress < 3
            && self.log.len() <= 60
            && self.log.iter().all(|entry| valid_title(entry))
            && self.plants.iter().all(|plant| {
                self.decor_unlocked.get(plant.decor) == Some(&true)
                    && plant.label.encode_utf16().count() <= 12
                    && !plant.label.chars().any(char::is_control)
            })
    }

    pub(crate) fn credit(&mut self, completed: u32) -> bool {
        let earned = completed.saturating_sub(self.credited);
        if earned == 0 {
            return false;
        }
        self.credited = completed;
        self.drops = self.drops.saturating_add(earned);
        let groups = u64::from(self.seed_progress) + u64::from(earned);
        self.seed_progress = (groups % 3) as u32;
        self.seeds = self.seeds.saturating_add((groups / 3) as u32);
        self.record(format!("完成 {earned} 轮专注，获得 {earned} 滴水"));
        true
    }

    pub(crate) fn water(&mut self) -> io::Result<()> {
        if self.drops == 0 {
            return Err(io::Error::other("完成一轮专注后会获得一滴水"));
        }
        self.drops -= 1;
        self.care = self.care.saturating_add(1);
        let plant = &mut self.plants[self.active];
        let before = plant.stage();
        plant.waterings = plant.waterings.saturating_add(1);
        let after = plant.stage();
        let action = if before != after {
            format!(" · 长至{}", STAGES[after])
        } else {
            String::new()
        };
        self.record(format!("照料 {}{action}", PLANTS[self.active]));
        Ok(())
    }

    pub(crate) fn select(&mut self, chosen: usize) -> io::Result<()> {
        let Some(&cost) = PLANT_COSTS.get(chosen) else {
            return Err(io::Error::other("请选择植物"));
        };
        if !self.unlocked[chosen] {
            self.spend(cost)?;
            self.unlocked[chosen] = true;
            self.record(format!("解锁 {}", PLANTS[chosen]));
        }
        self.active = chosen;
        Ok(())
    }

    pub(crate) fn decorate(&mut self, chosen: usize) -> io::Result<()> {
        let Some(&cost) = DECOR_COSTS.get(chosen) else {
            return Err(io::Error::other("请选择瓶景"));
        };
        if !self.decor_unlocked[chosen] {
            self.spend(cost)?;
            self.decor_unlocked[chosen] = true;
            self.record(format!("解锁 {} 瓶景", DECORS[chosen]));
        }
        self.plants[self.active].decor = chosen;
        Ok(())
    }

    pub(crate) fn rename(&mut self, value: &str) -> io::Result<()> {
        if value.encode_utf16().count() > 12 || value.chars().any(char::is_control) {
            return Err(io::Error::other("名称最多 12 字符"));
        }
        self.plants[self.active].label = value.trim().to_owned();
        Ok(())
    }

    pub(crate) fn achievements(&self) -> [(&str, bool, bool); 6] {
        let mature = self
            .plants
            .iter()
            .filter(|value| value.stage() == 3)
            .count();
        let states = [
            ("第一次照料", self.care >= 1),
            ("细水长流", self.care >= 12),
            ("枝叶长成", mature >= 1),
            ("窗边小森林", mature >= 3),
            ("留一段专注", self.credited >= 10),
            ("植物收藏家", self.unlocked.iter().all(|value| *value)),
        ];
        std::array::from_fn(|i| (states[i].0, states[i].1, self.claimed[i]))
    }

    pub(crate) fn claim(&mut self, chosen: usize) -> io::Result<()> {
        let Some((title, true, false)) = self.achievements().get(chosen).copied() else {
            return Err(io::Error::other("这项成就暂时无法领取"));
        };
        let title = title.to_owned();
        self.claimed[chosen] = true;
        self.seeds = self.seeds.saturating_add(1);
        self.record(format!("完成{title}，领到 1 颗种子"));
        Ok(())
    }

    fn spend(&mut self, cost: u32) -> io::Result<()> {
        self.seeds = self
            .seeds
            .checked_sub(cost)
            .ok_or_else(|| io::Error::other("种子还不足"))?;
        Ok(())
    }

    fn record(&mut self, value: String) {
        if self.log.len() >= 60 {
            self.log.remove(0);
        }
        self.log.push(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_conflict_preserves_external_update_and_the_draft_is_retryable() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("随手记.txt");
        let mut base = Note::read(&path).unwrap();
        base.save(&path, "第一版").unwrap();
        fs::write(&path, "外部编辑").unwrap();
        let draft = "窗口里保留的草稿";
        assert!(base.save(&path, draft).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "外部编辑");
        let mut current = Note::read(&path).unwrap();
        current.save(&path, draft).unwrap();
        assert_eq!(current.text, draft);
    }

    #[test]
    fn terrarium_awards_earned_rounds_once_and_preserves_all_bottles() {
        let mut garden = Garden::default();
        assert!(garden.water().is_err());
        assert!(garden.credit(12));
        assert!(!garden.credit(12));
        assert_eq!((garden.drops, garden.seeds), (12, 4));
        for _ in 0..3 {
            garden.water().unwrap();
        }
        assert_eq!(garden.plants[0].stage(), 1);
        garden.select(3).unwrap();
        garden.decorate(1).unwrap();
        assert_eq!(garden.seeds, 0);
        assert!(garden.select(5).is_err());
        garden.claim(0).unwrap();
        assert!(garden.claim(0).is_err());
        garden.rename("山里的兰").unwrap();
        let state: Garden = serde_json::from_slice(&serde_json::to_vec(&garden).unwrap()).unwrap();
        assert!(state.valid());
        assert_eq!(state.plants[0].waterings, 3);
        assert_eq!(state.plants[3].label, "山里的兰");
    }
}
