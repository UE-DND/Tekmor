pub mod devices;
pub mod flash;
pub mod hardware_confirmation;
pub mod option_bytes;
pub mod project;
pub mod workspace_view;

pub mod serial;
pub mod settings;
pub mod sidebar;
pub mod status_bar;
pub mod title_bar;
pub mod tool_log;
pub mod toolchains;

use gpui_kit::{Context, Window};
use std::time::Instant;

struct PanelAnimation {
    visible: bool,
    transition: Option<(Instant, f32)>,
}

impl PanelAnimation {
    const fn new(visible: bool) -> Self {
        Self {
            visible,
            transition: None,
        }
    }

    fn fraction<T: 'static>(
        &mut self,
        visible: bool,
        window: &mut Window,
        cx: &Context<'_, T>,
    ) -> f32 {
        if cx.reduce_motion() {
            self.visible = visible;
            self.transition = None;
            return f32::from(visible);
        }
        let now = Instant::now();
        let target = f32::from(self.visible);
        let mut fraction = target;
        if let Some((start, from)) = self.transition {
            let t = now.duration_since(start).as_secs_f32() / 0.2;
            if t >= 1. {
                self.transition = None;
            } else {
                fraction = ((target - from) * t * t).mul_add(2_f32.mul_add(-t, 3.), from);
            }
        }
        if self.visible != visible {
            self.visible = visible;
            self.transition = Some((now, fraction));
        }
        if self.transition.is_some() {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        fraction
    }
}
