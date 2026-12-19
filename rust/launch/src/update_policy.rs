// Desktop 2.0.1 opt-in parity. A manual check may read the published manifest;
// only explicit consent authorizes fetching payloads on the user's behalf.
use super::*;

pub(super) fn automatic(root: &Path, product: Product) -> Result<bool> {
    if root.join("updates-disabled").try_exists()? {
        return Ok(false);
    }
    Ok(product == Product::Companion || root.join("updates-enabled").try_exists()?)
}

fn remove_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

pub(super) fn set_automatic(root: &Path, product: Product, enabled: bool) -> Result<()> {
    let disabled = root.join("updates-disabled");
    let positive = root.join("updates-enabled");
    if enabled {
        if product == Product::Desktop {
            File::create(positive)?.sync_all()?;
        }
        remove_if_present(&disabled)?;
    } else {
        File::create(disabled)?.sync_all()?;
        if product == Product::Desktop {
            remove_if_present(&positive)?;
        }
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Check {
    pub available: Option<String>,
    pub staged: bool,
}

pub(super) fn query(
    root: &Path,
    product: Product,
    publisher: &str,
    may_stage: impl Fn() -> Result<bool>,
    mut fetch: impl FnMut(&str, u64, &mut dyn Write) -> Result<()>,
) -> Result<Check> {
    let mut json = Vec::new();
    fetch(
        &format!("{publisher}/{}-channel/manifest.json", product.id()),
        65536,
        &mut json,
    )?;
    let manifest: Manifest = serde_json::from_slice(&json)?;
    manifest.validate(product)?;
    let current = state(root, product)?.active.unwrap_or(seed(root, product)?);
    if version(&manifest.release.version)? <= version(&current.version)? {
        return Ok(Check {
            available: None,
            staged: false,
        });
    }
    let available = Some(manifest.release.version.clone());
    if !may_stage()? {
        return Ok(Check {
            available,
            staged: false,
        });
    }
    let staged = stage(root, product, &manifest, |asset, out| {
        ensure!(may_stage()?, "automatic downloads disabled");
        let tag = format!("{}-v{}", product.id(), manifest.release.version);
        let name = asset.path.replace('/', "-");
        fetch(&format!("{publisher}/{tag}/{name}"), asset.size, out)?;
        ensure!(may_stage()?, "automatic downloads disabled");
        Ok(())
    })?;
    Ok(Check { available, staged })
}
