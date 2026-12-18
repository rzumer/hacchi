//! A minimal system that connects a CPU to 64 KB of memory and 256 I/O ports.

// Not every test needs all of the functionality.
#![allow(dead_code)]

pub mod zx_spectrum;

use hacchi::cpu::{io::PinSet, Z80};
use std::ops::{Deref, DerefMut};

/// Memory that spans the whole address space.
pub struct Memory(Vec<u8>);

impl Memory {
    pub fn read_byte(&self, address: u16) -> u8 {
        self.0[address as usize]
    }

    pub fn write_byte(&mut self, address: u16, value: u8) {
        self.0[address as usize] = value;
    }
}

impl Default for Memory {
    fn default() -> Self {
        Memory(vec![0; 0x10000])
    }
}

impl Deref for Memory {
    type Target = [u8];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Memory {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

/// The devices that are connected to the CPU.
pub struct Bus<'a> {
    pub memory: Memory,
    /// The size of the area at the beginning of memory that the CPU cannot write to. It is empty by default.
    pub rom_size: u16,
    /// The last value read from or written to each port. Only the lower half of the port address is decoded.
    pub ports: [u8; 0x100],
    /// The number of clock edges elapsed.
    pub elapsed_edges: usize,
    /// An additional device that is given access to the CPU pins after every clock edge.
    pub device: Box<dyn FnMut(&PinSet) + 'a>,
}

impl Bus<'_> {
    /// Responds to memory and I/O requests. This must be called after every clock edge.
    pub fn update(&mut self, pins: &PinSet) {
        let address = pins.address.get();
        let port = address as usize & 0xFF;
        self.elapsed_edges += 1;

        if pins.mreq.get() && pins.rd.get() {
            pins.data.set(self.memory.read_byte(address));
        } else if pins.mreq.get() && pins.wr.get() {
            if address >= self.rom_size {
                self.memory.write_byte(address, pins.data.get());
            }
        } else if pins.iorq.get() && pins.rd.get() {
            pins.data.set(self.ports[port]);
        } else if pins.iorq.get() && pins.wr.get() {
            self.ports[port] = pins.data.get();
        }

        (self.device)(pins);
    }

    /// Returns the number of clock cycles elapsed.
    pub fn elapsed_cycles(&self) -> usize {
        assert_eq!(0, self.elapsed_edges % 2);
        self.elapsed_edges / 2
    }
}

impl Default for Bus<'_> {
    fn default() -> Self {
        Bus {
            memory: Default::default(),
            rom_size: 0,
            ports: [0; 0x100],
            elapsed_edges: 0,
            device: Box::new(|_| {}),
        }
    }
}

/// A system that can be used as if it were a CPU with its own memory and ports.
#[derive(Default)]
pub struct System<'a> {
    pub cpu: Z80,
    pub bus: Bus<'a>,
}

impl System<'_> {
    /// Runs a single instruction or interrupt response to completion.
    pub fn step(&mut self) {
        self.cpu.step(|pins| self.bus.update(pins));
    }
}

impl Deref for System<'_> {
    type Target = Z80;

    fn deref(&self) -> &Self::Target {
        &self.cpu
    }
}

impl DerefMut for System<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.cpu
    }
}
