use super::*;
use ring::digest::digest;

fn manifest(product: Product, version: &str, build: &str) -> Manifest {
    let files = product
        .files()
        .iter()
        .map(|path| {
            let bytes = format!("{build} {path}").into_bytes();
            Asset {
                path: path.to_string(),
                size: bytes.len() as u64,
                sha256: digest(&SHA256, &bytes)
                    .as_ref()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect(),
            }
        })
        .collect();
    Manifest {
        schema: 1,
        release: Release {
            product: product.id().into(),
            version: version.into(),
            build: build.into(),
        },
        files,
    }
}

fn supply(root: &Path, product: Product, value: &Manifest) -> Result<bool> {
    stage(root, product, value, |asset, file| {
        write!(file, "{} {}", value.release.build, asset.path)?;
        Ok(())
    })
}

#[test]
fn each_product_keeps_the_last_ready_version_through_failure_and_retry() -> Result<()> {
    for product in [Product::Desktop, Product::Companion] {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let v1 = manifest(product, "0.1.0", "aaaaaaaaaaaaaaaa");
        let v2 = manifest(product, "0.1.1", "bbbbbbbbbbbbbbbb");
        write(&root.join("seed.json"), &v1)?;
        let initial_dir = v1.release.dir(root);
        fs::create_dir_all(&initial_dir)?;
        write(&initial_dir.join("manifest.json"), &v1)?;
        for asset in &v1.files {
            let path = initial_dir.join(&asset.path);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, format!("{} {}", v1.release.build, asset.path))?;
        }
        assert!(stage(root, product, &v2, |_, file| {
            file.write_all(b"interrupted")?;
            Ok(())
        })
        .is_err());
        assert!(!root.join("offered.json").exists());
        assert!(!v2.release.dir(root).exists());
        assert!(supply(root, product, &v2)?);
        assert!(supply(root, product, &v2)?);
        let mut status = state(root, product)?;
        assert_eq!(
            offered(root, product, &status, &v1.release)?,
            Some(v2.release.clone())
        );
        status.failed = Some(v2.release.clone());
        write(&root.join("active.json"), &status)?;
        assert_eq!(
            offered(root, product, &state(root, product)?, &v1.release)?,
            None
        );
        assert!(!supply(root, product, &v2)?);
        status.active = Some(v2.release.clone());
        status.previous = Some(v1.release.clone());
        status.failed = None;
        write(&root.join("active.json"), &status)?;
        let previous_host = initial_dir.join(product.files()[0]);
        let bytes = fs::read(&previous_host)?;
        fs::write(&previous_host, b"interrupted installation")?;
        assert!(rollback(root, product).is_err());
        assert_eq!(state(root, product)?.active, Some(v2.release.clone()));
        fs::write(&previous_host, &bytes)?;
        rollback(root, product)?;
        let after = state(root, product)?;
        assert_eq!(after.active, Some(v1.release.clone()));
        assert_eq!(after.failed, Some(v2.release.clone()));
        assert_eq!(fs::read(previous_host)?, bytes);
    }
    Ok(())
}

#[test]
fn product_manifest_validates_identity_file_set_and_declared_release() {
    let base = manifest(Product::Desktop, "0.1.0", "1234567890abcdef");
    for mutate in 0..6 {
        let mut invalid = base.clone();
        match mutate {
            0 => invalid.release.product = Product::Companion.id().into(),
            1 => invalid.files[0].path = "../prismglass-companion.exe".into(),
            2 => invalid.release.version = "01.0.0".into(),
            3 => invalid.release.build = "../whatever".into(),
            4 => invalid.files.push(invalid.files[0].clone()),
            _ => invalid.files[0].size = u64::MAX,
        }
        assert!(invalid.validate(Product::Desktop).is_err());
    }
}
