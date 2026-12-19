use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::{GetDC, GetPixel, ReleaseDC},
    UI::WindowsAndMessaging::{GetWindowRect, WindowFromPoint},
};

use crate::{
    Result,
    graphics::{Graphics, Target},
};

pub struct Baseline {
    points: Vec<POINT>,
    previous: Vec<u32>,
}

fn pixels(points: &[POINT]) -> Vec<u32> {
    unsafe {
        let dc = GetDC(None);
        let values = points
            .iter()
            .map(|point| GetPixel(dc, point.x, point.y).0)
            .collect();
        let _ = ReleaseDC(None, dc);
        values
    }
}

fn near(a: u32, b: u32, tolerance: i32) -> bool {
    a != u32::MAX
        && b != u32::MAX
        && [0, 8, 16].into_iter().all(|shift| {
            let x = ((a >> shift) & 255) as i32;
            let y = ((b >> shift) & 255) as i32;
            (x - y).abs() <= tolerance
        })
}

impl Baseline {
    pub fn new(bounds: RECT) -> Self {
        let mut points = Vec::with_capacity(25);
        for y in [3, 22, 50, 78, 97] {
            for x in [3, 22, 50, 78, 97] {
                points.push(POINT {
                    x: bounds.left + (bounds.right - bounds.left) * x / 100,
                    y: bounds.top + (bounds.bottom - bounds.top) * y / 100,
                });
            }
        }
        let previous = pixels(&points);
        Self { points, previous }
    }

    pub fn mask(&self, render: &Graphics, source: &Target, mask: HWND, bounds: RECT) -> Result<()> {
        let mut actual = RECT::default();
        unsafe {
            GetWindowRect(mask, &mut actual)?;
        }
        if actual != bounds {
            return Err("Startup mask size differs from the display's physical rectangle".into());
        }
        let staging = render.capture_buffer(source)?;
        let mut buffer = Vec::new();
        render.read_pixels(source, &staging, &mut buffer)?;
        let observed = pixels(&self.points);
        let mut agreed = 0;
        let mut covered = 0;
        for (point, observed) in self.points.iter().zip(observed) {
            let column = (point.x - bounds.left) as usize;
            let row = (point.y - bounds.top) as usize;
            let start = (row * source.width as usize + column) * 4;
            let expected = &buffer[start..start + 4];
            if expected[3] != 255 {
                return Err("First mask frame has a transparent sample".into());
            }
            let color = u32::from(expected[2])
                | (u32::from(expected[1]) << 8)
                | (u32::from(expected[0]) << 16);
            agreed += usize::from(near(observed, color, 14));
            covered += usize::from(unsafe { WindowFromPoint(*point) } == mask);
        }
        println!(
            "First frame · physical hit coverage {covered}/25 · screen color agrees with submitted mask at {agreed}/25 samples"
        );
        if covered != self.points.len() {
            return Err("Some physical sample points bypassed the startup mask".into());
        }
        Ok(())
    }

    pub fn restored(&self) {
        let seen = pixels(&self.points);
        let agreement = seen
            .into_iter()
            .zip(&self.previous)
            .filter(|(seen, previous)| near(*seen, **previous, 14))
            .count();
        println!("After reveal · {agreement}/25 screen samples match the pre-start desktop");
    }
}
