//! lanslice — share a folder with every nearby screen.
//!
//! The binary is a thin CLI around two engines:
//! * [`web`] — token-scoped HTTP server with an embedded phone-first web app.
//! * [`quick`] — native Android Quick Share (mDNS + UKEY2 + QR handshake via
//!   the pinned `rqs_lib` engine).

pub mod app;
pub mod cli;
pub mod net;
pub mod qr;
pub mod quick;
pub mod session;
pub mod stats;
pub mod term;
pub mod util;
pub mod web;
