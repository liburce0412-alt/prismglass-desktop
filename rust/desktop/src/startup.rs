#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Theme {
    Sky,
    Astro,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    Host,
    Graphics,
    Wallpaper,
    Surfaces,
    Ready,
}

impl Stage {
    pub fn display(self) -> (u32, &'static str) {
        match self {
            Self::Host => (12, "正在准备桌面"),
            Self::Graphics => (34, "图形已就绪"),
            Self::Wallpaper => (63, "壁纸已就绪"),
            Self::Surfaces => (86, "正在确认桌面呈现"),
            Self::Ready => (100, "桌面已就绪"),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Shot {
    pub center: [f32; 2],
    pub axes: [f32; 2],
    pub roll: f32,
    pub handoff: f32,
    pub writing: f32,
    pub wish: f32,
    pub glint_angle: f32,
    pub stage: Stage,
}

pub struct Startup {
    stage: Stage,
    ready_at: Option<f32>,
    reduced_motion: bool,
}

pub const HANDOFF_SECONDS: f32 = 0.56;
pub const WAIT_CENTER: [f32; 2] = [0.268, -0.24];
pub const WAIT_AXES: [f32; 2] = [0.69, 0.19];
pub const WAIT_ROLL: f32 = -0.37;
pub const PEN_ANGLE: f32 = 3.15;

// The 108-degree calligraphy gradient from the original welcome page.
pub const WISH_INK: [(f32, [u8; 3]); 5] = [
    (0.08, [255, 252, 244]),
    (0.37, [255, 226, 166]),
    (0.60, [189, 229, 243]),
    (0.76, [237, 207, 237]),
    (0.95, [255, 244, 215]),
];

pub fn wish_ink_at(position: f32) -> [u8; 3] {
    let hi = WISH_INK.partition_point(|(t, _)| *t < position);
    if hi == 0 {
        return WISH_INK[0].1;
    }
    if hi == WISH_INK.len() {
        return WISH_INK[hi - 1].1;
    }
    let (a, left) = WISH_INK[hi - 1];
    let (b, right) = WISH_INK[hi];
    let f = (position - a) / (b - a);
    std::array::from_fn(|i| mix(f32::from(left[i]), f32::from(right[i]), f).round() as u8)
}

pub fn rim_point(center: [f32; 2], axes: [f32; 2], roll: f32, angle: f32) -> [f32; 2] {
    let (sine, cosine) = roll.sin_cos();
    let x = axes[0] * angle.cos();
    let y = axes[1] * angle.sin();
    [
        center[0] + cosine * x - sine * y,
        center[1] + sine * x + cosine * y,
    ]
}

pub fn ease(from: f32, to: f32, time: f32) -> f32 {
    let x = ((time - from) / (to - from)).clamp(0., 1.);
    x * x * (3. - 2. * x)
}

fn mix(from: f32, to: f32, amount: f32) -> f32 {
    from + (to - from) * amount
}

impl Startup {
    pub fn new(reduced_motion: bool) -> Self {
        Self {
            stage: Stage::Host,
            ready_at: None,
            reduced_motion,
        }
    }

    pub fn advance(&mut self, stage: Stage, elapsed: f32) {
        if stage as u8 != self.stage as u8 + 1 {
            return;
        }
        self.stage = stage;
        if stage == Stage::Ready {
            self.ready_at = Some(elapsed);
        }
    }

    pub fn shot(&self, elapsed: f32) -> Shot {
        let approach = if self.reduced_motion {
            1.
        } else {
            ease(0., 1.26, elapsed)
        };
        let handoff = match self.ready_at {
            Some(_) if self.reduced_motion => 1.,
            Some(ready) => ease(ready, ready + HANDOFF_SECONDS, elapsed),
            None => 0.,
        };
        let finished_text = self.reduced_motion || self.ready_at.is_some();

        // Continue from the moving panel's actual pose, including on a fast start.
        Shot {
            center: [
                mix(0.58, WAIT_CENTER[0], approach) + 2.6 * handoff,
                mix(-0.33, WAIT_CENTER[1], approach) - 0.51 * handoff,
            ],
            axes: [
                mix(1.49, WAIT_AXES[0], approach),
                mix(0.47, WAIT_AXES[1], approach),
            ],
            roll: mix(-0.56, WAIT_ROLL, approach) - 0.19 * handoff,
            handoff,
            writing: if finished_text {
                1.
            } else {
                ease(1.26, 2.44, elapsed)
            },
            wish: if finished_text {
                1.
            } else {
                ease(2.48, 3.30, elapsed)
            },
            glint_angle: mix(3.82, PEN_ANGLE, approach),
            stage: self.stage,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_waits_for_milestones() {
        let mut startup = Startup::new(false);
        startup.advance(Stage::Ready, 0.);
        assert_eq!(startup.shot(90.).stage, Stage::Host);
        for stage in [Stage::Graphics, Stage::Wallpaper, Stage::Surfaces] {
            startup.advance(stage, 1.);
            assert_eq!(startup.shot(90.).stage, stage);
            assert_eq!(startup.shot(90.).handoff, 0.);
        }
    }

    #[test]
    fn early_and_late_ready_keep_the_current_glass_pose() {
        for ready in [0.42, 1.38, 3.40] {
            let mut startup = Startup::new(false);
            for stage in [Stage::Graphics, Stage::Wallpaper, Stage::Surfaces] {
                startup.advance(stage, ready);
            }
            let before = startup.shot(ready);
            startup.advance(Stage::Ready, ready);
            let after = startup.shot(ready);
            assert_eq!(before.center, after.center);
            assert_eq!(before.axes, after.axes);
            assert_eq!(after.stage.display().0, 100);
            assert_eq!(after.writing, 1.);
            assert_eq!(after.wish, 1.);
            assert!(startup.shot(ready + 0.01).handoff > 0.);
            assert_eq!(startup.shot(ready + HANDOFF_SECONDS).handoff, 1.);
        }
    }

    #[test]
    fn reduced_motion_renders_both_lines_and_reveals_immediately() {
        let mut startup = Startup::new(true);
        assert_eq!(startup.shot(0.).writing, 1.);
        assert_eq!(startup.shot(0.).wish, 1.);
        assert_eq!(startup.shot(70.).handoff, 0.);
        for stage in [
            Stage::Graphics,
            Stage::Wallpaper,
            Stage::Surfaces,
            Stage::Ready,
        ] {
            startup.advance(stage, 70.);
        }
        assert_eq!(startup.shot(70.).handoff, 1.);
    }

    #[test]
    fn the_glint_reaches_the_pen_and_wish_follows_english() {
        let startup = Startup::new(false);
        let transfer = startup.shot(1.26);
        assert_eq!(transfer.writing, 0.);
        assert_eq!(
            rim_point(
                transfer.center,
                transfer.axes,
                transfer.roll,
                transfer.glint_angle
            ),
            rim_point(WAIT_CENTER, WAIT_AXES, WAIT_ROLL, PEN_ANGLE)
        );
        assert_eq!(startup.shot(2.43).wish, 0.);
        assert_eq!(startup.shot(2.49).writing, 1.);
    }
}
