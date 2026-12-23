//! How a tab arrives in the strip and leaves it: it wipes open from its left edge, and closes the
//! other way. The other tabs and the new-tab button move on the same spring, so they stay on the
//! wipe's edge and never run into each other.

use rune::{Edge, El, Spring, SpringPair, Transition};

/// Critically damped, so nothing overshoots. Leaving is a little quicker than arriving.
const ENTER: Spring = Spring::new(0.25, 0.0);
const EXIT: Spring = Spring::new(0.2, 0.0);

pub fn tab(tab: El) -> El {
    follower(tab).transition(
        Transition::reveal(Edge::Leading)
            .springs(SpringPair::new(ENTER, EXIT))
            .hold_layout(),
    )
}

/// What moves aside for a tab, such as the new-tab button.
pub fn follower(element: El) -> El {
    element.motion(ENTER)
}
