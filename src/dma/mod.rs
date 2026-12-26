//! A clock-edge-precise emulator of the Intel 8257 programmable DMA controller, and its NEC µPD8257 equivalent.
//!
//! It is based on the following documents, which comments refer to by the name of their author:
//! - Intel, "8257/8257-5 Programmable DMA Controller", MCS-85 User's Manual, September 1978, pp. 5-69 to 5-85.
//! - NEC, "µPD8257-5 Programmable DMA Controller", 1981 Microcomputer Catalog, pp. 617 to 624, and "µPD8257
//!   Programmable DMA Controller", 1987 Microcomputer Data Book, Vol. 2, pp. 8-79 to 8-89.
//!
//! Their timing diagrams agree to the clock edge, but only Intel describes the registers. Some corner cases are not
//! covered by any of them, and are noted as such where they arise. The edge that each signal refers to is listed in the
//! A.C. characteristics tables (Intel, pp. 5-82 and 5-83, and NEC, p. 620).
//!
//! The chip never handles the data it transfers. It borrows the system bus from the CPU, then addresses the memory and
//! a peripheral at the same time, so that one of them drives the data bus while the other one reads it. Therefore, it
//! is up to the system to observe the [`Outputs`] of the chip and perform the transfer.
//!
//! The system must call [`I8257::falling_edge`] and [`I8257::rising_edge`] in turn with the levels that inputs had
//! before that clock edge, and make the resulting outputs visible to other components from the next clock edge on.

mod registers;

use registers::*;

/// The channel that is loaded again at the end of a block in auto load mode.
const AUTO_LOAD_TARGET: usize = 2;
/// The channel that holds the parameters of the next block in auto load mode.
const AUTO_LOAD_SOURCE: usize = 3;

/// The address of the mode set register, for writes, and of the status register, for reads. The channel registers are
/// at 0 to 7.
///
/// Intel only says that A3 selects these two registers and that A0-A2 are 0 in that case (p. 5-76). The other addresses
/// are taken to select nothing, as Intel's firmware for the I/O controller of the Intellec Series II requires of A, B,
/// D and F (version 1.5, ROMs 104692-001 to -004). For instance, it takes the chip for an 8237 if address D reads as
/// 0, like the status register after a reset, and it writes 0 to address F after the mode, which would disable every
/// channel. NEC's chip is assumed to be the same.
const GENERAL_REGISTER: u8 = 0b1000;

/// The states of the DMA operation state diagram. Each one lasts a clock cycle, from a falling edge to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum State {
    /// Idle: waits for a DMA request.
    #[default]
    SI,
    /// Waits for the CPU to acknowledge the hold request.
    S0,
    /// Presents the address.
    S1,
    /// Acknowledges the DMA request and activates the read command.
    S2,
    /// Activates the write command.
    S3,
    /// Waits for the memory or the peripheral to be ready.
    SW,
    /// Ends the DMA cycle.
    S4,
}

/// The output pins, which are `true` while they are active. DACK and the read and write commands are active low on the
/// chip.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Outputs {
    /// Hold request (HRQ), which asks the CPU to release the system bus.
    pub hrq: bool,
    /// Address enable (AEN), which is active while the chip is in control of the system bus.
    pub aen: bool,
    /// Address strobe (ADSTB), which tells an external latch to take the upper address byte from the data bus.
    pub adstb: bool,
    /// DMA acknowledge (DACK0-DACK3), which selects the peripheral that takes part in the transfer.
    pub dack: [bool; 4],
    /// Memory read (MEMR), active in DMA read cycles.
    pub memr: bool,
    /// Memory write (MEMW), active in DMA write cycles.
    pub memw: bool,
    /// I/O read (IOR), active in DMA write cycles.
    pub ior: bool,
    /// I/O write (IOW), active in DMA read cycles.
    pub iow: bool,
    /// Terminal count (TC), which signals the last DMA cycle of a block.
    pub tc: bool,
    /// Modulo 128 mark (MARK), which signals every 128th DMA cycle, counting back from the last one of the block.
    pub mark: bool,
    /// The lower address byte (A0-A7), or `None` while these lines are floating.
    /// The read and write command lines float at the same time.
    pub address: Option<u8>,
    /// The upper address byte on the data bus (D0-D7), or `None` while the chip does not drive it.
    /// Register reads are not reflected here, since [`I8257::start_read`] returns their value.
    pub data: Option<u8>,
}

