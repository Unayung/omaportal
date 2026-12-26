use omaportal_session::system::awake;
pub(crate) use omaportal_session::system::boottime;
use std::time::Duration;

// Compare two monotonic clocks. NTP steps and manual wall-clock changes
// must not tear down an active stream.
#[derive(Clone, Copy)]
pub(crate) struct Tick {
    boot: Duration,
    awake: Duration,
}

impl Tick {
    pub fn now() -> Self {
        Self {
            boot: boottime(),
            awake: awake(),
        }
    }

    pub fn resumed_since(self, before: Self) -> bool {
        self.boot
            .saturating_sub(before.boot)
            .saturating_sub(self.awake.saturating_sub(before.awake))
            > Duration::from_secs(2)
    }
}

#[test]
fn suspend_vs_slow_render() {
    let t = Tick::now();
    let after = |elapsed, awake| Tick {
        boot: t.boot + Duration::from_secs(elapsed),
        awake: t.awake + Duration::from_secs(awake),
    };
    assert!(after(30, 1).resumed_since(t));
    assert!(!after(30, 30).resumed_since(t));
    assert!(!after(30, 28).resumed_since(t));
}
