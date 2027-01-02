//! A minimal system to test the chip with: a character clock, a memory and a DMA controller.

use hacchi::crtc::{Outputs, Upd3301};

/// The parameters that N-BASIC uses for 80x25 characters, with monochrome attributes.
/// They are listed by 月刊マイコン (January 1981, pp. 177-178).
pub const FORMAT_80X25: [u8; 5] = [0xCE, 0x98, 0x67, 0xDE, 0x13];
/// The parameters that N-BASIC uses for 80x20 characters, with monochrome attributes.
pub const FORMAT_80X20: [u8; 5] = [0xCE, 0x93, 0x69, 0xBE, 0x13];

pub const RESET: u8 = 0x00;
pub const START_DISPLAY: u8 = 0x20;
pub const SET_INTERRUPT_MASK: u8 = 0x40;
pub const READ_LIGHT_PEN: u8 = 0x60;
pub const LOAD_CURSOR_POSITION: u8 = 0x80;
pub const RESET_INTERRUPT: u8 = 0xA0;
pub const RESET_COUNTERS: u8 = 0xC0;

/// The bits of the status that report an underrun (U) and that the display is running (VE).
pub const UNDERRUN: u8 = 0x08;
pub const VIDEO_ENABLE: u8 = 0x10;

/// Number of character clocks in each line of the N-BASIC formats
pub const CLOCKS_PER_LINE: usize = 112;
/// Number of character clocks by which HRTC and VRTC precede the other outputs
pub const CHARACTER_DELAY: usize = 2;

pub struct System {
    pub crtc: Upd3301,
    pub memory: Vec<u8>,
    /// Address of the next byte to transfer, which returns to 0 at the end of the memory.
    /// This is equivalent to the auto load mode of the µPD8257.
    pub address: usize,
    /// Whether the DMA controller responds to requests.
    pub dma_enabled: bool,
    /// Number of character clocks between bytes. okuyam2y measured 2.35 to 2.7 µs on 4 MHz PC-8801 machines,
    /// which is between 4 and 5 clocks in 15 kHz mode.
    pub clocks_per_byte: usize,
    busy: usize,
}

impl System {
    /// Returns a system with the given format and memory contents, where the display was just started.
    pub fn new(format: [u8; 5], memory: Vec<u8>) -> Self {
        let mut system = System {
            crtc: Upd3301::default(),
            memory,
            address: 0,
            dma_enabled: true,
            clocks_per_byte: 4,
            busy: 0,
        };
        system.program(format);
        system.command(START_DISPLAY);
        system
    }

    /// Returns a system that displays rows with the given attribute areas, below `A` characters.
    /// The remaining rows have no attribute change.
    pub fn with_attributes(mode: u8, rows: &[&[u8]]) -> Self {
        let mut format = FORMAT_80X25;
        format[4] = mode << 5 | 19;

        let mut memory = Vec::new();
        for row in 0..25 {
            memory.extend([b'A'; 80]);
            // Column 50h is past the end of the row, so it has no effect. N-BASIC uses it for the same purpose.
            let mut attributes = [0x50, 0x00].repeat(20);
            if let Some(attribute_area) = rows.get(row) {
                attributes[..attribute_area.len()].copy_from_slice(attribute_area);
            }
            memory.extend(attributes);
        }

        System::new(format, memory)
    }

    pub fn program(&mut self, format: [u8; 5]) {
        self.command(RESET);
        for parameter in format {
            self.parameter(parameter);
        }
    }

    /// Writes a command, and waits for it to take effect.
    pub fn command(&mut self, value: u8) {
        self.crtc.write(1, value);
        self.run(2);
    }

    /// Writes a parameter, and waits for it to take effect.
    pub fn parameter(&mut self, value: u8) {
        self.crtc.write(0, value);
        self.run(2);
    }

    pub fn status(&self) -> u8 {
        self.crtc.start_read(1)
    }

    /// Reads a register from start to end.
    pub fn read(&mut self, address: u8) -> u8 {
        let value = self.crtc.start_read(address);
        self.crtc.end_read(address);
        value
    }

    /// Advances by one character clock, and transfers a byte if possible.
    pub fn tick(&mut self) -> &Outputs {
        self.crtc.tick(false);

        self.busy = self.busy.saturating_sub(1);
        if self.busy == 0 && self.dma_enabled && self.crtc.drq() {
            self.crtc.set_dack(true);
            self.crtc.write_dma(self.memory[self.address]);
            self.crtc.set_dack(false);
            self.address = (self.address + 1) % self.memory.len();
            self.busy = self.clocks_per_byte;
        }

        self.crtc.outputs()
    }

    pub fn run(&mut self, clocks: usize) {
        for _ in 0..clocks {
            self.tick();
        }
    }

    /// Runs until the outputs satisfy a condition, and returns the number of clocks elapsed.
    pub fn run_until(&mut self, condition: impl Fn(&Outputs) -> bool) -> usize {
        for clocks in 1..1_000_000 {
            if condition(self.tick()) {
                return clocks;
            }
        }
        panic!("the condition is never met");
    }

    /// Runs until the beginning of the vertical retrace.
    pub fn run_until_retrace(&mut self) {
        self.run_until(|outputs| !outputs.vrtc);
        self.run_until(|outputs| outputs.vrtc);
    }

    /// Runs until the beginning of the next row 0, which is the end of the vertical retrace.
    pub fn run_until_frame(&mut self) {
        self.run_until(|outputs| outputs.vrtc);
        self.run_until(|outputs| !outputs.vrtc);
    }

    /// Runs until the beginning of a row of the next frame, for the 80x25 format.
    pub fn run_until_row(&mut self, row: usize) {
        self.run_until_frame();
        self.run(row * 8 * CLOCKS_PER_LINE);
    }

    /// Returns the outputs for each line of the next frame, where HRTC and VRTC are those that go with the others.
    pub fn next_frame(&mut self) -> Vec<Vec<Outputs>> {
        self.run_until_frame();

        let mut outputs = Vec::new();
        while !self.crtc.outputs().vrtc {
            outputs.push(self.crtc.outputs().clone());
            self.tick();
        }
        for _ in 0..CHARACTER_DELAY {
            outputs.push(self.crtc.outputs().clone());
            self.tick();
        }

        let mut lines = vec![Vec::new()];
        for (retraces, character) in outputs.iter().zip(&outputs[CHARACTER_DELAY..]) {
            if !retraces.hrtc {
                let Outputs { hrtc, vrtc, .. } = *retraces;
                lines.last_mut().unwrap().push(Outputs { hrtc, vrtc, ..character.clone() });
            } else if !lines.last().unwrap().is_empty() {
                lines.push(Vec::new());
            }
        }
        lines
    }

    /// Returns the outputs for the first line of each row of the next frame, when there are 8 lines per row.
    pub fn next_rows(&mut self) -> Vec<Vec<Outputs>> {
        self.next_frame().into_iter().step_by(8).collect()
    }
}

/// Returns the columns where the outputs satisfy a condition.
pub fn columns(line: &[Outputs], condition: impl Fn(&Outputs) -> bool) -> Vec<usize> {
    (0..line.len()).filter(|&column| condition(&line[column])).collect()
}
