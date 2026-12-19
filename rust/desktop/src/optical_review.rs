use std::{fs, io::BufWriter, path::Path, time::Instant};

use super::{GlassFrame, GlassMotion, GlassRegion, GlassScene, OpticalMaterial, Theme};
use crate::{Result, graphics::Graphics, wallpaper::Wallpaper};
use serde_json::{Value, json};
use windows::Win32::Foundation::RECT;

const WIDTH: u32 = 1024;
const HEIGHT: u32 = 576;
const CROP: [u32; 4] = [224, 281, 576, 152];
const PLATE: [f32; 4] = [252., 305., 520., 104.];
const RADIUS: f32 = 34.;
const CUSTOM: &str = "user-0123456789abcdef0123456789abcdef";
const SAMPLE: [usize; 13] = [0, 4, 8, 12, 16, 17, 20, 24, 29, 34, 40, 50, 72];

fn output() -> std::path::PathBuf {
    std::env::var_os("PRISMGLASS_OPTICAL_REVIEW")
        .map(Into::into)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../artifacts/prismglass-rust-desktop/optical")
        })
}

fn png(path: &Path, width: u32, height: u32, bgra: &[u8]) -> Result<()> {
    let mut pixels = bgra.to_vec();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let mut encoder = png::Encoder::new(BufWriter::new(fs::File::create(path)?), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder.write_header()?.write_image_data(&pixels)?;
    Ok(())
}

fn composite(base: &[u8], overlay: &[u8]) -> Vec<u8> {
    base.chunks_exact(4)
        .zip(overlay.chunks_exact(4))
        .flat_map(|(behind, front)| {
            let alpha = u32::from(front[3]);
            [0, 1, 2]
                .map(|channel| {
                    (u32::from(front[channel])
                        + (u32::from(behind[channel]) * (255 - alpha) + 127) / 255)
                        .min(255) as u8
                })
                .into_iter()
                .chain([255])
        })
        .collect()
}

fn crop(pixels: &[u8], [x, y, width, height]: [u32; 4]) -> Vec<u8> {
    (y..y + height)
        .flat_map(|row| {
            let start = ((row * WIDTH + x) * 4) as usize;
            pixels[start..start + (width * 4) as usize].iter().copied()
        })
        .collect()
}

fn scene(graphics: &Graphics, theme: Theme) -> Result<Vec<u8>> {
    let frame = graphics.target(WIDTH, HEIGHT)?;
    graphics.paint_reference(&frame, theme);
    let mut pixels = Vec::new();
    graphics.read_pixels(&frame, &graphics.capture_buffer(&frame)?, &mut pixels)?;
    Ok(pixels)
}

fn texture(graphics: &Graphics, pixels: &[u8]) -> Result<super::WallpaperTexture> {
    graphics.upload_wallpaper(Wallpaper {
        pixels: pixels.to_vec(),
        width: WIDTH,
        height: HEIGHT,
        transform: [1., 1., 0., 0.],
        border: [0.; 3],
        tile: false,
        origin: "optical review fixture",
    })
}

fn positions() -> Vec<Value> {
    (0..=72)
        .map(|step| {
            let x = match step {
                0 => 200,
                1..=16 => 285 + (step - 1) * 28,
                17..=30 => 684 - (step - 17) * 25,
                _ => 214,
            };
            let y = if step <= 16 { 335 } else { 372 };
            json!([x, y, (13..=18).contains(&step)])
        })
        .collect()
}

#[test]
#[ignore = "renders the pinned and current Dock shaders on the same textured monitor"]
fn render_dock_round() -> Result<()> {
    let folder = std::path::PathBuf::from(
        std::env::var_os("PRISMGLASS_DOCK_REVIEW")
            .ok_or("Set PRISMGLASS_DOCK_REVIEW to this round's output directory")?,
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let photo = root.join("src/LiquidDesktop/companion-web/companion-scene.jpg");
    let decoded = std::process::Command::new("ffmpeg.exe")
        .args(["-v", "error", "-i"])
        .arg(&photo)
        .args([
            "-vf",
            "scale=1024:576:force_original_aspect_ratio=increase,crop=1024:576",
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "bgra",
            "pipe:1",
        ])
        .output()?;
    if !decoded.status.success() {
        return Err(String::from_utf8_lossy(&decoded.stderr).into_owned().into());
    }
    let mut background = decoded.stdout;
    assert_eq!(background.len(), (WIDTH * HEIGHT * 4) as usize);
    for (i, pixel) in background.chunks_exact_mut(4).enumerate() {
        let (x, y) = (i as u32 % WIDTH, i as u32 / WIDTH);
        // Alternate unmodified photographic areas with known high-frequency, nonperiodic landmarks.
        if (x / 113 + y / 79) % 3 == 1 {
            let offset = match (x + 3 * y + x / 23 + y / 31) % 9 {
                0 | 1 => 38,
                5 => -32,
                _ => 0,
            };
            for channel in &mut pixel[..3] {
                *channel = (i16::from(*channel) + offset).clamp(0, 255) as u8;
            }
        }
    }
    fs::create_dir_all(&folder)?;
    png(&folder.join("wallpaper.png"), WIDTH, HEIGHT, &background)?;
    // A 104-DIP skin has 130 or 156 physical pixels. The original horizontal
    // card starts at +16 physical px. For the left extension rotate this inset.
    let cases = [
        (
            "bottom",
            1.25,
            [145, 419, 734, 130],
            [145, 435, 734, 114],
            [145., 454., 734., 92.5],
            [132, 406, 760, 156],
        ),
        (
            "left",
            1.25,
            [24, 38, 130, 500],
            [24, 38, 114, 500],
            [26.5, 38., 92.5, 500.],
            [12, 26, 154, 524],
        ),
        (
            "bottom-144dpi",
            1.5,
            [145, 405, 734, 156],
            [145, 421, 734, 140],
            [145., 447., 734., 111.],
            [132, 395, 760, 179],
        ),
        (
            "left-144dpi",
            1.5,
            [24, 38, 156, 500],
            [24, 38, 140, 500],
            [27., 38., 111., 500.],
            [12, 26, 180, 524],
        ),
    ];
    let descriptions = cases.iter().map(|(name,scale,skin,plate,_,crop)| json!({"name":name,"dpi":96.*scale,"skin":skin,"plate":plate,"crop":crop})).collect::<Vec<_>>();
    let fixture = json!({"width":WIDTH,"height":HEIGHT,"timestepMs":16,"preset":[],
        "orientation":"left is the rotated extension of the horizontal 2.0.1 card",
        "cases":descriptions,"monitorOrigin":[-1280,-144]});
    fs::write(
        folder.join("fixture.json"),
        serde_json::to_string_pretty(&fixture)?,
    )?;
    let baseline_shader = folder.join("baseline-0.1.2.hlsl");
    for build in ["baseline", "candidate"] {
        let graphics = Graphics::new()?;
        if build == "baseline" {
            let mut pipeline = super::Pipeline::new(&graphics.device)?;
            let bytes = fs::read(&baseline_shader)?;
            let compiled = crate::graphics::compile_shader(
                &bytes,
                windows::core::s!("baseline-0.1.2.hlsl"),
                windows::core::s!("lensPixel"),
                windows::core::s!("ps_4_0"),
            )?;
            let mut pixel = None;
            unsafe {
                graphics.device.CreatePixelShader(
                    crate::graphics::blob_data(&compiled),
                    None,
                    Some(&mut pixel),
                )?;
            }
            pipeline.pixel = pixel.ok_or("Cannot load the pinned 0.1.2 shader")?;
            assert!(graphics.optical.set(Ok(pipeline)).is_ok());
        }
        let wallpaper = texture(&graphics, &background)?;
        let reference = graphics.reference_wallpaper(Theme::Sky)?;
        let monitor = [-1280., -144., WIDTH as f32, HEIGHT as f32];
        let source = GlassScene::new(Some(&wallpaper), &reference, monitor);
        let material = OpticalMaterial::default();
        for theme in [Theme::Sky, Theme::Astro] {
            let theme_name = if theme == Theme::Sky { "sky" } else { "astro" };
            for (name, dpi, _, plate, old, cropped) in cases {
                let locate = |rect: [f32; 4]| {
                    [
                        rect[0] - cropped[0] as f32,
                        rect[1] - cropped[1] as f32,
                        rect[2],
                        rect[3],
                    ]
                };
                let region = if build == "baseline" {
                    GlassRegion::rounded(locate(old), 24. * dpi)
                        .capsule()
                        .flexible()
                } else {
                    GlassRegion::dock(locate(plate.map(|v| v as f32)))
                };
                let frame = GlassFrame::new(
                    source,
                    [
                        monitor[0] + cropped[0] as f32,
                        monitor[1] + cropped[1] as f32,
                    ],
                    dpi,
                    theme,
                    &material,
                );
                let pixels = graphics.glass_bgra(cropped[2], cropped[3], &frame, &[region])?;
                let prefix = format!("{build}-{theme_name}-{name}");
                png(
                    &folder.join(format!("{prefix}-layer.png")),
                    cropped[2],
                    cropped[3],
                    &pixels,
                )?;
                png(
                    &folder.join(format!("{prefix}.png")),
                    cropped[2],
                    cropped[3],
                    &composite(&crop(&background, cropped), &pixels),
                )?;
            }
        }
    }
    Ok(())
}

#[test]
#[ignore = "reads real D3D11 pixels without opening a window"]
fn captured_layers_preserve_black_and_premultiplied_alpha() -> Result<()> {
    let graphics = Graphics::new()?;
    let upload = |colors: &[[u8; 4]]| {
        graphics.upload_wallpaper(Wallpaper {
            width: colors.len() as u32,
            height: 1,
            pixels: colors.as_flattened().to_vec(),
            transform: [1., 1., 0., 0.],
            border: [0.; 3],
            tile: false,
            origin: "optical layer fixture",
        })
    };
    let background = upload(&[[160, 48, 128, 255]])?;
    // Black, 50% premultiplied color, transparent, then an opaque red/blue channel check.
    let samples = [
        [0, 0, 0, 255],
        [20, 80, 40, 128],
        [0, 0, 0, 0],
        [219, 31, 76, 255],
    ];
    let pixels: Vec<_> = samples.into_iter().flat_map(|pixel| [pixel; 8]).collect();
    let captured = super::LiveTexture {
        view: upload(&pixels)?.view,
        bounds: RECT {
            left: -240,
            top: 50,
            right: -208,
            bottom: 74,
        },
        serial: 1,
    };
    let material = OpticalMaterial::default();
    for (dynamic, foreground) in [(Some(&captured), None), (None, Some(&captured))] {
        let scene = GlassScene::new(Some(&background), &background.view, [-240., 50., 32., 24.])
            .with_capture(dynamic, foreground);
        let mut frame = GlassFrame::new(scene, [-240., 50.], 1., Theme::Sky, &material);
        frame.strength = 0.;
        let plate = GlassRegion::rounded([0., 0., 32., 24.], 3.);
        let image = graphics.glass_bgra(32, 24, &frame, &[plate])?;
        let expected: [[u8; 4]; 4] = [
            [0, 0, 0, 255],
            [100, 104, 104, 255],
            [160, 48, 128, 255],
            [219, 31, 76, 255],
        ];
        for (x, color) in [4, 12, 20, 28].into_iter().zip(expected) {
            let offset = (12 * 32 + x) * 4;
            let actual = &image[offset..offset + 4];
            assert!(
                actual.iter().zip(color).all(|(&a, b)| a.abs_diff(b) <= 1),
                "glass pixel at x={x}: {actual:?}, expected {color:?}"
            );
        }
        frame.opacity = 0.75;
        let panel = graphics.glass_bgra(32, 24, &frame, &[plate.with_opacity(0.5)])?;
        assert!(panel[(12 * 32 + 12) * 4 + 3].abs_diff(96) <= 1);
    }

    // The saved per-monitor wallpaper receives the Astro scene treatment. A live layer covers it.
    let source = super::LiveTexture {
        view: background.view.clone(),
        ..captured
    };
    let snapshot = source.clone().into_monitor_wallpaper();
    let clear = OpticalMaterial::resolve("A", &Value::Null, &Value::Null);
    let color = |theme, live| -> Result<[u8; 4]> {
        let scene = GlassScene::new(Some(&snapshot), &background.view, [-240., 50., 32., 24.])
            .with_capture(live, None);
        let frame = GlassFrame::new(scene, [-240., 50.], 1., theme, &clear);
        let image = graphics.glass_bgra(
            32,
            24,
            &frame,
            &[GlassRegion::rounded([0., 0., 32., 24.], 3.)],
        )?;
        let at = (12 * 32 + 16) * 4;
        Ok(image[at..at + 4].try_into()?)
    };
    let sky = color(Theme::Sky, None)?;
    let astro = color(Theme::Astro, None)?;
    assert_ne!(astro, sky, "Astro did not shade the monitor snapshot");
    assert_eq!(color(Theme::Sky, Some(&source))?, sky);
    assert_eq!(color(Theme::Astro, Some(&source))?, sky);
    println!(
        "Monitor wallpaper center BGRA · Sky {sky:?}, Astro {astro:?}, opaque live layer {sky:?}"
    );
    Ok(())
}

#[test]
#[ignore = "compares DComp and opaque window material pixels on the active D3D11 adapter"]
fn shared_material_composites_once_for_both_window_types() -> Result<()> {
    let folder = output().join("material");
    fs::create_dir_all(&folder)?;
    let graphics = Graphics::new()?;
    let mut scene = scene(&graphics, Theme::Sky)?;
    // A vertical light/dark split and narrow texture strokes expose a flat
    // replacement fill, a second edge, or opacity applied to the wrong layer.
    for (index, pixel) in scene.chunks_exact_mut(4).enumerate() {
        let x = index as u32 % WIDTH;
        let band = if x < WIDTH / 2 { 0.19 } else { 0.93 };
        let gain = if x % 17 < 3 { 0.45 } else { 1. };
        for c in &mut pixel[..3] {
            *c = (*c as f32 * band * gain) as u8;
        }
        pixel[3] = 255;
    }
    let bg = crop(&scene, CROP);
    png(&folder.join("input.png"), CROP[2], CROP[3], &bg)?;
    let wallpaper = texture(&graphics, &scene)?;
    let reference = graphics.reference_wallpaper(Theme::Sky)?;
    let source = GlassScene::new(
        Some(&wallpaper),
        &reference,
        [-1280., 144., WIDTH as f32, HEIGHT as f32],
    );
    let origin = [-1280. + CROP[0] as f32, 144. + CROP[1] as f32];
    let target = graphics.target(CROP[2], CROP[3])?;
    let staging = graphics.capture_buffer(&target)?;
    let region = GlassRegion::rounded([8., 8., 560., 136.], 34.).with_theme_ink();
    let preset = json!([{
        "id": CUSTOM, "name": "暖晶", "baseStyle": "J",
        "parameters": {"blur":7.,"tintR":0.92,"tintG":0.73,"tintB":0.45,"tintOpacity":0.18}
    }]);
    let render = |frame: &GlassFrame<'_>, area: GlassRegion| -> Result<Vec<u8>> {
        graphics.draw_glass_layer(&target, frame, &[area])?;
        let mut pixels = Vec::new();
        graphics.read_pixels(&target, &staging, &mut pixels)?;
        Ok(pixels)
    };
    let mut proof = Vec::new();
    for theme in [Theme::Sky, Theme::Astro] {
        let name = if theme == Theme::Sky { "sky" } else { "astro" };
        let mut rendered = Vec::new();
        for key in ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J", CUSTOM] {
            let style = OpticalMaterial::resolve(key, &Value::Null, &preset);
            let mut frame = GlassFrame::new(source, origin, 1.5, theme, &style);
            let label = if key == CUSTOM { "custom" } else { key };
            for alpha in [0., 0.35, 1.] {
                frame.opacity = alpha;
                let layer = render(&frame, region)?;
                let opaque = render(&frame, region.over_scene())?;
                assert_eq!(&layer[..4], &[0; 4]);
                assert_eq!(&opaque[..4], &[0; 4]);
                let surface = composite(&bg, &layer);
                let native = composite(&bg, &opaque);
                let mut delta = 0;
                let mut light = [0u64; 2];
                let rows = 24..128;
                let columns = 48..528;
                let samples = (rows.len() * columns.len() / 2 * 3) as f32;
                for y in rows {
                    for x in columns.clone() {
                        let i = (y * CROP[2] as usize + x) * 4;
                        assert_eq!(opaque[i + 3], 255);
                        assert!(layer[i + 3].abs_diff((alpha * 255.).round() as u8) <= 1);
                        for c in 0..3 {
                            delta = delta.max(surface[i + c].abs_diff(native[i + c]));
                            light[usize::from(x >= CROP[2] as usize / 2)] +=
                                u64::from(native[i + c]);
                        }
                    }
                }
                assert!(delta <= 2, "{name} {key} opacity {alpha} delta {delta}");
                let contrast = (light[1] as f32 - light[0] as f32) / samples;
                assert!(contrast > 5., "{name} {key} lost the scene ({contrast})");
                if alpha == 0. {
                    assert_eq!(surface, bg);
                } else if alpha == 1. {
                    assert!(!rendered.contains(&native), "duplicate {name} {key}");
                    png(
                        &folder.join(format!("{name}-{label}.png")),
                        CROP[2],
                        CROP[3],
                        &native,
                    )?;
                    rendered.push(native);
                }
                proof.push(json!({"theme":name,"style":label,"opacity":alpha,
                    "maxChannelDifference":delta,"lightDarkSeparation":contrast}));
            }
        }
    }
    fs::write(
        folder.join("comparisons.json"),
        serde_json::to_vec_pretty(&proof)?,
    )?;
    Ok(())
}

