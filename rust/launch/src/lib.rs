use anyhow::{bail, ensure, Context, Result};
use ring::digest::{Context as Digest, SHA256};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

mod update_policy;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{launch, signal_ready};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Product {
    Desktop,
    Companion,
}

impl Product {
    pub fn id(self) -> &'static str {
        match self {
            Self::Desktop => "prismglass-desktop",
            Self::Companion => "prismglass-companion",
        }
    }
    fn files(self) -> &'static [&'static str] {
        match self {
            Self::Desktop => &["prismglass-desktop.exe", "LICENSE.txt", "THIRD-PARTY.txt"],
            Self::Companion => &[
                "prismglass-companion.exe",
                "LICENSE.txt",
                "THIRD-PARTY.txt",
                "media/ffmpeg.exe",
                "media/mediamtx.exe",
            ],
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Release {
    product: String,
    version: String,
    build: String,
}

fn version(value: &str) -> Result<[u32; 3]> {
    let mut out = [0; 3];
    let mut parts = value.split('.');
    for n in &mut out {
        let part = parts.next().context("missing version component")?;
        *n = part.parse()?;
        ensure!(n.to_string() == part, "invalid version");
    }
    ensure!(parts.next().is_none(), "invalid version");
    Ok(out)
}

fn hex(value: &str, digits: usize) -> bool {
    value.len() == digits
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Release {
    fn validate(&self, product: Product) -> Result<()> {
        ensure!(
            self.product == product.id() && hex(&self.build, 16),
            "invalid product or build"
        );
        version(&self.version)?;
        Ok(())
    }
    fn dir(&self, root: &Path) -> PathBuf {
        root.join("versions")
            .join(format!("{}-{}", self.version, self.build))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Asset {
    path: String,
    size: u64,
    sha256: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    release: Release,
    files: Vec<Asset>,
}

impl Manifest {
    fn validate(&self, product: Product) -> Result<()> {
        self.release.validate(product)?;
        let names: BTreeSet<_> = self.files.iter().map(|asset| asset.path.as_str()).collect();
        ensure!(
            self.schema == 1
                && names.len() == self.files.len()
                && names == product.files().iter().copied().collect(),
            "release file list does not match product"
        );
        for file in &self.files {
            ensure!(
                (1..=512 * 1024 * 1024).contains(&file.size) && hex(&file.sha256, 64),
                "invalid size or SHA-256"
            );
        }
        ensure!(
            self.files.iter().map(|asset| asset.size).sum::<u64>() <= 768 * 1024 * 1024,
            "release too large"
        );
        Ok(())
    }
}

#[derive(Default, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct State {
    active: Option<Release>,
    previous: Option<Release>,
    // Written before trying a new process. A crash cannot promote an unacknowledged build.
    failed: Option<Release>,
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let file = File::open(path).with_context(|| format!("open {}", path.display()))?;
    ensure!(file.metadata()?.len() <= 65536, "manifest too large");
    Ok(serde_json::from_reader(file)?)
}

fn write<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let mut temp =
        tempfile::NamedTempFile::new_in(path.parent().context("missing state directory")?)?;
    serde_json::to_writer(&mut temp, value)?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    Ok(())
}

fn lock_file(path: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?)
}

pub fn lock_companion_stream(data: &Path) -> std::io::Result<File> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(data.join("stream.lock"))?;
    file.try_lock().map_err(std::io::Error::from)?;
    Ok(file)
}

fn state(root: &Path, product: Product) -> Result<State> {
    let path = root.join("active.json");
    let value: State = if path.try_exists()? {
        read(&path)?
    } else {
        State::default()
    };
    for rel in [&value.active, &value.previous, &value.failed]
        .into_iter()
        .flatten()
    {
        rel.validate(product)?;
    }
    Ok(value)
}

fn seed(root: &Path, product: Product) -> Result<Release> {
    let manifest: Manifest = read(&root.join("seed.json"))?;
    manifest.validate(product)?;
    Ok(manifest.release)
}

fn verify(path: &Path, asset: &Asset) -> Result<()> {
    let mut file = File::open(path)?;
    ensure!(
        file.metadata()?.len() == asset.size,
        "size mismatch for {}",
        asset.path
    );
    let mut digest = Digest::new(&SHA256);
    let mut buffer = [0; 65536];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    let hash: String = digest
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    ensure!(hash == asset.sha256, "SHA-256 mismatch for {}", asset.path);
    Ok(())
}

fn verify_release(root: &Path, product: Product, release: &Release) -> Result<()> {
    let directory = release.dir(root);
    let manifest: Manifest = read(&directory.join("manifest.json"))?;
    manifest.validate(product)?;
    ensure!(
        &manifest.release == release,
        "installed manifest identity changed"
    );
    for asset in &manifest.files {
        verify(&directory.join(&asset.path), asset)?;
    }
    Ok(())
}

fn stage(
    root: &Path,
    product: Product,
    manifest: &Manifest,
    mut fetch: impl FnMut(&Asset, &mut File) -> Result<()>,
) -> Result<bool> {
    manifest.validate(product)?;
    let guard = lock_file(&root.join("download.lock"))?;
    if guard.try_lock().is_err() {
        return Ok(false);
    }
    let current = state(root, product)?;
    let base = seed(root, product)?;
    let active = current.active.as_ref().unwrap_or(&base);
    if version(&manifest.release.version)? <= version(&active.version)?
        || current.failed.as_ref() == Some(&manifest.release)
    {
        return Ok(false);
    }
    let offered = root.join("offered.json");
    if offered.try_exists()? {
        let existing: Release = read(&offered)?;
        existing.validate(product)?;
        if version(&existing.version)? > version(&manifest.release.version)? {
            return Ok(false);
        }
    }
    let destination = manifest.release.dir(root);
    if destination.try_exists()? {
        for file in &manifest.files {
            verify(&destination.join(&file.path), file)?;
        }
    } else {
        let versions = root.join("versions");
        fs::create_dir_all(&versions)?;
        let temp = tempfile::Builder::new()
            .prefix(".staging-")
            .tempdir_in(&versions)?;
        for asset in &manifest.files {
            let path = temp.path().join(&asset.path);
            fs::create_dir_all(path.parent().context("missing parent")?)?;
            // Reusing an identical verified tool avoids fetching large encoders every release.
            let old = active.dir(root).join(&asset.path);
            if verify(&old, asset).is_ok() {
                fs::copy(old, &path)?;
            } else {
                let mut out = File::create_new(&path)?;
                fetch(asset, &mut out)?;
                out.sync_all()?;
            }
            verify(&path, asset)?;
        }
        write(&temp.path().join("manifest.json"), manifest)?;
        fs::rename(temp.path(), &destination)?;
    }
    write(&offered, &manifest.release)?;
    Ok(true)
}

fn offered(
    root: &Path,
    product: Product,
    state: &State,
    active: &Release,
) -> Result<Option<Release>> {
    // When network updates are off, only the offer written by an explicitly run
    // Desktop installer may be tried. Old generic offers have no consent provenance.
    let filename = if product == Product::Desktop && !update_policy::automatic(root, product)? {
        "installer-offered.json"
    } else {
        "offered.json"
    };
    let path = root.join(filename);
    if !path.try_exists()? {
        return Ok(None);
    }
    let release: Release = read(&path)?;
    release.validate(product)?;
    if state.failed.as_ref() == Some(&release)
        || version(&release.version)? <= version(&active.version)?
    {
        return Ok(None);
    }
    Ok(Some(release))
}

fn rollback(root: &Path, product: Product) -> Result<()> {
    let mut value = state(root, product)?;
    let Some(previous) = value.previous.take() else {
        bail!("no previous release")
    };
    verify_release(root, product, &previous)?;
    value.failed = value.active.replace(previous);
    write(&root.join("active.json"), &value)
}

#[cfg(test)]
mod tests;
