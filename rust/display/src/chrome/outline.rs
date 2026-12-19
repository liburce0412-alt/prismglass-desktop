//! Pixel-center raster of a continuous rounded window. Match the fourth-
//! power curve used by PrismCapsule instead of a circle with abrupt changes
//! in curvature at its joins. Coordinates on the right/bottom are exclusive.

/// One mirrored corner, with integer half-pixel centers. Separate the powers
/// to avoid overflow even for large i32 dimensions.
fn corner_pixel(x: i32, y: i32, r: i32) -> bool {
    let radius = r as u128 * 2;
    let dx = radius.saturating_sub(x as u128 * 2 + 1);
    let dy = radius.saturating_sub(y as u128 * 2 + 1);
    dx.pow(4) <= radius.pow(4) - dy.pow(4)
}

pub(super) fn contains(w: i32, h: i32, r: i32, x: i32, y: i32) -> bool {
    if !(0..w).contains(&x) || !(0..h).contains(&y) {
        return false;
    }
    let r = r.max(0).min(w / 2).min(h / 2);
    let x = x.min(w - 1 - x);
    let y = y.min(h - 1 - y);
    x >= r || y >= r || corner_pixel(x, y, r)
}

/// Sorted, coalesced half-open rectangles as required by ExtCreateRegion.
/// Work is proportional to radius, not to the size of the HWND.
pub(super) fn bands(w: i32, h: i32, r: i32) -> Vec<[i32; 4]> {
    if w <= 0 || h <= 0 {
        return Vec::new();
    }
    fn add(out: &mut Vec<[i32; 4]>, rect: [i32; 4]) {
        if rect[1] >= rect[3] {
            return;
        }
        if let Some(last) = out.last_mut() {
            if last[0] == rect[0] && last[3] == rect[1] {
                last[3] = rect[3];
                return;
            }
        }
        out.push(rect);
    }
    let r = r.max(0).min(w / 2).min(h / 2);
    let mut out = Vec::new();
    let mut inset = r;
    for y in 0..r {
        while inset > 0 && corner_pixel(inset - 1, y, r) {
            inset -= 1;
        }
        add(&mut out, [inset, y, w - inset, y + 1]);
    }
    // Only reflect the clipping bands. The full-width center includes all
    // rows (top or bottom) whose pixel centers lie inside the curve.
    if out.last().is_some_and(|b| b[0] == 0) {
        out.pop();
    }
    let top_count = out.len();
    let flat = out.last().map_or(0, |b| b[3]);
    add(&mut out, [0, flat, w, h - flat]);
    for i in (0..top_count).rev() {
        let [l, t, right, bottom] = out[i];
        add(&mut out, [l, h - bottom, right, h - t]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuous_corners_match_independent_fourth_power_and_all_four_hit_edges() {
        for r in [1, 2, 3, 4, 20, 25, 30, 40, 60] {
            for (w, h) in [
                (2 * r, 2 * r),
                (2 * r + 1, 2 * r + 3),
                (149, 151),
                (1, 3),
                (7, 4),
            ] {
                let actual = bands(w, h, r);
                let mut next_y = 0;
                for [l, t, right, b] in &actual {
                    assert_eq!(*t, next_y);
                    assert!(b > t && right > l && right <= &w && *l >= 0);
                    next_y = *b;
                }
                assert_eq!(next_y, h);
                let effective = r.min(w / 2).min(h / 2) as f64;
                for y in 0..h {
                    for x in 0..w {
                        let dx = (effective - x.min(w - 1 - x) as f64 - 0.5).max(0.0);
                        let dy = (effective - y.min(h - 1 - y) as f64 - 0.5).max(0.0);
                        let expected = dx.powi(4) + dy.powi(4) <= effective.powi(4);
                        let spans = actual
                            .iter()
                            .filter(|[l, t, rr, b]| *l <= x && x < *rr && *t <= y && y < *b)
                            .count();
                        assert_eq!(spans, expected as usize, "{w}x{h}, r={r} ({x},{y})");
                        assert_eq!(contains(w, h, r, x, y), expected);
                    }
                }
                for (x, y) in [(-1, 0), (0, -1), (w, 0), (0, h)] {
                    assert!(!contains(w, h, r, x, y));
                }
            }
        }
        // At nominal 20 DIP, (4,4) lies within the continuous curve,
        // but outside the former circular HWND clip (15.5² * 2 > 20²).
        assert!(contains(160, 100, 20, 4, 4));
        assert!(!contains(160, 100, 20, 0, 0));
        assert!(bands(0, 7, 20).is_empty());
        assert_eq!(bands(6, 7, 0), [[0, 0, 6, 7]]);
    }
}
