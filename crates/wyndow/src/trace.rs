//! Trace spans for `wyndow-bench`. Without the `bench` feature every call is
//! empty.

#[cfg(feature = "bench")]
mod enabled {
    use std::sync::OnceLock;

    pub use wyndow_platform::trace::Kind;
    use wyndow_platform::trace::Ring;

    static RING: OnceLock<Option<Ring>> = OnceLock::new();

    pub fn record(kind: Kind, argument: u64) {
        let ring = RING.get_or_init(|| match Ring::open() {
            Ok(ring) => Some(ring),
            Err(error) => {
                log::error!("no trace ring: {error}");
                None
            }
        });
        if let Some(ring) = ring {
            ring.record(kind, argument);
        }
    }
}

#[cfg(feature = "bench")]
pub use enabled::{Kind, record};

#[cfg(not(feature = "bench"))]
mod disabled {
    #[derive(Clone, Copy)]
    pub enum Kind {
        Main,
        LaidOut,
        Hotkey,
        Shown,
        Place,
        Event,
        Go,
        Received,
        Managed,
        SwipeBegin,
        SwipeDrawn,
        SwipeCloned,
    }

    #[inline(always)]
    pub fn record(_: Kind, _: u64) {}
}

#[cfg(not(feature = "bench"))]
pub use disabled::{Kind, record};
