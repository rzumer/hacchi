//! The PC-8011, an expansion unit with built-in interfaces. Its catalog (Cat. No. J74005) and its reference manual
//! (PC-8011B Expansion Unit Reference Manual) list its contents: the port for a mini disk unit, an area of 8 KB for
//! 2716 PROMs, sockets for 32 KB of RAM, two serial ports, parallel ports, an IEEE-488 interface and an interrupt
//! controller with a real-time interrupt.
//!
//! Its memory replaces that of the PC-8001 in one of four modes (pp. 2-1 to 2-3):
//! - Mode 0 leaves the memory of the PC-8001 as it is.
//! - Mode 1 puts the PROM area at 0000-1FFF, in the place of the first ROM of the PC-8001.
//! - Mode 2 puts the RAM at 0000-7FFF, in the place of all the ROM.
//! - Mode 3 puts the PROM area at 6000-7FFF, in the place of the fourth ROM, the expansion ROM.
//!
//! The RAM takes the writes to 0000-7FFF in every mode (note on p. 2-2; 月刊マイコン, June 1981, p. 127). An OUT to
//! port E0, E1, E2 or E3 selects mode 0, 1, 2 or 3, whatever its data. The two switches of SW1, on the front of the
//! unit, choose the mode at power-on and after a reset ([`ResetMode`]).
//!
//! The Japanese unit comes without RAM, and takes up to 32 KB of it from the PC-8006 (catalog), a memory pack of
//! eight µPD416 for 16 KB that the PC-8001 takes as well. The exported PC-8011B of the manual has the 32 KB (p. 1-1).
//! A single pack is taken to be at 0000-3FFF, as nothing says where it is.
//!
//! The PROM area has four sockets (p. 1-1). An empty one leaves the bus floating. NEC sold two PROMs for them in the
//! PC-8097, which adds statements for the IEEE-488 interface to N-BASIC (Cat. No. J74013). In mode 3 the area takes the
//! place of the free ROM socket of the PC-8001, where N-BASIC 1.1 calls 6002 when it starts if 6000 and 6001 hold 41
//! and 42 (17A1). Versions 1.01 and 1.02 meant to do so, but compare the first byte twice, and never call it.
//!
//! The serial and parallel ports are those of the manual (chapters 3 and 4):
//! - Two µPD8251C, at ports C0 and C1 for the first channel and C2 and C3 for the second. 月刊マイコン gives
//!   these addresses with all 8 bits (June 1981, p. 82, figure 1). Switch SW2 gives each channel a clock for
//!   transmission and reception at one of 5 rates, 4800 to 300 baud with a factor of 16 (tables 3-3 and 3-4). The clock
//!   for 4800 baud has the frequency of SCLOCK, 76.8 kHz, and the others are taken to come from the next outputs of the
//!   divider that gives the real-time interrupt, as on the PC-8801 (川村清, PC-8801 N88-BASIC 解析マニュアル, 1982,
//!   p. 248). The connector has TxD, RxD, RTS, CTS, DSR and DTR (月刊マイコン, p. 82, table 1), and no clock, so that
//!   only the asynchronous mode is of use.
//! - RxRDY of each channel requests an interrupt on levels 4 and 5 for as long as it is active, as on the PC-8801
//!   (川村清, p. 245). The handlers of the manual only read the data to clear the request (pp. 7-6 to 7-8). A reset of
//!   the PC-8001 is taken to reset the chips. N-BASIC only programs them with its INIT statement (p. 3-6).
//! - The channels have the levels of RS-232C (table 3-2). While nothing is connected, RxD is taken to be low, which is
//!   idle, and CTS and DSR high, as the resistors at the receivers of the PC-8801 set them (川村清, p. 248).
//! - Port B0 reads 8 inputs, and port B1 writes 8 outputs. Port B2 reads 4 inputs on bits 0 to 3, and the others are
//!   taken to read high, as nothing is said to drive them. Port B3 writes 4 outputs from bits 0 to 3, inverted, and a
//!   reset sets them all high (pp. 4-2 to 4-4).
//! - Lines 9 and 8 of the parallel connector request interrupts on levels 6 and 7 (table 7-1).
//!
//! [`super::ieee488`] describes the IEEE-488 interface, and [`crate::circuits::interrupts`] the interrupt controller
//! with the real-time interrupt. The port for a disk unit is the circuit of the PC-8033 (月刊マイコン, May 1981, p. 127; see
//! [`super::pc8033`]). It grounds EXTON, so that N-BASIC looks for a disk unit (PC-8001マシン語活用ハンドブック, p. 198).

