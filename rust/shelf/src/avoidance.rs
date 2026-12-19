/// All three input values are physical pixels in the same monitor's coordinate
/// space. The top is signed: a monitor above the primary can be entirely negative.
pub(crate) fn shelf_top(area_top: i32, occupied_bottom: i32, gap: i32) -> i32 {
    if occupied_bottom <= area_top {
        area_top
    } else {
        occupied_bottom.saturating_add(gap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_rail_reservations_keep_the_reveal_position_and_the_scaled_gap() {
        assert_eq!(shelf_top(-900, -901, 12), -900);
        assert_eq!(shelf_top(-900, -900, 12), -900);
        assert_eq!(shelf_top(-900, -830, 12), -818);
        assert_eq!(shelf_top(-900, -470, 12), -458);
        assert_eq!(shelf_top(200, 206, 8), 214);
        assert_eq!(shelf_top(200, i32::MAX - 4, 8), i32::MAX);
    }
}
