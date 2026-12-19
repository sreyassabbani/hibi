//! Text counts and outline labels shared by native editor surfaces.
#![forbid(unsafe_code)]

mod outline;
mod word_count;

pub use outline::{OutlineLabel, OutlinePart, outline_label};
pub use word_count::{TextCount, count_text};