use super::ieee488::{Ieee488, Ieee488Switches};
use super::{BusInputs, Device, PROM_SIZE};
use crate::circuits::bus::BusOutputs;
use crate::circuits::clock::CPU_EDGE;
use crate::circuits::disk_port::DiskPort;
use crate::circuits::interrupts::InterruptController;
use crate::circuits::serial::SerialRate;
use crate::pc8001::ROM_SOCKETS;
use crate::plotter::Wx4671;
use crate::serial::{Connector, Link, SerialInputs, SerialOutputs};
use crate::usart::{Variant, I8251};

/// The size of the RAM of a PC-8006, and how many of them the unit takes.
const MEMORY_PACK_SIZE: usize = 0x4000;
pub const MAX_MEMORY_PACKS: usize = 2;
/// The number of sockets for PROMs, and the size of the area that they fill.
const PROM_SOCKETS: usize = 4;
pub const PROM_AREA_SIZE: usize = PROM_SOCKETS * PROM_SIZE;
/// The number of serial channels.
pub const SERIAL_CHANNELS: usize = 2;

/// The lines of the parallel connector that the unit reads, as their levels. Inputs that are not connected are taken
/// to read high, as those of TTL chips do.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct ParallelInputs {
    /// DI0 to DI7, which port B0 reads.
    pub data: u8,
    /// IN0 to IN3, in bits 0 to 3, which port B2 reads.
    pub inputs: u8,
    /// Whether /INT8 and /INT9 are active, which request interrupts.
    pub int8: bool,
    pub int9: bool,
}

impl Default for ParallelInputs {
    fn default() -> Self {
        Self { data: 0xFF, inputs: 0x0F, int8: false, int9: false }
    }
}

/// The lines of the parallel connector that the unit drives, as their levels.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct ParallelOutputs {
    /// DO0 to DO7, which port B1 writes.
    pub data: u8,
    /// /OUT0 to /OUT3, in bits 0 to 3, the complement of what port B3 writes.
    pub outputs: u8,
}

/// A serial channel, with its connector and the rate of its clock.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct SerialChannel {
    usart: I8251,
    connector: Connector,
    rate: SerialRate,
    /// The level of the clock of the channel after the previous edge.
    clock: bool,
}

impl SerialChannel {
    fn new() -> Self {
        let lines = SerialInputs { rxd: false, ..SerialInputs::default() };
        let mut channel = Self {
            usart: I8251::new(Variant::I8251),
            connector: Connector { lines, link: None },
            rate: SerialRate::default(),
            clock: false,
        };
        channel.update_modem_inputs();
        channel
    }

    /// Sets the lines of the connector while no link is connected.
    fn set_inputs(&mut self, inputs: SerialInputs) {
        self.connector.lines = inputs;
        self.update_modem_inputs();
    }

    /// Connects a link to the connector, or disconnects it.
    fn set_link(&mut self, link: Option<Box<Link>>) {
        self.connector.link = link;
        self.update_modem_inputs();
    }

    /// Updates the CTS and DSR inputs of the USART from the lines of the connector, whose receivers invert them, as on
    /// the serial connector of the PC-8001.
    fn update_modem_inputs(&mut self) {
        let inputs = self.connector.inputs();
        self.usart.set_cts(inputs.cts);
        self.usart.set_dsr(inputs.dsr);
    }

