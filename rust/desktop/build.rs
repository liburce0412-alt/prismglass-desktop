#[path = "../packaging/desktop_icon.rs"]
mod desktop_icon;

fn main() {
    desktop_icon::link("prismglass-desktop");
    println!("cargo:rerun-if-changed=src/optical.hlsl");
    println!("cargo:rustc-check-cfg=cfg(precompiled_optical_shader)");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        workspace_assets();
        // Asset files are target inputs even when the build script runs on
        // Linux. Only FXC requires a Windows host; cross-built binaries use
        // the same optical shader source through the runtime compiler.
        #[cfg(windows)]
        {
            compile_optics();
            println!("cargo:rustc-cfg=precompiled_optical_shader");
        }
    }
}

fn workspace_assets() {
    use std::{env, fs, path::PathBuf, process::Command};
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut assets = String::from("match name {\n");
    let manifest = "src/workspace/assets.txt";
    println!("cargo:rerun-if-changed={manifest}");
    for name in fs::read_to_string(manifest).unwrap().lines() {
        let path = PathBuf::from("../../src/LiquidDesktop").join(name);
        println!("cargo:rerun-if-changed={}", path.display());
        assets.push_str(&format!(
            "{name:?} => Some(include_bytes!({:?}).as_slice()),\n",
            path.canonicalize().expect("workspace asset")
        ));
    }
    assets.push_str("_ => None }");
    fs::write(output.join("workspace-assets.rs"), assets).unwrap();

    // GNU WebView2 bindings link a DLL. Embed the loader from the locked SDK
    // so previous launchers can continue to verify the same three-file bundle.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        println!("cargo:rerun-if-changed=../../Cargo.lock");
        let metadata = Command::new(env::var_os("CARGO").unwrap())
            .args([
                "metadata",
                "--format-version",
                "1",
                "--offline",
                "--locked",
                "--filter-platform",
            ])
            .arg(env::var_os("TARGET").unwrap())
            .output()
            .expect("read the locked WebView2 SDK location");
        assert!(
            metadata.status.success(),
            "{}",
            String::from_utf8_lossy(&metadata.stderr)
        );
        let data: serde_json::Value = serde_json::from_slice(&metadata.stdout).unwrap();
        let package = data["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == "webview2-com-sys")
            .expect("WebView2 SDK");
        let sdk = PathBuf::from(package["manifest_path"].as_str().unwrap());
        let loader = sdk.parent().unwrap().join("x64/WebView2Loader.dll");
        println!("cargo:rerun-if-changed={}", loader.display());
        fs::copy(loader, output.join("WebView2Loader.dll")).expect("embed WebView2 SDK loader");
    }
}

#[cfg(windows)]
fn compile_optics() {
    use std::{env, fs, path::PathBuf, slice};
    use windows::{
        Win32::Graphics::Direct3D::{Fxc::D3DCompile, ID3DBlob, ID3DInclude},
        core::s,
    };

    fn bytes(blob: &ID3DBlob) -> &[u8] {
        unsafe { slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
    }

    let source = fs::read("src/optical.hlsl").expect("read desktop optical shader");
    let (mut shader, mut messages) = (None, None);
    let result = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("optical.hlsl"),
            None,
            None::<&ID3DInclude>,
            s!("lensPixel"),
            s!("ps_4_0"),
            0,
            0,
            &mut shader,
            Some(&mut messages),
        )
    };
    if let Err(error) = result {
        let details = messages.as_ref().map(bytes).unwrap_or_default();
        panic!(
            "desktop optical shader: {error}: {}",
            String::from_utf8_lossy(details)
        );
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo's shader output directory"));
    let shader = shader.expect("D3DCompile returned no optical shader");
    fs::write(output.join("optical-ps.cso"), bytes(&shader)).expect("write desktop optical shader");
}
