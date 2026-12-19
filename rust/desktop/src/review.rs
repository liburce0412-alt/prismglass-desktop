use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::Path,
    process::{Command, Stdio},
};

use crate::{
    Result,
    desktop::{DesktopFrame, DockSettings},
    graphics::Graphics,
    startup::{Stage, Startup, Theme},
};

const WIDTH: u32 = 960;
const HEIGHT: u32 = 540;
const FPS: u32 = 30;

fn scripted_startup(elapsed: f32, ready: f32, reduced: bool) -> Startup {
    let mut startup = Startup::new(reduced);
    // These schedules belong to the review export. The window uses its own completion events.
    for (stage, event) in [
        (Stage::Graphics, ready * 0.17),
        (Stage::Wallpaper, ready * 0.42),
        (Stage::Surfaces, ready * 0.75),
        (Stage::Ready, ready),
    ] {
        if elapsed >= event {
            startup.advance(stage, event);
        }
    }
    startup
}

#[cfg(test)]
#[test]
#[ignore = "samples actual D3D11/DirectWrite startup frames offscreen"]
fn measure_startup_animation_frames() -> Result<()> {
    let folder = std::env::var_os("PRISMGLASS_OPENING_REVIEW")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../artifacts/prismglass-rust-desktop/performance/startup-review")
        });
    fs::create_dir_all(&folder)?;
    let gfx = Graphics::new()?;
    let target = gfx.target(WIDTH, HEIGHT)?;
    let staging = gfx.capture_buffer(&target)?;
    let backdrop = gfx.reference_wallpaper(Theme::Astro)?;
    let mut pixels = Vec::new();
    gfx.paint_reference(&target, Theme::Astro);
    gfx.read_pixels(&target, &staging, &mut pixels)?;
    save_png(
        BufWriter::new(File::create(folder.join("astro-wallpaper.png"))?),
        &pixels,
    )?;
    let wallpaper = gfx.upload_wallpaper(crate::wallpaper::Wallpaper {
        pixels: pixels.clone(),
        width: WIDTH,
        height: HEIGHT,
        transform: [1., 1., 0., 0.],
        border: [0.; 3],
        tile: false,
        origin: "startup performance fixture",
    })?;
    let mut output = BufWriter::new(File::create(folder.join("rust-animation-frames.csv"))?);
    writeln!(output, "frame,scriptTimeMs,submitMs,renderAndReadbackMs")?;
    for index in -8i32..120 {
        let time = index.max(0) as f32 / FPS as f32;
        let shot = scripted_startup(time, 3.4, false).shot(time);
        let start = std::time::Instant::now();
        gfx.draw_cover(&target, &backdrop, Some(&wallpaper), Theme::Astro, shot)?;
        let submitted = start.elapsed().as_secs_f64() * 1000.;
        gfx.read_pixels(&target, &staging, &mut pixels)?;
        let finished = start.elapsed().as_secs_f64() * 1000.;
        if index >= 0 {
            writeln!(
                output,
                "{index},{:.3},{submitted:.6},{finished:.6}",
                time * 1000.
            )?;
        }
    }
    println!(
        "{} · full offscreen startup shader and DirectWrite · {WIDTH}×{HEIGHT} · 120 frames",
        gfx.backend
    );
    Ok(())
}

fn save_png(mut output: impl Write, bgra: &[u8]) -> Result<()> {
    let rgba: Vec<_> = bgra
        .chunks_exact(4)
        .flat_map(|p| [p[2], p[1], p[0], p[3]])
        .collect();
    let mut encoder = png::Encoder::new(&mut output, WIDTH, HEIGHT);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&rgba)?;
    writer.finish()?;
    Ok(())
}

pub fn export(folder: &Path) -> Result<()> {
    fs::create_dir_all(folder)?;
    let gfx = Graphics::new()?;
    let target = gfx.target(WIDTH, HEIGHT)?;
    let staging = gfx.capture_buffer(&target)?;
    let mut readback = Vec::new();
    let desktop = DesktopFrame::new(
        WIDTH,
        HEIGHT,
        96,
        &DockSettings::default(),
        "17:25".to_owned(),
        None,
        0.,
        None,
    );
    println!(
        "{} with Direct2D and DirectWrite ({WIDTH} × {HEIGHT})",
        gfx.backend
    );
    for (name, theme) in [("sky", Theme::Sky), ("astro", Theme::Astro)] {
        let wallpaper = gfx.reference_wallpaper(theme)?;
        gfx.paint_reference(&target, theme);
        gfx.read_pixels(&target, &staging, &mut readback)?;
        save_png(
            BufWriter::new(File::create(folder.join(format!("{name}-wallpaper.png")))?),
            &readback,
        )?;
        let render = |elapsed, ready, reduced, pixels: &mut Vec<u8>| {
            gfx.draw(
                &target,
                &wallpaper,
                None,
                theme,
                scripted_startup(elapsed, ready, reduced).shot(elapsed),
                &desktop,
            )?;
            gfx.read_pixels(&target, &staging, pixels)
        };
        for (key, time, reduced) in [
            ("near", 0.045, false),
            ("waiting", 3.35, false),
            ("handoff", 3.61, false),
            ("desktop", 4.05, false),
            ("reduced-motion", 0.045, true),
        ] {
            render(time, 3.4, reduced, &mut readback)?;
            if readback.chunks_exact(4).any(|pixel| pixel[3] != 255) {
                return Err(format!("{name} {key} contains unpainted pixels").into());
            }
            let path = folder.join(format!("{name}-{key}.png"));
            save_png(BufWriter::new(File::create(path)?), &readback)?;
        }
        for (timing, ready) in [("fast", 0.42), ("middle", 1.38), ("slow", 3.40)] {
            let path = folder.join(format!("{name}-{timing}.mp4"));
            let mut process = Command::new("ffmpeg")
                .args([
                    "-nostdin",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-f",
                    "rawvideo",
                    "-pixel_format",
                    "bgra",
                    "-video_size",
                    &format!("{WIDTH}x{HEIGHT}"),
                    "-framerate",
                    &FPS.to_string(),
                    "-i",
                    "pipe:0",
                    "-an",
                    "-c:v",
                    "libx264",
                    "-preset",
                    "fast",
                    "-crf",
                    "19",
                    "-pix_fmt",
                    "yuv420p",
                    "-movflags",
                    "+faststart",
                ])
                .arg(&path)
                .stdin(Stdio::piped())
                .spawn()?;
            let result = (|| -> Result<()> {
                let mut pipe = process.stdin.take().ok_or("Missing ffmpeg stdin")?;
                for frame in 0..((ready + 0.9) * FPS as f32).ceil() as u32 {
                    let elapsed = frame as f32 / FPS as f32;
                    render(elapsed, ready, false, &mut readback)?;
                    pipe.write_all(&readback)?;
                }
                Ok(())
            })();
            let status = process.wait()?;
            result?;
            if !status.success() {
                return Err(format!("ffmpeg could not encode {}", path.display()).into());
            }
            println!("{name} {timing} ready={ready:.2}s");
        }
    }
    Ok(())
}