    fn outputs(&self) -> SerialOutputs {
        (&self.usart).into()
    }

    /// Updates the clock of the channel after an edge of SCLOCK, given the divider that makes the clocks, whose bits
    /// are in the order of the rates.
    fn clock_edge(&mut self, divider: u8) {
        let clock = divider >> (self.rate as u8 - SerialRate::Baud4800 as u8) & 1 != 0;
        if clock == self.clock {
            return;
        }
        self.clock = clock;
        if clock {
            self.usart.txc_rising_edge();
            self.usart.rxc_rising_edge(!self.connector.inputs().rxd);
        } else {
            self.usart.txc_falling_edge();
            self.usart.rxc_falling_edge(false);
        }
        self.connector.clock_edge(clock, self.outputs(), self.usart.character_format());
    }
}

/// The memory modes that DIP switch SW1 can choose for power-on and for a reset (p. 2-3, table 2-1). SW1 has no effect
/// until then.
///
/// Its two switches are both on for mode 0, and both off for mode 3. Switch 1 is off and switch 2 on for mode 1. The
/// opposite setting also gives mode 1 after a reset, but it is left out, as the mode is undefined at power-on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub enum ResetMode {
    /// The memory of the PC-8001.
    #[default]
    Mode0,
    /// The PROM area at 0000-1FFF.
    Mode1,
    /// The PROM area at 6000-7FFF.
    Mode3,
}

impl From<ResetMode> for MemoryMode {
    fn from(mode: ResetMode) -> Self {
        match mode {
            ResetMode::Mode0 => Self::Mode0,
            ResetMode::Mode1 => Self::Mode1,
            ResetMode::Mode3 => Self::Mode3,
        }
    }
}

/// The memory modes of the PC-8011.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum MemoryMode {
    /// The memory of the PC-8001.
    Mode0,
    /// The PROM area at 0000-1FFF.
    Mode1,
    /// The RAM at 0000-7FFF.
    Mode2,
    /// The PROM area at 6000-7FFF.
    Mode3,
}

impl MemoryMode {
    /// Returns which ROM sockets of the PC-8001 the mode turns off.
    fn rom_disable(self) -> [bool; ROM_SOCKETS] {
        match self {
            Self::Mode0 => [false; ROM_SOCKETS],
            Self::Mode1 => [true, false, false, false],
            Self::Mode2 => [true; ROM_SOCKETS],
            Self::Mode3 => [false, false, false, true],
        }
    }

    /// Returns the address of the PROM area, if the mode turns it on.
    fn prom_address(self) -> Option<usize> {
        match self {
            Self::Mode1 => Some(0x0000),
            Self::Mode3 => Some(0x6000),
            Self::Mode0 | Self::Mode2 => None,
        }
    }
}

/// A PC-8011.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Pc8011 {
    pub(super) disk_port: DiskPort,
    interrupts: InterruptController,
    /// The RAM of the memory packs, from address 0000.
    ram: Vec<u8>,
    /// The contents of the PROMs, from the first socket. The sockets after them are empty.
    #[cfg_attr(feature = "state", serde(skip))]
    pub(super) proms: Vec<u8>,
    /// The mode that a reset gives, and the current one.
    reset_mode: ResetMode,
    mode: MemoryMode,
    serial: [SerialChannel; SERIAL_CHANNELS],
    /// The number of periods of SCLOCK that have ended, whose bits are the clocks of the serial channels.
    sclock_periods: u8,
    parallel_inputs: ParallelInputs,
    parallel_outputs: ParallelOutputs,
    /// The plotter on the parallel port, if any. It is boxed so that the unit does not take much more space when there
    /// is none.
    pub(in crate::pc8001) plotter: Option<Box<Wx4671>>,
    ieee488: Ieee488,
    /// The value that a USART drives during the read cycle under way.
    usart_data: u8,
}