/// An Intel 8257 DMA controller.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct I8257 {
    channels: [Channel; 4],
    mode: Mode,
    status: Status,
    /// The first/last flip-flop, which selects the upper byte of 16-bit registers when set.
    upper_byte: bool,
    state: State,
    /// The channel that is served by the current DMA cycle, or the next one from S4 on.
    channel: usize,
    /// The channel with the highest priority, which is always 0 when priorities do not rotate.
    highest_priority: usize,
    /// Whether the chip needs the system bus after the current state. HRQ takes this value on the next rising edge.
    hold: bool,
    /// Whether nothing can happen until a peripheral requests a DMA cycle.
    is_idle: bool,
    /// Whether the current DMA cycle can end, as determined on the last rising edge.
    ready: bool,
    outputs: Outputs,
}

impl I8257 {
    /// Activates the asynchronous RESET input, which takes effect regardless of the clock.
    ///
    /// Intel states that it clears the mode set register and floats the control lines (p. 5-72), and clears the status
    /// register (p. 5-75) and the first/last flip-flop (p. 5-76). The channel registers are not mentioned, so they are
    /// left alone here, unlike in MAME.
    pub fn reset(&mut self) {
        *self = Self { channels: self.channels, ..Self::default() };
    }

    /// Returns the state of the output pins since the last clock edge.
    pub fn outputs(&self) -> &Outputs {
        &self.outputs
    }

    /// Begins the read of a register, as selected by address lines A0-A3, and returns its contents. The chip outputs
    /// them for as long as it is selected and I/OR is active. `None` means that it leaves the data bus floating.
    ///
    /// This does not change anything by itself: [`Self::end_read`] applies the effects of the read once it is over.
    pub fn start_read(&self, address: u8) -> Option<u8> {
        // The chip deselects itself while it is in control of the system bus.
        if self.outputs.aen {
            return None;
        }

        match address & 0b1111 {
            0..GENERAL_REGISTER => {
                let channel = &self.channels[selected_channel(address)];
                let register =
                    if address & 1 == 0 { channel.address } else { channel.terminal_count };
                Some(register.to_le_bytes()[usize::from(self.upper_byte)])
            }
            GENERAL_REGISTER => Some(self.status.0),
            _ => None,
        }
    }

    /// Completes the read of a register, when I/OR or CS becomes inactive.
    ///
    /// The first/last flip-flop "toggles at the completion of each channel program or read operation" (Intel, p. 5-76).
    /// Reading the status register clears the terminal count bits, but not the update flag. Intel does not specify
    /// when, so this is assumed to wait for the end of the read as well, since the value would otherwise change while
    /// the CPU reads it.
    pub fn end_read(&mut self, address: u8) {
        if self.outputs.aen {
            return;
        }

        match address & 0b1111 {
            0..GENERAL_REGISTER => self.upper_byte = !self.upper_byte,
            GENERAL_REGISTER => self.status.clear_terminal_counts(),
            _ => {}
        }
    }

    /// Writes to a register, as selected by address lines A0-A3.
    pub fn write(&mut self, address: u8, value: u8) {
        // The chip deselects itself while it is in control of the system bus. Otherwise, it would
        // write to its own registers in DMA read cycles, as it activates IOW and drives A0-A3.
        if self.outputs.aen {
            return;
        }

        match address & 0b1111 {
            0..GENERAL_REGISTER => {
                let channel = selected_channel(address);
                self.write_channel_register(channel, address, value);
                // In auto load mode, the parameters of channel 2 are duplicated in channel 3 to repeat the same block.
                if self.mode.auto_load() && channel == AUTO_LOAD_TARGET {
                    self.write_channel_register(AUTO_LOAD_SOURCE, address, value);
                }
                self.upper_byte = !self.upper_byte;
            }
            GENERAL_REGISTER => self.set_mode(Mode(value)),
            _ => {}
        }
    }

    /// Loads the mode set register, which also resets the first/last flip-flop.
    /// This is stated by Intel, although MAME leaves the flip-flop alone.
    fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.upper_byte = false;

