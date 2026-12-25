//! What `flatline web` and its page say to each other. For the browser this crate is also the page itself: the UI of
//! the Mac app, with the server as its source.

#[cfg(target_arch = "wasm32")]
mod page;
mod wire;

pub use wire::{Asked, News, Received, Sent};

/// The server closes the connection with this code when the page is of another build. The page then loads itself again.
pub const OTHER_BUILD: u16 = 4001;