impl Pc8011 {
    /// Returns a unit with the given memory mode at power-on and after a reset, and the given number of PC-8006 memory
    /// packs, up to [`MAX_MEMORY_PACKS`].
    pub(super) fn new(reset_mode: ResetMode, memory_packs: usize) -> Self {
        assert!(memory_packs <= MAX_MEMORY_PACKS, "a PC-8011 takes two memory packs");
        Self {
            disk_port: DiskPort::default(),
            interrupts: InterruptController::new(2, 2),
            ram: vec![0; memory_packs * MEMORY_PACK_SIZE],
            proms: Vec::new(),
            reset_mode,
            mode: reset_mode.into(),
            serial: std::array::from_fn(|_| SerialChannel::new()),
            sclock_periods: 0,
            parallel_inputs: ParallelInputs::default(),
            parallel_outputs: ParallelOutputs { data: 0, outputs: 0x0F },
            plotter: None,
            ieee488: Ieee488::default(),
            usart_data: 0,
        }
    }

    /// Sets the lines of the connector of a serial channel, from 0, that the unit reads.
    pub fn set_serial_inputs(&mut self, channel: usize, inputs: SerialInputs) {
        self.serial[channel].set_inputs(inputs);
    }

    /// Returns the lines of the connector of a serial channel, from 0, that the unit drives.
    pub fn serial_outputs(&self, channel: usize) -> SerialOutputs {
        self.serial[channel].outputs()
    }

    /// Connects a link to the connector of a serial channel, from 0, which exchanges bytes with the host at the rate
    /// of the channel. It drives the lines of the connector instead of [`Self::set_serial_inputs`].
    pub fn connect_serial_link(&mut self, channel: usize) {
        self.serial[channel].set_link(Some(Box::default()));
    }

    /// Disconnects the link of a serial channel, from 0, along with the bytes that it has yet to send or that the host
    /// has yet to take.
    pub fn disconnect_serial_link(&mut self, channel: usize) {
        self.serial[channel].set_link(None);
    }

    /// Returns the link of a serial channel, from 0, if one is connected, in order to exchange bytes with the machine.
    pub fn serial_link(&mut self, channel: usize) -> Option<&mut Link> {
        self.serial[channel].connector.link.as_deref_mut()
    }

    /// Returns the rate of a serial channel, from 0.
    pub fn serial_rate(&self, channel: usize) -> SerialRate {
        self.serial[channel].rate
    }

    /// Sets the rate of a serial channel, from 0, which switch SW2 chooses. Until then, it is that of the connector of
    /// a new PC-8001, as the manual gives no factory setting (pp. 3-4 and 3-5).
    ///
    /// # Panics
    ///
    /// Panics if the rate is not one of [`SerialRate::PC8001`].
    pub fn set_serial_rate(&mut self, channel: usize, rate: SerialRate) {
        assert!(SerialRate::PC8001.contains(&rate), "a PC-8011 does not have this rate");
        self.serial[channel].rate = rate;
    }

    /// Sets the lines of the parallel connector that the unit reads. While a plotter is connected, it drives DI0
    /// instead.
    pub fn set_parallel_inputs(&mut self, inputs: ParallelInputs) {
        self.parallel_inputs = inputs;
    }

    pub fn parallel_outputs(&self) -> ParallelOutputs {
        self.parallel_outputs
    }

    /// Returns the address and the mode of the IEEE-488 interface.
    pub fn ieee488_switches(&self) -> Ieee488Switches {
        self.ieee488.switches
    }

    /// Sets the address and the mode of the IEEE-488 interface, which switch SW3 chooses.
    pub fn set_ieee488_switches(&mut self, switches: Ieee488Switches) {
        self.ieee488.switches = switches;
    }

