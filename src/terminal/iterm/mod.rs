//! iTerm2: querying and creating its windows, tabs, and split panes through
//! its scripting interface (JXA via `osascript`), and setting tab titles
//! through its API socket. macOS only; elsewhere every call fails.

pub mod api;
pub mod capture;
pub mod client;
pub mod infer;
pub mod ls;
pub mod restore;
pub mod tab;

pub use client::Client;
