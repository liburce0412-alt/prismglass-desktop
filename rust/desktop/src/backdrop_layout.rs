//! Choose a physical monitor for an owned backdrop, never a primary-screen
//! default merely because a popup midpoint lies outside all displayed pixels.

pub(crate) fn source_monitor(
    bounds: [i32; 4],
    monitors: impl IntoIterator<Item = [i32; 4]>,
) -> Option<usize> {
    let [left, top, right, bottom] = bounds.map(i64::from);
    if left >= right || top >= bottom {
        return None;
    }
    monitors.into_iter().enumerate().filter_map(|(index, r)| {
        let [x0, y0, x1, y1] = r.map(i64::from);
        let w = right.min(x1) - left.max(x0);
        let h = bottom.min(y1) - top.max(y0);
        if w <= 0 || h <= 0 {
            return None;
        }
        // Compare the exact doubled midpoint, including negative half pixels.
        let center = (2 * x0..2 * x1).contains(&(left + right))
            && (2 * y0..2 * y1).contains(&(top + bottom));
        // For an equal mid-gap overlap, choose by spatial position, not by
        // enumeration order, which may change while a display is reconfigured.
        Some((index, (w as u64 * h as u64, center, -x0, -y0, -x1, -y1)))
    }).max_by_key(|(_, rank)| *rank).map(|(index, _)| index)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEFT: [i32; 4] = [-2400, -160, -800, 740];
    const MAIN: [i32; 4] = [0, 0, 1920, 1080];

    #[test]
    fn a_mid_gap_window_uses_its_visible_monitor_not_primary() {
        let popup = [-1100, -100, -400, 400];
        assert_eq!(source_monitor(popup, [MAIN, LEFT]), Some(1));
        assert_eq!(source_monitor(popup, [LEFT, MAIN]), Some(0));
        let partly_on_primary = [-1100, -100, 12, 400];
        assert_eq!(source_monitor(partly_on_primary, [MAIN, LEFT]), Some(1));
        assert_eq!(source_monitor([-900, 10, 420, 410], [MAIN, LEFT]), Some(0));
    }

    #[test]
    fn edges_empty_surfaces_and_equal_overlaps_do_not_leak_a_source() {
        assert_eq!(source_monitor([-800, 20, 0, 500], [MAIN, LEFT]), None);
        assert_eq!(source_monitor([-800, 20, -800, 500], [MAIN, LEFT]), None);
        assert_eq!(source_monitor([0, 20, 1, 500], [LEFT, MAIN]), Some(1));
        let tie = [-1000, 20, 200, 520];
        assert_eq!(source_monitor(tie, [LEFT, MAIN]), Some(0));
        assert_eq!(source_monitor(tie, [MAIN, LEFT]), Some(1));
        let adjacent_left = [-1280, 0, 0, 720];
        assert_eq!(source_monitor([-28, 0, 28, 49], [adjacent_left, MAIN]), Some(1));
    }
}