        if !mode.auto_load() {
            self.status.set_update(false);
        }
        // "All DMA operations began with Channel 0 initially assigned to the highest priority for the first DMA cycle"
        // (Intel, p. 5-74). We take this as the state of the rotation after a reset, or after using fixed priorities.
        if !mode.rotating_priority() {
            self.highest_priority = 0;
        }
    }

    /// Writes to the byte of a channel register that is selected by the first/last flip-flop. A0 selects either the
    /// address of the channel or its terminal count.
    fn write_channel_register(&mut self, channel: usize, address: u8, value: u8) {
        let channel = &mut self.channels[channel];
        let register =
            if address & 1 == 0 { &mut channel.address } else { &mut channel.terminal_count };

        let mut bytes = register.to_le_bytes();
        bytes[usize::from(self.upper_byte)] = value;
        *register = u16::from_le_bytes(bytes);
    }

    /// Advances the chip past a falling clock edge, at which point it enters the next state.
    /// DRQ0-DRQ3 and HLDA are only sampled on this edge.
    #[inline]
    pub fn falling_edge(&mut self, drq: [bool; 4], hlda: bool) {
        // Skip the state machine while the chip has nothing to do, which is most of the time.
        if self.is_idle && drq == [false; 4] {
            return;
        }
        self.advance_state(drq, hlda);
    }

    /// Enters the next state on a falling clock edge.
    fn advance_state(&mut self, drq: [bool; 4], hlda: bool) {
        self.is_idle = false;
        self.state = match self.state {
            // HRQ follows the request by one clock edge, and the chip remains idle until then. NEC's state diagram
            // makes this condition explicit, whereas Intel's refers to DRQ, but both show the delay in waveforms.
            State::SI if self.outputs.hrq => State::S0,
            State::SI => {
                self.hold = self.resolve_priorities(drq);
                State::SI
            }
            State::S0 => {
                // Peripherals may withdraw their request as soon as HLDA is active, which is before this edge, since
                // the minimum hold time T_QH is 0 (Intel, pp. 5-82 and 5-84). In that case, the channel that was
                // selected last is served. The text asks for the request to be held until DACK instead (Intel, p. 5-77,
                // and NEC, p. 622).
                // Requests that are withdrawn or disabled before HLDA is active are not documented. They are served
                // too, since HLDA is the only way out of this state in the state diagrams.
                self.resolve_priorities(drq);
                // The tables give the setup time of HLDA (T_HS) before SI and S4, whereas the waveforms show it before
                // S1, which begins on this edge, and S4.
                if hlda {
                    self.outputs.aen = true;
                    State::S1
                } else {
                    State::S0
                }
            }
            State::S1 => {
                self.outputs.dack[self.channel] = true;
                State::S2
            }
            State::S2 => State::S3,
            State::S3 | State::SW if self.ready => {
                self.finish_transfer();
                // Run another DMA cycle in a row if there is a request for it, unless the bus is being taken back.
                //
                // Intel's text and state diagram place this in S4, but the waveforms are ambiguous: the "not ready"
                // sequence shows DRQ being withdrawn before the first wait state, rather than before S4.
                self.hold = hlda && self.resolve_priorities(drq);
                State::S4
            }
            State::S3 | State::SW => State::SW,
            State::S4 => {
                self.outputs.dack = [false; 4];
                self.outputs.memr = false;
                self.outputs.ior = false;
                if self.outputs.hrq {
                    State::S1
                } else {
                    State::SI
                }
            }
        };
    }

    /// Advances the chip past a rising clock edge, which occurs in the middle of each state.
    /// READY is only sampled on this edge.
    #[inline]
    pub fn rising_edge(&mut self, ready: bool) {
        if !self.is_idle {
            self.update_outputs(ready);
        }
    }

    /// Updates the outputs on a rising clock edge, in the middle of the current state.
    fn update_outputs(&mut self, ready: bool) {
        self.outputs.hrq = self.hold;

        match self.state {
            State::SI => {
                // Release the system bus.
                self.outputs.aen = false;
                self.outputs.address = None;
                self.is_idle = !self.hold;
            }
            State::S0 => {}
            State::S1 => self.present_address(),
            State::S2 => {
                self.outputs.adstb = false;
                self.outputs.data = None;
                self.activate_read_command();
                if self.mode.extended_write() {
                    self.activate_write_command();
                }
            }
            State::S3 => {
                self.activate_write_command();
                self.signal_count();
                // Verify cycles never wait, according to the state diagrams.
                self.ready = ready || self.channels[self.channel].is_verify();
            }
            State::SW => self.ready = ready,
            State::S4 => {
                self.outputs.memw = false;
                self.outputs.iow = false;
                self.outputs.tc = false;
                self.outputs.mark = false;
            }
        }
    }

    /// Selects the enabled channel with the highest priority among those that request a DMA cycle.
    /// Returns `false` without changing the selection if there is none.
    fn resolve_priorities(&mut self, drq: [bool; 4]) -> bool {
        let requested = (0..4)
            .map(|offset| (self.highest_priority + offset) % 4)
            .find(|&channel| drq[channel] && self.mode.enables(channel));

        self.channel = requested.unwrap_or(self.channel);
        requested.is_some()
    }

    /// Outputs the address of the next transfer, with its upper byte on the data bus.
    fn present_address(&mut self) {
        // "The actual re-initialization of Channel 2 occurs at the beginning of the next channel 2 DMA cycle after the
        // TC cycle" (Intel, p. 5-75). Some emulators do it at the end of the TC cycle instead, such as MAME and the
        // Common Source Code Project. The latter does not load the cycle type, although Intel lists it explicitly.
        if self.channel == AUTO_LOAD_TARGET && self.status.update() {
            self.channels[AUTO_LOAD_TARGET] = self.channels[AUTO_LOAD_SOURCE];
        }

        let [upper, lower] = self.channels[self.channel].address.to_be_bytes();
        self.outputs.address = Some(lower);
        self.outputs.data = Some(upper);
        self.outputs.adstb = true;
    }

    /// Activates the read command of either the memory or the peripheral, depending on the direction of the transfer.
    ///
    /// Intel declares channels that are set to both read and write as illegal, without stating what they do. Since
    /// each bit controls its own pair of commands here, all of them are activated, but this is not verified.
    fn activate_read_command(&mut self) {
        let channel = &self.channels[self.channel];
        self.outputs.memr = channel.is_read();
        self.outputs.ior = channel.is_write();
    }

    /// Activates the write command for the opposite side of the transfer.
    /// The extended write option brings it forward to S2, along with the read command.
    fn activate_write_command(&mut self) {
        let channel = &self.channels[self.channel];
        self.outputs.memw = channel.is_write();
        self.outputs.iow = channel.is_read();
    }

    /// Signals the progress of the channel in its block, and updates the status register accordingly.
    fn signal_count(&mut self) {
        let count = self.channels[self.channel].count();
        self.outputs.tc = count == 0;
        self.outputs.mark = count % 128 == 0;

        if self.outputs.tc {
            self.status.set_terminal_count(self.channel);
            if self.is_auto_loaded() {
                self.status.set_update(true);
            }
        }
    }

    /// Updates the registers at the end of a transfer.
    ///
    /// The documents do not specify when the address and count change, but this is not observable:
    /// the CPU cannot read them before S4 ends, and the address lines only change in the next S1.
    fn finish_transfer(&mut self) {
        self.channels[self.channel].advance();

        if self.outputs.tc {
            // TC stop has no effect on channel 2 in auto load mode.
            if self.mode.tc_stop() && !self.is_auto_loaded() {
                self.mode.disable(self.channel);
            }
        } else if self.channel == AUTO_LOAD_TARGET {
            // The update flag is cleared after the first DMA cycle of a block, which is the one that loaded it (Intel,
            // p. 5-75). If this is also the last cycle of the block, the flag is assumed to remain set for the next
            // one.
            self.status.set_update(false);
        }

        // The channel that was just served moves to the lowest priority.
        if self.mode.rotating_priority() {
            self.highest_priority = (self.channel + 1) % 4;
        }
    }

    /// Returns whether the current channel is loaded again when it reaches its terminal count.
    fn is_auto_loaded(&self) -> bool {
        self.channel == AUTO_LOAD_TARGET && self.mode.auto_load()
    }
}

/// Returns the channel selected by A1 and A2.
fn selected_channel(address: u8) -> usize {
    usize::from(address >> 1 & 0b11)
}
