//! Turns traces of a local PHP site into ranked findings.
//!
//! [`Trace::from_json`] reads what Jaeger sends and [`Analysis::new`] makes a finished, serialisable result of it.
//! That part is pure and also builds for the browser (`default-features = false`). With the feature `native` there
//! are also [`Docker`] for the running projects, [`Jaeger`] and [`Feed`] for their traces, and [`Pins`] for the
//! pinned requests on disk.

mod analysis;
mod compare;
mod finding;
mod findings;
mod groups;
mod intervals;
pub mod limits;
mod loops;
mod matching;
mod media;
mod model;
mod project;
mod secrets;
mod site;
mod sql;
pub mod texts;
mod trace;
mod tree;

#[cfg(feature = "native")]
mod docker;
#[cfg(feature = "native")]
mod feed;
#[cfg(feature = "native")]
mod http;
#[cfg(feature = "native")]
mod jaeger;
#[cfg(feature = "native")]
mod pins;

pub use analysis::*;
pub use compare::*;
pub use finding::*;
pub use media::Media;
pub use model::NOT_RECORDED;
pub use project::*;
pub use site::*;
pub use sql::shorten;
pub use trace::{Trace, TraceError};
pub use tree::*;

#[cfg(feature = "native")]
pub use docker::{Docker, DockerError};
#[cfg(feature = "native")]
pub use feed::{Arrival, Feed};
#[cfg(feature = "native")]
pub use jaeger::{Finished, Jaeger, JaegerError, Summary};
#[cfg(feature = "native")]
pub use pins::{Pin, PinError, Pins};
