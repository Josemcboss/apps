#![cfg_attr(target_os = "none", no_std)]
#![cfg_attr(target_os = "none", no_main)]

#[cfg(target_os = "none")]
mod digits;
#[cfg(any(test, target_os = "none"))]
mod keyboard;
#[cfg(any(test, target_os = "none"))]
mod manual;
#[cfg(any(test, target_os = "none"))]
mod model;
#[cfg(any(test, target_os = "none"))]
mod offline;
#[cfg(any(test, target_os = "none"))]
mod pair;
#[cfg(any(test, target_os = "none"))]
mod security;
#[cfg(target_os = "none")]
mod watch;

#[cfg(not(target_os = "none"))]
fn main() {}
