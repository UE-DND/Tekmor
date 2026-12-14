/// A snapshot of vertical scroll viewport geometry in content coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollMetrics {
    pub offset_y: f32,
    pub visible_height: f32,
    pub content_height: f32,
}

impl ScrollMetrics {
    /// Creates a scroll geometry snapshot.
    #[must_use]
    pub const fn new(offset_y: f32, visible_height: f32, content_height: f32) -> Self {
        Self {
            offset_y,
            visible_height,
            content_height,
        }
    }

    /// Distance in points from the bottom of the visible viewport to the bottom of the content.
    #[must_use]
    pub fn distance_from_bottom(self) -> f32 {
        (self.content_height - (self.offset_y + self.visible_height)).max(0.0)
    }

    /// Whether the content exceeds the visible viewport height.
    #[must_use]
    pub fn is_overflowing(self) -> bool {
        self.content_height > self.visible_height + 1.0
    }
}

/// Evaluates vertical scroll geometry transitions to decide when console auto-follow should pause
/// on manual upward scrolling or resume after returning to the bottom.
pub struct ConsoleAutoFollow;

impl ConsoleAutoFollow {
    /// Returns an updated follow state when a scroll transition reflects user intent, or `None`
    /// when the current follow state should remain unchanged.
    #[must_use]
    pub fn next_follow_state(
        previous: ScrollMetrics,
        current: ScrollMetrics,
        is_following: bool,
        has_active_search: bool,
    ) -> Option<bool> {
        if !current.is_overflowing()
            || current.visible_height.to_bits() != previous.visible_height.to_bits()
        {
            return None;
        }

        if is_following {
            let scrolled_up = current.offset_y < previous.offset_y;
            let content_did_not_shrink = current.content_height >= previous.content_height - 1.0;
            let away_from_bottom = current.distance_from_bottom() > 24.0;
            if scrolled_up && content_did_not_shrink && away_from_bottom {
                return Some(false);
            }
            return None;
        }

        if has_active_search {
            return None;
        }
        let scrolled_down = current.offset_y > previous.offset_y;
        let reached_bottom = current.distance_from_bottom() <= 12.0;
        if scrolled_down && reached_bottom {
            return Some(true);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pauses_when_scrolling_up_away_from_bottom() {
        let prev = ScrollMetrics::new(500.0, 300.0, 800.0);
        let curr = ScrollMetrics::new(450.0, 300.0, 800.0);
        assert_eq!(
            ConsoleAutoFollow::next_follow_state(prev, curr, true, false),
            Some(false)
        );
    }

    #[test]
    fn resumes_near_bottom_unless_searching() {
        let prev = ScrollMetrics::new(400.0, 300.0, 800.0);
        let curr = ScrollMetrics::new(492.0, 300.0, 800.0);
        assert_eq!(
            ConsoleAutoFollow::next_follow_state(prev, curr, false, false),
            Some(true)
        );
        assert_eq!(
            ConsoleAutoFollow::next_follow_state(prev, curr, false, true),
            None
        );
    }

    #[test]
    fn ignores_viewport_resize_and_non_overflowing_content() {
        let prev = ScrollMetrics::new(100.0, 300.0, 800.0);
        let resized = ScrollMetrics::new(90.0, 320.0, 800.0);
        assert_eq!(
            ConsoleAutoFollow::next_follow_state(prev, resized, true, false),
            None
        );

        let small_prev = ScrollMetrics::new(10.0, 300.0, 200.0);
        let small_curr = ScrollMetrics::new(0.0, 300.0, 200.0);
        assert_eq!(
            ConsoleAutoFollow::next_follow_state(small_prev, small_curr, true, false),
            None
        );
    }
}
