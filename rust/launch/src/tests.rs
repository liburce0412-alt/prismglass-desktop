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
        update_policy::set_automatic(root, product, true)?;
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

#[test]
fn desktop_update_check_stays_metadata_only_until_explicit_opt_in() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let product = Product::Desktop;
    let old = manifest(product, "0.0.7", "aaaaaaaaaaaaaaaa");
    let next = manifest(product, "0.0.8", "bbbbbbbbbbbbbbbb");
    write(&root.join("seed.json"), &old)?;
    assert!(!update_policy::automatic(root, product)?);
    assert!(update_policy::automatic(root, Product::Companion)?); // unaffected product defaults
    let calls = std::cell::RefCell::new(Vec::new());
    let check = || {
        update_policy::query(
            root,
            product,
            "fixture",
            || update_policy::automatic(root, product),
            |url, _, out| {
                calls.borrow_mut().push(url.to_string());
                if url.ends_with("/manifest.json") {
                    serde_json::to_writer(out, &next)?;
                } else {
                    write!(
                        out,
                        "{} {}",
                        next.release.build,
                        url.rsplit('/').next().unwrap()
                    )?;
                }
                Ok(())
            },
        )
    };
    let checked = check()?;
    assert_eq!(checked.available.as_deref(), Some("0.0.8"));
    assert!(!checked.staged);
    assert_eq!(
        calls.borrow().as_slice(),
        ["fixture/prismglass-desktop-channel/manifest.json"]
    );
    assert!(!root.join("offered.json").exists() && !root.join("versions").exists());
    update_policy::set_automatic(root, product, true)?;
    calls.borrow_mut().clear();
    assert!(check()?.staged);
    assert_eq!(calls.borrow().len(), 1 + next.files.len());
    assert_eq!(
        offered(root, product, &State::default(), &old.release)?,
        Some(next.release.clone())
    );
    update_policy::set_automatic(root, product, false)?;
    assert_eq!(
        offered(root, product, &State::default(), &old.release)?,
        None
    ); // revocation survives restart
       // Deliberately running the installer is separate authorization to try that exact build, not enable background updates.
    write(&root.join("installer-offered.json"), &next.release)?;
    assert_eq!(
        offered(root, product, &State::default(), &old.release)?,
        Some(next.release)
    );
    assert!(!update_policy::automatic(root, product)?);
    Ok(())
}
