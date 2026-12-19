use std::{
    fs::File,
    io::{self, BufReader, Write},
    path::Path,
};

const MAX_PIXELS: u64 = 40_000_000;
const MAX_DIMENSION: u32 = 24_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ink {
    pub color: [u8; 3],
    pub width: i32,
}

impl Default for Ink {
    fn default() -> Self {
        Self {
            color: [255, 0, 0],
            width: 8,
        }
    }
}

impl Ink {
    pub(crate) fn arrow_heads(self, from: Point, to: Point) -> [Point; 2] {
        let angle = f64::from(to.y - from.y).atan2(f64::from(to.x - from.x));
        let length = (f64::from(self.width) * 3.2).max(18.0);
        [angle + 2.55, angle - 2.55].map(|a| Point {
            x: to.x + (a.cos() * length).round() as i32,
            y: to.y + (a.sin() * length).round() as i32,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Region {
    pub fn between(a: Point, b: Point) -> Self {
        Self {
            left: a.x.min(b.x),
            top: a.y.min(b.y),
            right: a.x.max(b.x),
            bottom: a.y.max(b.y),
        }
    }

    fn within(self, width: u32, height: u32) -> Self {
        Self {
            left: self.left.clamp(0, width as i32),
            top: self.top.clamp(0, height as i32),
            right: self.right.clamp(0, width as i32),
            bottom: self.bottom.clamp(0, height as i32),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub(crate) fn byte_len(width: u32, height: u32) -> io::Result<usize> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 || pixels > MAX_PIXELS || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(invalid("图片像素范围超出支持上限"));
    }
    Ok(pixels as usize * 4)
}

impl Image {
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> io::Result<Self> {
        if rgba.len() != byte_len(width, height)? {
            return Err(invalid("像素数据与图片大小不符"));
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    pub fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }
    pub(crate) fn rgba_mut(&mut self) -> &mut [u8] {
        &mut self.rgba
    }

    pub fn open_png(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        if file.metadata()?.len() > MAX_PIXELS * 4 + 1024 * 1024 {
            return Err(invalid("PNG 文件过大"));
        }
        let mut decoder = png::Decoder::new(BufReader::new(file));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().map_err(io::Error::other)?;
        let expected = byte_len(reader.info().width, reader.info().height)?;
        let mut buffer = vec![
            0;
            reader
                .output_buffer_size()
                .filter(|size| *size <= expected)
                .ok_or_else(|| invalid("PNG 数据过大"))?
        ];
        let info = reader.next_frame(&mut buffer).map_err(io::Error::other)?;
        let mut rgba = Vec::with_capacity(expected);
        let bytes = &buffer[..info.buffer_size()];
        match info.color_type {
            png::ColorType::Rgba => rgba.extend_from_slice(bytes),
            png::ColorType::Rgb => {
                for pixel in bytes.chunks_exact(3) {
                    rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
                }
            }
            png::ColorType::GrayscaleAlpha => {
                for pixel in bytes.chunks_exact(2) {
                    rgba.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]);
                }
            }
            png::ColorType::Grayscale => {
                for &pixel in bytes {
                    rgba.extend_from_slice(&[pixel, pixel, pixel, 255]);
                }
            }
            png::ColorType::Indexed => return Err(invalid("无法解码索引 PNG")),
        }
        Self::from_rgba(info.width, info.height, rgba)
    }

    pub fn write_png(&self, writer: impl Write) -> io::Result<()> {
        let mut encoder = png::Encoder::new(writer, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(io::Error::other)?;
        writer
            .write_image_data(&self.rgba)
            .map_err(io::Error::other)?;
        writer.finish().map_err(io::Error::other)
    }

    pub fn crop(&self, region: Region) -> io::Result<Self> {
        let r = region.within(self.width, self.height);
        let width = (r.right - r.left)
            .try_into()
            .map_err(|_| invalid("无效的截图区域"))?;
        let height = (r.bottom - r.top)
            .try_into()
            .map_err(|_| invalid("无效的截图区域"))?;
        let mut cropped = Vec::with_capacity(byte_len(width, height)?);
        for y in r.top..r.bottom {
            let start = (y as usize * self.width as usize + r.left as usize) * 4;
            cropped.extend_from_slice(&self.rgba[start..start + width as usize * 4]);
        }
        Self::from_rgba(width, height, cropped)
    }

    pub(crate) fn preview(&self, bound_w: u32, bound_h: u32) -> Self {
        let factor = (bound_w as f64 / self.width as f64)
            .min(bound_h as f64 / self.height as f64)
            .min(1.0);
        let width = (self.width as f64 * factor).round().max(1.0) as u32;
        let height = (self.height as f64 * factor).round().max(1.0) as u32;
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let i = ((y * self.height / height) as usize * self.width as usize
                    + (x * self.width / width) as usize)
                    * 4;
                rgba.extend_from_slice(&self.rgba[i..i + 4]);
            }
        }
        Self {
            width,
            height,
            rgba,
        }
    }

    fn clamped(&self, point: Point) -> Point {
        Point {
            x: point.x.clamp(0, self.width as i32 - 1),
            y: point.y.clamp(0, self.height as i32 - 1),
        }
    }

    fn ink(&mut self, x: i32, y: i32, color: [u8; 3]) {
        if x >= 0 && y >= 0 && x < self.width as i32 && y < self.height as i32 {
            let i = (y as usize * self.width as usize + x as usize) * 4;
            self.rgba[i..i + 3].copy_from_slice(&color);
            self.rgba[i + 3] = 255;
        }
    }

    fn line(&mut self, from: Point, to: Point, ink: Ink) {
        let Point { mut x, mut y } = from;
        let radius = ink.width / 2;
        let dx = (to.x - x).abs();
        let dy = -(to.y - y).abs();
        let mut error = dx + dy;
        let sx = if x < to.x { 1 } else { -1 };
        let sy = if y < to.y { 1 } else { -1 };
        loop {
            for py in -radius..radius {
                for px in -radius..radius {
                    if (2 * px + 1).pow(2) + (2 * py + 1).pow(2) <= ink.width.pow(2) {
                        self.ink(x + px, y + py, ink.color);
                    }
                }
            }
            if x == to.x && y == to.y {
                break;
            }
            let step = 2 * error;
            if step >= dy {
                error += dy;
                x += sx;
            }
            if step <= dx {
                error += dx;
                y += sy;
            }
        }
    }

    fn rectangle(&mut self, region: Region, ink: Ink) {
        let r = region.within(self.width, self.height);
        let tl = Point {
            x: r.left,
            y: r.top,
        };
        let tr = Point {
            x: r.right,
            y: r.top,
        };
        let bl = Point {
            x: r.left,
            y: r.bottom,
        };
        let br = Point {
            x: r.right,
            y: r.bottom,
        };
        for (start, end) in [(tl, tr), (tr, br), (br, bl), (bl, tl)] {
            self.line(start, end, ink);
        }
    }

    fn arrow(&mut self, from: Point, to: Point, ink: Ink) {
        let from = self.clamped(from);
        let to = self.clamped(to);
        self.line(from, to, ink);
        for head in ink.arrow_heads(from, to) {
            self.line(to, head, ink);
        }
    }

    fn mosaic(&mut self, region: Region) {
        let r = region.within(self.width, self.height);
        for by in (r.top..r.bottom).step_by(16) {
            for bx in (r.left..r.right).step_by(16) {
                let bottom = (by + 16).min(r.bottom);
                let right = (bx + 16).min(r.right);
                let mut channels = [0u32; 4];
                for y in by..bottom {
                    for x in bx..right {
                        let i = (y as usize * self.width as usize + x as usize) * 4;
                        for (sum, item) in channels.iter_mut().zip(&self.rgba[i..i + 4]) {
                            *sum += u32::from(*item);
                        }
                    }
                }
                let count = ((bottom - by) * (right - bx)) as u32;
                let pixel = channels.map(|sum| (sum / count) as u8);
                for y in by..bottom {
                    for x in bx..right {
                        let i = (y as usize * self.width as usize + x as usize) * 4;
                        self.rgba[i..i + 4].copy_from_slice(&pixel);
                    }
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Annotation {
    Arrow(Point, Point),
    Rectangle(Region),
    Mosaic(Region),
    Text(Point, String),
}

pub type RasterizeText = fn(&mut Image, Point, &str) -> io::Result<()>;

pub struct Editor {
    original: Image,
    marks: Vec<(Annotation, Ink)>,
    applied: usize,
}

impl Editor {
    pub fn new(original: Image) -> Self {
        Self {
            original,
            marks: Vec::new(),
            applied: 0,
        }
    }

    pub fn add(&mut self, mark: Annotation) {
        self.add_styled(mark, Ink::default());
    }

    pub(crate) fn add_styled(&mut self, mark: Annotation, ink: Ink) {
        self.marks.truncate(self.applied);
        self.marks.push((mark, ink));
        self.applied = self.marks.len();
    }

    pub fn can_undo(&self) -> bool {
        self.applied > 0
    }

    pub fn can_redo(&self) -> bool {
        self.applied < self.marks.len()
    }

    pub fn undo(&mut self) {
        self.applied = self.applied.saturating_sub(1);
    }
    pub fn redo(&mut self) {
        self.applied = (self.applied + 1).min(self.marks.len());
    }

    pub fn render(&self, text: RasterizeText) -> io::Result<Image> {
        self.render_styled(|image, point, label, _| text(image, point, label))
    }

    pub(crate) fn render_styled(
        &self,
        mut text: impl FnMut(&mut Image, Point, &str, [u8; 3]) -> io::Result<()>,
    ) -> io::Result<Image> {
        let mut out = self.original.clone();
        for (mark, ink) in &self.marks[..self.applied] {
            match mark {
                Annotation::Rectangle(region) => out.rectangle(*region, *ink),
                Annotation::Arrow(start, end) => out.arrow(*start, *end, *ink),
                Annotation::Mosaic(region) => out.mosaic(*region),
                Annotation::Text(point, message) => text(&mut out, *point, message, ink.color)?,
            }
        }
        Ok(out)
    }
}
