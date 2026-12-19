//! Isolated packaged-preview fixture. Exercise actual Dock geometry without
//! depending on any of the installed profile's pins or menu-only actions.
use crate::dock::{Edge, Layout, Rect, Slot};

const FIXTURE_DOCK_MARGIN: u32 = 18;

pub(crate) fn layout(width: u32, height: u32, dpi: u32) -> Option<Layout> {
    Layout::for_desktop(
        Rect { left: 0., top: 0., right: f64::from(width), bottom: f64::from(height) },
        Edge::Bottom,
        dpi,
        FIXTURE_DOCK_MARGIN,
        48,
        &[true],
    )
}

pub(crate) fn client_center(slot: &Slot) -> Option<(i16, i16)> {
    let signed_coord = |value: f64| {
        let value = value.round();
        (value.is_finite() && (0.0..=f64::from(i16::MAX)).contains(&value)).then_some(value as i16)
    };
    let x = signed_coord((slot.icon.left + slot.icon.right) * 0.5)?;
    let y = signed_coord((slot.icon.top + slot.icon.bottom) * 0.5)?;
    slot.hit.contains(f64::from(x), f64::from(y)).then_some((x, y))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Replay {
    FirstPresentation,
    OwnPress((i16, i16)),
    OwnRelease((i16, i16)),
    SecondPresentation,
    Complete,
}

impl Replay {
    pub(crate) fn owned_press(&mut self, x: f64, y: f64) -> bool {
        if let Self::OwnPress((left, top)) = *self {
            if (x, y) == (f64::from(left), f64::from(top)) {
                *self = Self::OwnRelease((left, top));
                return true;
            }
        }
        false
    }

    pub(crate) fn owned_release(&mut self, x: f64, y: f64) -> bool {
        if let Self::OwnRelease((left, top)) = *self {
            if (x, y) == (f64::from(left), f64::from(top)) {
                *self = Self::SecondPresentation;
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verified_replay_slot_is_hittable_in_real_signed_win32_client_coordinates() {
        for dpi in [96, 120, 144, 192] {
            let slots = layout(1070, 610, dpi).unwrap().slots(None, 0.);
            assert_eq!(slots.len(), 1);
            let (x, y) = client_center(&slots[0]).unwrap();
            assert!(slots[0].hit.contains(f64::from(x), f64::from(y)));
            assert!((0..1070).contains(&x) && (0..610).contains(&y));
        }
        assert!(layout(0, 0, 96).is_none());
    }

    #[test]
    fn no_second_presentation_before_the_exact_owned_press_and_release() {
        let (x, y) = (321, 444);
        let mut phase = Replay::FirstPresentation;
        assert!(!phase.owned_press(f64::from(x), f64::from(y)));
        phase = Replay::OwnPress((x, y));
        assert!(!phase.owned_release(f64::from(x), f64::from(y)));
        assert!(!phase.owned_press(f64::from(x - 1), f64::from(y)));
        assert!(phase.owned_press(f64::from(x), f64::from(y)));
        assert!(!phase.owned_release(f64::from(x), f64::from(y + 1)));
        assert!(phase.owned_release(f64::from(x), f64::from(y)));
        assert_eq!(phase, Replay::SecondPresentation);
        phase = Replay::Complete;
        assert!(!phase.owned_release(f64::from(x), f64::from(y)));
    }
}
