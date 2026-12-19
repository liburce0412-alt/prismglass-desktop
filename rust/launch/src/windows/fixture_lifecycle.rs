//! Test harness children only: no installed application, registry, desktop,
//! network or published release. These two manifest identities are synthetic.
use super::*;
use ring::digest::digest;

const CHILD: &str = "windows::fixture_lifecycle::owned_host_fixture";
const CHILD_MARKER: &str = ".owned-test-host";
const MARKER_TEXT: &str = "prismglass-launch test fixture, not an application";

#[test]
#[ignore = "Invoked as a fixture child by synthetic_candidate_requires_readiness_and_valid_assets"]
fn owned_host_fixture() -> Result<()> {
    // Even a blanket --ignored invocation must not write in the developer's cwd.
    if fs::read_to_string(CHILD_MARKER).ok().as_deref() != Some(MARKER_TEXT) {
        return Ok(());
    }
    let m: Manifest = read(Path::new("manifest.json"))?;
    fs::write("observed-fixture.txt", &m.release.build)?;
    if !Path::new("no-ready").exists() {
        signal_ready(Product::Desktop.id());
    }
    Ok(())
}

fn manifest(version: &str, build: &str, binary: &[u8]) -> Manifest {
    let files = Product::Desktop
        .files()
        .iter()
        .map(|&path| {
            let bytes = if path.ends_with(".exe") {
                binary
            } else {
                build.as_bytes()
            };
            Asset {
                path: path.into(),
                size: bytes.len() as _,
                sha256: digest(&SHA256, bytes)
                    .as_ref()
                    .iter()
                    .map(|x| format!("{x:02x}"))
                    .collect(),
            }
        })
        .collect();
    Manifest {
        schema: 1,
        release: Release {
            product: Product::Desktop.id().into(),
            version: version.into(),
            build: build.into(),
        },
        files,
    }
}

#[test]
fn synthetic_candidate_requires_readiness_and_valid_assets() -> Result<()> {
    let binary = fs::read(env::current_exe()?)?;
    let product = Product::Desktop;
    let seed_host = manifest("0.0.7", "0101010101010101", &binary);
    let next = manifest("0.0.8", "0202020202020202", &binary);
    let args: Vec<OsString> = ["--ignored", "--exact", CHILD]
        .into_iter()
        .map(Into::into)
        .collect();
    for mode in ["ready", "exited-before-ready", "damaged-asset"] {
        let scratch = tempfile::tempdir()?;
        let root = scratch.path().join("installation");
        fs::create_dir(&root)?;
        let sentinel = scratch.path().join("fixture-profile.txt");
        fs::write(&sentinel, "fixture profile")?;
        write(&root.join("seed.json"), &seed_host)?;
        update_policy::set_automatic(&root, product, true)?; // test-only opt-in; nonempty fixture args never poll the network
        let old_dir = seed_host.release.dir(&root);
        let new_dir = next.release.dir(&root);
        fs::create_dir_all(&old_dir)?;
        write(&old_dir.join("manifest.json"), &seed_host)?;
        for asset in &seed_host.files {
            let data: &[u8] = if asset.path.ends_with(".exe") {
                &binary
            } else {
                seed_host.release.build.as_bytes()
            };
            fs::write(old_dir.join(&asset.path), data)?;
        }
        assert!(stage(&root, product, &next, |asset, output| {
            // Identical executables are reused; these are normal staged contents.
            let bytes: &[u8] = if asset.path.ends_with(".exe") {
                &binary
            } else {
                next.release.build.as_bytes()
            };
            output.write_all(bytes)?;
            Ok(())
        })?);
        for dir in [&old_dir, &new_dir] {
            fs::write(dir.join(CHILD_MARKER), MARKER_TEXT)?;
        }
        if mode == "exited-before-ready" {
            fs::write(new_dir.join("no-ready"), "")?;
        }
        if mode == "damaged-asset" {
            fs::write(new_dir.join("LICENSE.txt"), "incomplete")?;
        }
        assert_eq!(run(&root, product, &args)?, 0);
        let s = state(&root, product)?;
        if mode == "ready" {
            assert_eq!(s.active.as_ref(), Some(&next.release));
            assert_eq!(s.previous.as_ref(), Some(&seed_host.release));
            assert_eq!(
                fs::read_to_string(new_dir.join("observed-fixture.txt"))?,
                next.release.build
            );
            assert!(!old_dir.join("observed-fixture.txt").exists());
            assert_eq!(run(&root, product, &["--rollback".into()])?, 0);
            assert_eq!(
                state(&root, product)?.active.as_ref(),
                Some(&seed_host.release)
            );
            assert_eq!(run(&root, product, &args)?, 0);
        } else {
            assert_eq!(
                s.active.as_ref().unwrap_or(&seed_host.release),
                &seed_host.release
            );
            assert_eq!(s.failed.as_ref(), Some(&next.release));
            assert_eq!(
                new_dir.join("observed-fixture.txt").exists(),
                mode == "exited-before-ready"
            );
            assert!(root.join("last-update-error.txt").is_file());
        }
        assert_eq!(
            fs::read_to_string(old_dir.join("observed-fixture.txt"))?,
            seed_host.release.build
        );
        assert_eq!(fs::read_to_string(sentinel)?, "fixture profile");
    }
    Ok(())
}
