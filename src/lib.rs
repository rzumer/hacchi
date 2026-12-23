mod bytes;
pub mod calendar;
pub mod clock;
pub mod cpu;
pub mod crtc;
pub mod disk;
pub mod disk_unit;
pub mod dma;
pub mod fdc;
pub mod ieee488;
pub mod monitor;
pub mod multimeter;
pub mod pc8001;
pub mod pcg;
pub mod pic;
pub mod pit;
pub mod plotter;
pub mod ppi;
pub mod printer;
pub mod serial;
pub mod speaker;
#[cfg(feature = "state")]
mod state;
pub mod tape;
pub mod usart;

// Test utilities are shared between unit and integration tests.
#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;
#[cfg(test)]
extern crate self as hacchi;
