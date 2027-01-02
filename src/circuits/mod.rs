//! The circuits between the main chips of a board, as far as the PC-8001 series and the PC-8801 have similar ones.
//!
//! The emulation of a machine has three parts:
//! - The modules of the main chips, such as [`crate::crtc`] and [`crate::usart`], each emulate a chip according to its
//!   data sheet, from its inputs to its outputs. They do not depend on the machine.
//! - The circuits here surround these chips, and are mostly made of simple logic chips. They generate the clocks and
//!   the reset signal, control the interrupts, and convert signals between the main chips and the connectors. For
//!   example, the USART outputs bits, which [`serial`] turns into the tones of a tape. They include the slots and the
//!   simplest cards.
//! - The board of each machine decodes the addresses that the CPU accesses, and connects the chips and the circuits. It
//!   gives the circuits here the values that depend on the machine. The circuits that only one series has are in the
//!   module of its machine as well, such as the rest of the video circuits that have some parts in [`video`].
//!
//! The numbers of parts and pages are those of the schematic of the PC-8001 (see [`crate::pc8001`]), unless another
//! source is given.

pub mod bus;
pub mod clock;
pub mod disk_port;
pub mod interrupts;
pub mod kanji_rom;
pub mod keyboard;
pub mod printer_port;
pub mod ram_card;
pub mod reset;
pub mod serial;
pub mod slots;
pub mod video;
