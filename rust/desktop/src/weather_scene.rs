// The same six scenes used by the weather card. Use a single decoded sheet
// across theme changes and keep the city and weather readable on light skies.
use super::*;
use std::sync::OnceLock;

struct Sheet {
    pixels: Vec<u8>,
    width: i32,
    height: i32,
}

fn decode() -> Option<Sheet> {
    let bytes = include_bytes!("../../../src/LiquidDesktop/weather-scenes.png");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut source = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut source).ok()?;
    let stride = match frame.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        _ => return None,
    };
    let (width, height) = (frame.width as usize, frame.height as usize);
    let mut pixels = vec![0u8; width * height * 4];
    for (y, row) in pixels.chunks_exact_mut(width * 4).enumerate() {
        let v = (y % (height / 3)) as f32 / (height / 3) as f32;
        let visible = (164. - 101. * v * v).round() as u16;
        let line = &source[y * width * stride..(y + 1) * width * stride];
        for (out, src) in row.chunks_exact_mut(4).zip(line.chunks_exact(stride)) {
            let tint = |channel: u8, haze: u16| {
                ((channel as u16 * visible + haze * (255 - visible)) / 255) as u8
            };
            out.copy_from_slice(&[tint(src[2], 71), tint(src[1], 38), tint(src[0], 12), 255]);
        }
    }
    Some(Sheet {
        pixels,
        width: width as i32,
        height: height as i32,
    })
}

fn tile(sample: Option<&Forecast>, theme: Theme) -> (i32, i32) {
    match sample.map(|v| v.icon) {
        Some(Icon::Clear | Icon::PartlyCloudy) if sample.and_then(|v| v.is_day) == Some(false) => {
            (1, 2)
        }
        Some(Icon::Clear) => (0, 0),
        Some(Icon::Rain | Icon::Thunderstorm | Icon::Showers) => (0, 1),
        Some(Icon::Snow) => (1, 1),
        Some(Icon::Fog | Icon::Overcast) => (0, 2),
        None if theme == Theme::Astro => (1, 2),
        _ => (1, 0),
    }
}

pub(super) fn paint(view: &View, dc: HDC, area: RECT, x: i32, y: i32) {
    static DECODED: OnceLock<Option<Sheet>> = OnceLock::new();
    let s = view.scale;
    let w = (316. * s).round() as i32;
    let h = (404. * s).round() as i32;
    if x >= w || h <= 0 {
        return;
    }
    let left = area.left - x;
    let top = area.top - y;
    let Some(sheet) = DECODED.get_or_init(decode).as_ref() else {
        paint::gradient(
            dc,
            paint::rect(left, top, w, h),
            [64, 97, 140],
            [25, 53, 86],
        );
        return;
    };
    let (col, row) = tile(
        view.latest.as_ref().and_then(|v| v.forecast.as_ref()),
        view.theme,
    );
    let (tile_w, tile_h) = (sheet.width / 2, sheet.height / 3);
    let crop = tile_h * w / h;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: sheet.width,
            biHeight: -sheet.height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let saved = SaveDC(dc);
        IntersectClipRect(dc, area.left, area.top, area.right, area.bottom);
        SetStretchBltMode(dc, HALFTONE);
        // StretchDIBits counts the source origin from the lower left even
        // with a top-down bitmap. The moon sits near the far right edge.
        let start = if (col, row) == (1, 2) {
            tile_w - crop - 6
        } else {
            (tile_w - crop) / 2
        };
        StretchDIBits(
            dc,
            left,
            top,
            w,
            h,
            col * tile_w + start,
            (2 - row) * tile_h,
            crop,
            tile_h,
            Some(sheet.pixels.as_ptr().cast()),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
        let _ = RestoreDC(dc, saved);
    }
}