#[test]
#[ignore = "runs the real D3D11 shaders and writes offline legacy comparison inputs"]
fn render_optical_review() -> Result<()> {
    let folder = output();
    fs::create_dir_all(&folder)?;
    let graphics = Graphics::new()?;
    let background = scene(&graphics, Theme::Sky)?;
    png(&folder.join("wallpaper.png"), WIDTH, HEIGHT, &background)?;
    let cropped_background = crop(&background, CROP);
    let reference = graphics.reference_wallpaper(Theme::Sky)?;
    let wallpaper = texture(&graphics, &background)?;
    let mut preset = json!([{
        "id":CUSTOM, "name":"验收自定义暖晶", "baseStyle":"J",
        "parameters":{"refraction":1.6,"bevel":24,"dispersion":0.24,"blur":7.,"brightness":0.92,
            "tintR":0.94,"tintG":0.7,"tintB":0.44,"tintOpacity":0.15,"adaptive":0.68,"reflection":0.42}
    }]);
    if let Some(file) = std::env::var_os("PRISMGLASS_OPTICAL_PRESET") {
        // Replay the exact preset saved by the workbench, using the fixture
        // identifier so both renderers receive the same editable material.
        let mut additional: Value = serde_json::from_slice(&fs::read(file)?)?;
        assert!(additional["parameters"].is_object());
        additional["id"] = json!(CUSTOM);
        preset[0] = additional;
    }
    let trace = positions();
    let monitor = [-1280., -144., WIDTH as f32, HEIGHT as f32];
    let window = [monitor[0] + CROP[0] as f32, monitor[1] + CROP[1] as f32];
    let region = GlassRegion::rounded(
        [
            PLATE[0] - CROP[0] as f32,
            PLATE[1] - CROP[1] as f32,
            PLATE[2],
            PLATE[3],
        ],
        RADIUS,
    )
    .capsule()
    .flexible();
    let source = GlassScene::new(Some(&wallpaper), &reference, monitor);
    let target = graphics.target(CROP[2], CROP[3])?;
    let staging = graphics.capture_buffer(&target)?;
    let mut pixels = Vec::new();
    let mut timing = Vec::new();
    let mut distinct = Vec::new();
    for theme in [Theme::Sky, Theme::Astro] {
        for key in ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J", CUSTOM] {
            let theme_name = if theme == Theme::Sky { "sky" } else { "astro" };
            let label = if key == CUSTOM { "custom" } else { key };
            let material = OpticalMaterial::resolve(key, &Value::Null, &preset);
            let mut frame = GlassFrame::new(source, window, 1., theme, &material);
            graphics.draw_glass_layer(&target, &frame, &[region])?;
            graphics.read_pixels(&target, &staging, &mut pixels)?;
            assert_eq!(pixels[3], 0);
            let center = ((CROP[2] * (CROP[3] / 2) + CROP[2] / 2) * 4) as usize;
            assert_eq!(pixels[center + 3], 255);
            let composed = composite(&cropped_background, &pixels);
            if theme == Theme::Sky {
                assert!(
                    !distinct.contains(&composed),
                    "{label} drew the same pixels as an earlier material"
                );
                distinct.push(composed.clone());
            }
            png(
                &folder.join(format!("rust-{theme_name}-{label}.png")),
                CROP[2],
                CROP[3],
                &composed,
            )?;
            if theme != Theme::Sky || !matches!(key, "G" | "I" | "J" | CUSTOM) {
                continue;
            }
            let mut motion = GlassMotion::default();
            for (n, point) in trace.iter().enumerate() {
                frame.motion = motion.input;
                if n > 0 {
                    let pos = [
                        point[0].as_f64().unwrap() as f32 + monitor[0],
                        point[1].as_f64().unwrap() as f32 + monitor[1],
                    ];
                    let global = [
                        PLATE[0] + monitor[0],
                        PLATE[1] + monitor[1],
                        PLATE[2],
                        PLATE[3],
                    ];
                    motion.update(
                        global,
                        pos,
                        point[2].as_bool().unwrap(),
                        true,
                        theme,
                        std::time::Duration::from_millis(16),
                    );
                    frame.motion = motion.input;
                }
                if !SAMPLE.contains(&n) {
                    continue;
                }
                let start = Instant::now();
                graphics.draw_glass_layer(&target, &frame, &[region])?;
                let submission = start.elapsed().as_secs_f64() * 1000.;
                graphics.read_pixels(&target, &staging, &mut pixels)?;
                let readback = start.elapsed().as_secs_f64() * 1000.;
                timing.push(json!({"style":label,"frame":n,"submitMs":submission,"readbackMs":readback,
                    "cursor":frame.motion.cursor,"lean":frame.motion.lean,"hover":frame.motion.hover,"press":frame.motion.press}));
                png(
                    &folder.join(format!("rust-motion-{label}-{n:02}.png")),
                    CROP[2],
                    CROP[3],
                    &composite(&cropped_background, &pixels),
                )?;
            }
        }
    }

    let material = OpticalMaterial::default();
    let full = GlassFrame::new(
        source,
        [monitor[0], monitor[1]],
        1.25,
        Theme::Sky,
        &material,
    );
    let partial = GlassFrame::new(source, window, 1.25, Theme::Sky, &material);
    let full = graphics.glass_bgra(
        WIDTH,
        HEIGHT,
        &full,
        &[GlassRegion::rounded(PLATE, RADIUS).capsule().flexible()],
    )?;
    let partial_bgra = graphics.glass_bgra(CROP[2], CROP[3], &partial, &[region])?;
    let crop_errors: Vec<u8> = crop(&full, CROP)
        .iter()
        .zip(&partial_bgra)
        .map(|(a, b)| a.abs_diff(*b))
        .collect();
    let crop_error = crop_errors.iter().copied().max().unwrap_or_default();
    let crop_differences = crop_errors.iter().filter(|error| **error > 0).count();
    assert!(
        crop_errors.chunks_exact(4).all(|pixel| pixel[3] == 0),
        "alpha footprint changed with the viewport"
    );
    assert!(
        crop_error <= 1,
        "viewport moved the wallpaper: {crop_differences} channels differed, maximum {crop_error}"
    );

    let mut other = background.clone();
    for pixel in other.chunks_exact_mut(4) {
        pixel[0] /= 2;
        pixel[2] = 255 - pixel[2];
    }
    let other = texture(&graphics, &other)?;
    let other_source = GlassScene::new(
        Some(&other),
        &reference,
        [0., 0., WIDTH as f32, HEIGHT as f32],
    );
    let mut other = GlassFrame::new(
        other_source,
        [CROP[0] as f32, CROP[1] as f32],
        1.25,
        Theme::Sky,
        &material,
    );
    let other_bgra = graphics.glass_bgra(CROP[2], CROP[3], &other, &[region])?;
    assert!(
        partial_bgra != other_bgra,
        "a second monitor did not use its own texture"
    );
    other.opacity = 0.;
    assert!(
        graphics
            .glass_bgra(CROP[2], CROP[3], &other, &[region])?
            .iter()
            .all(|value| *value == 0)
    );

    let result = json!({
        "backend": graphics.backend, "width":WIDTH, "height":HEIGHT, "crop":CROP, "plate":PLATE, "radius":RADIUS,
        "preset":preset, "steps":trace, "samples":SAMPLE, "timestepMs":16,
        "timing":timing, "negativeOriginAnd125DpiCropEquality":crop_error == 0, "monitorSceneIsolation":true,
        "viewportMaximumChannelDifference":crop_error,"viewportDifferentChannels":crop_differences,
        "zeroOpacityClearsLayer":true,"styles":11
    });
    fs::write(
        folder.join("fixture.json"),
        serde_json::to_string_pretty(&result)?,
    )?;
    println!(
        "Optical review · {} · 11 materials, two themes, negative-origin 125%-DPI crop, independent monitor, 52 motion samples",
        graphics.backend
    );
    Ok(())
}
