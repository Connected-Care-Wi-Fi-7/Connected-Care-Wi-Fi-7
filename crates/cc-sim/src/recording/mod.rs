//! Versioned JSON Lines recordings of CSI frame streams.
//!
//! A recording's first line is a [`RecordingHeader`]; each later line is one
//! [`cc_core::CsiFrame`] in capture order.

mod format;
mod replay;
mod writer;

pub use format::{
    FORMAT_NAME, FORMAT_VERSION, RecordingError, RecordingHeader, RecordingSource, SourceKind,
};
pub use replay::ReplaySource;
pub use writer::{RecordingWriter, record};
