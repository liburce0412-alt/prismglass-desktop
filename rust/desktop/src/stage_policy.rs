/// Stable Win32 WS_MINIMIZEBOX style bit. The native adapter checks this
/// against the live HWND before grouping or changing an enrolled window.
pub(crate) const MINIMIZE_BOX: u32 = 0x0002_0000;

pub(crate) fn can_stage(style: u32) -> bool {
    style & MINIMIZE_BOX == MINIMIZE_BOX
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
