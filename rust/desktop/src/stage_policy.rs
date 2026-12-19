/// Stable Win32 WS_MINIMIZEBOX style bit. The native adapter checks this
/// against the live HWND before grouping or changing an enrolled window.
pub(crate) const MINIMIZE_BOX: u32 = 0x0002_0000;

pub(crate) fn can_stage(style: u32) -> bool {
    style & MINIMIZE_BOX == MINIMIZE_BOX
}

/// A split requests the previous standalone placement for one completed
/// layout. Afterward a same-monitor move/resize should use live placement
/// rather than replaying the old pre-split geometry on each activation.
#[derive(Default)]
pub(crate) struct StandaloneLayout(bool);

impl StandaloneLayout {
    pub(crate) const fn pending() -> Self {
        Self(true)
    }

    pub(crate) fn saved<T>(&self, placement: T) -> Option<T> {
        self.0.then_some(placement)
    }

    pub(crate) fn finish(&mut self, applied: bool) {
        if applied {
            self.0 = false;
        }
    }
}

/// Release 2.0.1 restores the standalone placement for both halves when
/// detaching a member from a pair. A different singleton on the same screen
/// must not start using a historical placement as a result of this split.
pub(crate) fn detach_members(
    members: &mut Vec<isize>,
    selected: &[isize],
    standalone: &mut StandaloneLayout,
) {
    let before = members.len();
    members.retain(|key| !selected.contains(key));
    if before > 1 && members.len() == 1 {
        *standalone = StandaloneLayout::pending();
    }
}

/// Only an open Stage session may scan or switch. An app discovered on the
/// current scan cannot move by enrollment alone; later focus changes of
/// already enrolled apps may use the existing automatic Stage switch.
#[derive(Default)]
pub(crate) struct Session {
    pub(crate) open: bool,
    previous_front: Option<isize>,
}

impl Session {
    pub(crate) fn begin(&mut self) {
        self.open = true;
    }

    pub(crate) fn end(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn foreground_switch(&mut self, front: isize, known: bool, forced: bool) -> bool {
        if !self.open {
            return false;
        }
        let previous = self.previous_front.replace(front);
        !forced && known && previous.is_some_and(|last| last != front)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitting_marks_only_a_newly_single_survivor_for_standalone_placement() {
        for (members, selected, previous, expected, use_saved) in [
            (vec![1, 2], vec![2, 2], false, vec![1], true),
            (vec![1, 2, 3], vec![2, 1], false, vec![3], true),
            (vec![1, 2, 3], vec![1], false, vec![2, 3], false),
            (vec![1, 2], vec![1, 2], false, vec![], false),
            (vec![8], vec![2], false, vec![8], false),
            (vec![8], vec![2], true, vec![8], true),
        ] {
            let (mut group, mut saved) = (members, StandaloneLayout(previous));
            detach_members(&mut group, &selected, &mut saved);
            assert_eq!((group, saved.0), (expected, use_saved));
        }
    }

    #[test]
    fn completed_split_uses_manually_changed_placement_on_next_activation() {
        let before_merge = [100, 100, 320, 250];
        let tiled = [55, 52, 399, 332];
        let manually_changed = [260, 192, 581, 391];

        let mut standalone = StandaloneLayout::pending();
        assert_eq!(standalone.saved(before_merge).unwrap_or(tiled), before_merge);
        standalone.finish(false); // Interrupted/preserved: no new bounds applied.
        assert_eq!(standalone.saved(before_merge).unwrap_or(tiled), before_merge);
        standalone.finish(true);
        assert_eq!(
            standalone.saved(before_merge).unwrap_or(manually_changed),
            manually_changed,
        );
    }

    #[test]
    fn closed_sessions_and_new_app_enrollment_never_switch_the_foreground() {
        let mut session = Session::default();
        assert!(!session.foreground_switch(1, true, false));
        session.begin();
        assert!(!session.foreground_switch(1, true, true));
        assert!(!session.foreground_switch(2, false, false));
        assert!(!session.foreground_switch(2, true, false));
        assert!(session.foreground_switch(1, true, false));
        session.end();
        assert!(!session.foreground_switch(2, true, false));
        session.begin();
        assert!(!session.foreground_switch(2, true, false));
    }

    #[test]
    fn only_the_minimize_box_bit_makes_a_window_eligible() {
        const CAPTION: u32 = 0x00C0_0000;
        const SYSTEM_MENU: u32 = 0x0008_0000;
        const THICK_FRAME: u32 = 0x0004_0000;
        const MAXIMIZE_BOX: u32 = 0x0001_0000;
        let normal = CAPTION | SYSTEM_MENU | THICK_FRAME;
        assert!(!can_stage(0));
        assert!(!can_stage(normal));
        assert!(!can_stage(normal | MAXIMIZE_BOX));
        assert!(can_stage(normal | MINIMIZE_BOX));
        assert!(can_stage(normal | MAXIMIZE_BOX | MINIMIZE_BOX));
    }
}
