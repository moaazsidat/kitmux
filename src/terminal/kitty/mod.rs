//! kitty: its remote control protocol, finding its sockets, and capturing and
//! restoring its tabs.

pub mod capture;
pub mod discover;
pub mod ls;
pub mod rc;
pub mod restore;
pub mod tab;

pub use rc::{Addr, Client};
