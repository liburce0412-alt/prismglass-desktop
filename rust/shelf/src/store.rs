use std::{
    fs::{self, File},
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::Image;

const MAX_CARDS: usize = 24;
const MANIFEST_LIMIT: u64 = 65_536;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Card {
    file: String,
    x: f64,
    width: u32,
    height: u32,
    checksum: u32,
}

impl Card {
    pub fn file(&self) -> &str {
        &self.file
    }
    pub fn position(&self) -> f64 {
        self.x
    }
    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

#[derive(Debug)]
pub enum Discarded {
    Recycled,
    AlreadyMissing,
    Preserved { path: PathBuf, error: io::Error },
}

pub struct Shelf {
    root: PathBuf,
    images: PathBuf,
    cards: Vec<Card>,
    _owner: File,
}

impl Shelf {
    pub fn open(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root.join("images"))?;
        let root = root.canonicalize()?;
        let images = root.join("images");
        if images.canonicalize()? != images {
            return Err(io::Error::other("截图目录必须位于本应用数据目录"));
        }
        let owner = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join("shelf.lock"))?;
        owner.try_lock().map_err(io::Error::other)?;
        let cards = match File::open(root.join("shelf.json")) {
            Ok(file) => {
                let mut bytes = Vec::new();
                file.take(MANIFEST_LIMIT + 1).read_to_end(&mut bytes)?;
                if bytes.len() as u64 > MANIFEST_LIMIT {
                    return Err(io::Error::other("晾绳布局文件过大"));
                }
                let cards: Vec<Card> = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
                if cards.len() > MAX_CARDS || cards.iter().any(|card| !valid_card(card)) {
                    return Err(io::Error::other("晾绳布局文件无效，原文件已保留"));
                }
                cards
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => vec![],
            Err(error) => return Err(error),
        };
        let mut shelf = Self {
            root,
            images,
            cards,
            _owner: owner,
        };
        shelf.prune_missing()?;
        Ok(shelf)
    }

    pub fn cards(&self) -> &[Card] {
        &self.cards
    }

    pub fn path(&self, index: usize) -> Option<PathBuf> {
        Some(self.images.join(self.cards.get(index)?.file()))
    }

    pub fn save(&mut self, image: &Image) -> io::Result<usize> {
        if self.images.canonicalize()? != self.images {
            return Err(io::Error::other("截图目录已移动"));
        }
        let (width, height) = image.dimensions();
        let checksum = crc32fast::hash(image.rgba());
        for (index, card) in self.cards.iter().enumerate() {
            if card.dimensions() == (width, height) && card.checksum == checksum {
                let path = self.images.join(card.file());
                if Image::open_png(&path).is_ok_and(|existing| existing == *image) {
                    return Ok(index);
                }
            }
        }

        let mut output = tempfile::Builder::new()
            .prefix("capture-")
            .suffix(".png")
            .tempfile_in(&self.images)?;
        {
            let mut writer = BufWriter::new(output.as_file_mut());
            image.write_png(&mut writer)?;
            writer.flush()?;
        }
        output.as_file().sync_all()?;
        let file = output
            .path()
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| io::Error::other("无效的截图文件名"))?
            .to_owned();
        let (_, stored) = output.keep().map_err(|e| e.error)?;
        let mut cards = self.cards.clone();
        if cards.len() == MAX_CARDS {
            cards.remove(0);
        }
        let x = free_position(&cards);
        cards.push(Card {
            file,
            x,
            width,
            height,
            checksum,
        });
        if let Err(error) = self.replace(cards) {
            return Err(io::Error::other(format!(
                "照片已保存到 {}，上绳失败。{error}",
                stored.display()
            )));
        }
        Ok(self.cards.len() - 1)
    }

    pub fn move_to(&mut self, index: usize, x: f64) -> io::Result<()> {
        if !x.is_finite() || index >= self.cards.len() {
            return Err(io::Error::other("无效的卡片位置"));
        }
        let mut cards = self.cards.clone();
        cards[index].x = x.clamp(0.0, 1.0);
        self.replace(cards)
    }

    pub fn take_down(&mut self, index: usize) -> io::Result<PathBuf> {
        let path = self
            .path(index)
            .ok_or_else(|| io::Error::other("卡片已取下"))?;
        let mut cards = self.cards.clone();
        cards.remove(index);
        self.replace(cards)?;
        Ok(path)
    }

    pub fn clear(&mut self) -> io::Result<()> {
        self.replace(vec![])
    }

    pub fn discard(
        &mut self,
        index: usize,
        recycle: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<Discarded> {
        let path = self.take_down(index)?;
        let outcome = match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Discarded::AlreadyMissing,
            Ok(meta)
                if meta.is_file()
                    && self
                        .images
                        .canonicalize()
                        .is_ok_and(|dir| dir == self.images) =>
            {
                match recycle(&path) {
                    Ok(()) => Discarded::Recycled,
                    Err(error) => Discarded::Preserved { path, error },
                }
            }
            _ => Discarded::Preserved {
                path,
                error: io::Error::other("文件不可安全回收"),
            },
        };
        Ok(outcome)
    }

    pub fn prune_missing(&mut self) -> io::Result<bool> {
        let mut kept = Vec::new();
        for (index, card) in self.cards.iter().enumerate() {
            let path = self.path(index).expect("existing card");
            if !matches!(fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound)
            {
                kept.push(card.clone());
            }
        }
        if kept.len() == self.cards.len() {
            return Ok(false);
        }
        self.replace(kept)?;
        Ok(true)
    }

    fn replace(&mut self, cards: Vec<Card>) -> io::Result<()> {
        let mut output = tempfile::NamedTempFile::new_in(&self.root)?;
        serde_json::to_writer(&mut output, &cards).map_err(io::Error::other)?;
        output.as_file().sync_all()?;
        output
            .persist(self.root.join("shelf.json"))
            .map_err(|e| e.error)?;
        self.cards = cards;
        Ok(())
    }
}

fn valid_card(card: &Card) -> bool {
    (0.0..=1.0).contains(&card.x)
        && crate::image::byte_len(card.width, card.height).is_ok()
        && card
            .file
            .strip_prefix("capture-")
            .and_then(|name| name.strip_suffix(".png"))
            .is_some_and(|name| {
                (1..=20).contains(&name.len()) && name.bytes().all(|c| c.is_ascii_alphanumeric())
            })
}

fn free_position(cards: &[Card]) -> f64 {
    let mut used: Vec<_> = cards.iter().map(Card::position).collect();
    used.extend([0.0, 1.0]);
    used.sort_by(f64::total_cmp);
    let best = used
        .windows(2)
        .max_by(|left, right| (left[1] - left[0]).total_cmp(&(right[1] - right[0])))
        .expect("rope endpoints");
    (best[0] + best[1]) * 0.5
}

/// Area-weighted deflection with fixed endpoints and a load-dependent tension.
pub fn rope_height(x: f64, loads: impl Iterator<Item = (f64, f64)>) -> f64 {
    let mut pull = 0.0;
    let mut weight = 0.0;
    for (location, area) in loads {
        let mass = (area / 16_000.0).clamp(0.0, 1.0);
        weight += mass;
        pull += x.min(location) * (1.0 - x.max(location)) * mass;
    }
    (22.0 * x * (1.0 - x) + (136.0 * pull) / (1.0 + weight * 0.42)).clamp(0.0, 76.0)
}

pub fn swing_offset(amplitude: f64, elapsed: f64) -> f64 {
    amplitude * (-5.4 * elapsed).exp() * (15.0 * elapsed).sin()
}
