//! The registers of the 8257.

/// The pair of registers that describes the block transferred by a DMA channel.
#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct Channel {
    /// The memory address of the next DMA cycle.
    pub address: u16,
    /// The number of DMA cycles left in the block minus one in bits 0-13, and the cycle type in bits 14-15.
    pub terminal_count: u16,
}

impl Channel {
    /// The bits that hold the number of DMA cycles left in the block minus one.
    const COUNT_MASK: u16 = 0x3FFF;
    /// Selects DMA write cycles, which transfer data from a peripheral to memory.
    const WRITE_MASK: u16 = 0x4000;
    /// Selects DMA read cycles, which transfer data from memory to a peripheral.
    const READ_MASK: u16 = 0x8000;

    pub fn count(&self) -> u16 {
        self.terminal_count & Self::COUNT_MASK
    }

    pub fn is_read(&self) -> bool {
        self.terminal_count & Self::READ_MASK != 0
    }

    pub fn is_write(&self) -> bool {
        self.terminal_count & Self::WRITE_MASK != 0
    }

    /// Returns whether the channel runs DMA verify cycles, which do not transfer any data.
    pub fn is_verify(&self) -> bool {
        !self.is_read() && !self.is_write()
    }

    /// Moves on to the next DMA cycle of the block. The count wraps around within its 14 bits after the last one,
    /// as "these two bits [the cycle type] are not modified during a DMA cycle" (Intel, p. 5-71).
    pub fn advance(&mut self) {
        let cycle_type = self.terminal_count & !Self::COUNT_MASK;
        let count = self.terminal_count.wrapping_sub(1) & Self::COUNT_MASK;

        self.address = self.address.wrapping_add(1);
        self.terminal_count = cycle_type | count;
    }
}

/// The mode set register, which enables the channels and the options of the chip.
#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct Mode(pub u8);

impl Mode {
    const ROTATING_PRIORITY: u8 = 1 << 4;
    const EXTENDED_WRITE: u8 = 1 << 5;
    const TC_STOP: u8 = 1 << 6;
    const AUTO_LOAD: u8 = 1 << 7;

    /// Returns whether a channel is enabled, according to the bit of the same number.
    pub fn enables(self, channel: usize) -> bool {
        self.0 & (1 << channel) != 0
    }

    pub fn disable(&mut self, channel: usize) {
        self.0 &= !(1 << channel);
    }

    pub fn rotating_priority(self) -> bool {
        self.0 & Self::ROTATING_PRIORITY != 0
    }

    pub fn extended_write(self) -> bool {
        self.0 & Self::EXTENDED_WRITE != 0
    }

    pub fn tc_stop(self) -> bool {
        self.0 & Self::TC_STOP != 0
    }

    pub fn auto_load(self) -> bool {
        self.0 & Self::AUTO_LOAD != 0
    }
}

/// The status register.
#[derive(Clone, Copy, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct Status(pub u8);

impl Status {
    const TERMINAL_COUNTS: u8 = 0b1111;
    const UPDATE: u8 = 1 << 4;

    /// Records that a channel reached its terminal count, in the bit of the same number.
    pub fn set_terminal_count(&mut self, channel: usize) {
        self.0 |= 1 << channel;
    }

    pub fn clear_terminal_counts(&mut self) {
        self.0 &= !Self::TERMINAL_COUNTS;
    }

    /// Returns the update flag, which is set while channel 2 waits to be loaded with the registers of channel 3.
    pub fn update(self) -> bool {
        self.0 & Self::UPDATE != 0
    }

    pub fn set_update(&mut self, value: bool) {
        self.0 = self.0 & !Self::UPDATE | if value { Self::UPDATE } else { 0 };
    }
}
