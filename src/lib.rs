//! An emulator of the NEC PC-8001, PC-8001mkII and PC-8001mkIISR, and of the PC-8801, which is in progress.
//!
//! [`pc8001::Pc8001`] and [`pc8801::Pc8801`] are whole machines. Their main chips and their peripherals each have
//! a module, and only interact through signals, as on the real machines.

mod bytes;
pub mod calendar;
mod circuits;
pub mod clock;
pub mod cpu;
pub mod crtc;
pub mod disk;
pub mod disk_unit;
pub mod dma;
pub mod fdc;
pub mod fm;
pub mod ieee488;
mod light_pen;
pub mod monitor;
pub mod pc8001;
pub mod pc8801;
pub mod pcg;
pub mod pic;
pub mod pit;
pub mod plotter;
pub mod ppi;
pub mod printer;
pub mod psg;
pub mod serial;
pub mod sound_board;
pub mod speaker;
#[cfg(feature = "state")]
mod state;
pub mod tape;
pub mod usart;

// Test utilities are shared between unit and integration tests. They refer to this crate by its name.
#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod common;
#[cfg(test)]
extern crate self as hacchi;
