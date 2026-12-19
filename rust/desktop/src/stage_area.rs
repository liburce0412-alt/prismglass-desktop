//! Largest unobstructed Stage group work area in physical screen coordinates.
//! Release 2.0.1 StageStrip.OccupiedBounds is empty whenever its HWND is hidden.
type Rect = [i32; 4];

pub(crate) fn available(area: Rect, panel: Option<Rect>) -> Rect {
    let [l,t,r,b] = area;
    let Some([pl, pt, pr, pb]) = panel else { return area };
    if r <= l || b <= t || pr <= pl || pb <= pt { return area; }
    let left = pl.saturating_sub(12).clamp(l, r);
    let right = pr.saturating_add(12).clamp(l, r);
    let top = pt.saturating_sub(12).clamp(t, b);
    let bottom = pb.saturating_add(12).clamp(t, b);
    if left >= right || top >= bottom { return area; }
    let options = [[l,t,left,b],[right,t,r,b],[l,t,r,top],[l,bottom,r,b]];
    // Match C#'s stable First() if two candidate rectangles have equal area.
    options.into_iter().rev().max_by_key(|[l,t,r,b]| {
        (i128::from(*r) - i128::from(*l)) * (i128::from(*b) - i128::from(*t))
    }).unwrap_or(area)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_empty_or_other_display_strip_does_not_reserve_work_area() {
        let work = [-1920,-180,0,860];
        assert_eq!(available(work,None),work);
        assert_eq!(available(work,Some([-800,-20,-800,120])),work);
        assert_eq!(available(work,Some([400,10,642,270])),work);
    }

    #[test]
    fn visible_strip_reclaims_after_hiding_and_preserves_gutter_on_both_sides() {
        let work = [-1920,-180,0,860];
        assert_eq!(available(work,Some([-1912,70,-1670,560])),[-1658,-180,0,860]);
        assert_eq!(available(work,None),work);
        assert_eq!(available(work,Some([-252,70,-10,560])),[-1920,-180,-264,860]);
        assert_eq!(available([0,0,200,200],Some([90,90,110,110])),[0,0,78,200]);
    }
}
