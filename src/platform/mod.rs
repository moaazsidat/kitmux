//! What tabmux needs to know about processes: from /proc on Linux, and from
//! sysctl and libproc on macOS. Both answer "unknown" (None or empty) rather
//! than failing, since a process can exit between two reads.

mod procargs;
pub mod tty;

#[cfg(not(target_os = "macos"))]
mod linux;
#[cfg(not(target_os = "macos"))]
pub use linux::*;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;