    /// Returns the value that a serial or parallel port drives on the data bus after an edge of the clock in a read
    /// cycle. The parallel inputs can change until the CPU takes the data (figure 4-4), whereas a USART is read once,
    /// at the beginning of the cycle.
    fn read_port(&mut self, port: u8, is_starting: bool) -> Option<u8> {
        match port {
            0xB0 => Some(match &self.plotter {
                // BUSY is connected to DI0.
                Some(plotter) => self.parallel_inputs.data & 0xFE | u8::from(plotter.is_busy()),
                None => self.parallel_inputs.data,
            }),
            0xB2 => Some(self.parallel_inputs.inputs | 0xF0),
            0xC0..=0xC3 => {
                if is_starting {
                    self.usart_data = self.serial[usize::from(port >> 1 & 1)].usart.read(port);
                }
                Some(self.usart_data)
            }
            _ => None,
        }
    }

    fn write_port(&mut self, port: u8, value: u8) {
        match port {
            0xB1 => self.parallel_outputs.data = value,
            0xB3 => self.parallel_outputs.outputs = !value & 0x0F,
            0xC0..=0xC3 => self.serial[usize::from(port >> 1 & 1)].usart.write(port, value),
            0xE0 => self.mode = MemoryMode::Mode0,
            0xE1 => self.mode = MemoryMode::Mode1,
            0xE2 => self.mode = MemoryMode::Mode2,
            0xE3 => self.mode = MemoryMode::Mode3,
            _ => {}
        }
    }
}

impl Device for Pc8011 {
    fn clock_edge(&mut self, bus: &BusOutputs, previous: &BusOutputs) -> BusInputs {
        if bus.reset {
            self.mode = self.reset_mode.into();
            self.parallel_outputs.outputs = 0x0F;
            for channel in &mut self.serial {
                channel.usart.reset();
            }
        }
        if let Some((port, data)) = bus.cpu.ended_io_write(&previous.cpu) {
            self.write_port(port, data);
        }
        if let Some(plotter) = &mut self.plotter {
            // STROBE is connected to /OUT0.
            let ParallelOutputs { data, outputs } = self.parallel_outputs;
            plotter.advance(CPU_EDGE, data, outputs & 1 == 0);
        }
        let mut data = if bus.cpu.is_io_read() {
            self.read_port(bus.cpu.port(), !previous.cpu.is_io_read())
        } else {
            None
        };

        if bus.sclock != previous.sclock {
            self.sclock_periods = self.sclock_periods.wrapping_add(u8::from(!bus.sclock));
            let divider = self.sclock_periods << 1 | u8::from(bus.sclock);
            for channel in &mut self.serial {
                channel.clock_edge(divider);
            }
        }

        data = self.disk_port.clock_edge(bus, previous).or(data);
        data = self.ieee488.clock_edge(bus, previous).or(data);
        let address = usize::from(bus.cpu.address);
        if bus.cpu.mreq {
            if let Some(byte) = self.ram.get_mut(address) {
                if bus.cpu.wr {
                    *byte = bus.cpu.data;
                }
                if bus.cpu.rd && self.mode == MemoryMode::Mode2 {
                    data = Some(*byte);
                }
            }
        }
        if bus.cpu.mreq && bus.cpu.rd {
            let offset = self.mode.prom_address().and_then(|start| address.checked_sub(start));
            if let Some(byte) = offset.and_then(|offset| self.proms.get(offset)) {
                data = Some(*byte);
            }
        }
        let levels = self.ieee488.requests()
            | u8::from(self.serial[0].usart.rxrdy()) << 4
            | u8::from(self.serial[1].usart.rxrdy()) << 5
            | u8::from(self.parallel_inputs.int9) << 6
            | u8::from(self.parallel_inputs.int8) << 7;
        let (vector, int) = self.interrupts.clock_edge(bus, previous, levels);
        if let Some(vector) = vector {
            self.ieee488.acknowledge(vector);
        }
        BusInputs {
            data: vector.or(data),
            int,
            exton: true,
            rom_disable: self.mode.rom_disable(),
            ..BusInputs::default()
        }
    }
}
