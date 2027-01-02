//! An emulator of the NEC µPD3301 programmable CRT controller.
//!
//! The chip reads rows of characters and attributes from memory through a DMA controller, generates the raster timing,
//! and outputs character codes and video control signals for external circuits to turn into a picture.
//!
//! # Sources
//!
//! NEC's manual (µPD3301プログラマブルCRTコントローラ) was not found, so this implementation combines several sources,
//! which comments refer to by name:
//! - The data sheet: pp. 467-473 of the 1981 NEC Microcomputer Catalog, which has pins, blocks and waveforms,
//!   but no description of commands. That of the 1980 catalog is identical.
//! - Enri: a description of commands, parameters, status bits and attributes that seems to come from an NEC manual
//!   (<http://cmpslv3.stars.ne.jp/Pc80/Pccrt.htm>).
//! - The technical memo: the command reference of the "PC-8801mkIISR Technical Memo" (ASCII, 1985, pp. 80-85),
//!   which agrees with Enri and adds a few details. ASCII (February 1986, pp. 177-179) rewords the same reference,
//!   with a note on the cursor.
//! - The LSI handbook: the 1997 edition of "マイコン周辺LSI規格表" (CQ Publishing, pp. 120-121), which describes
//!   the function of each pin.
//! - 月刊マイコン (Monthly Micom): articles from January 1981 (pp. 128-130 and 174-179) and February 1981 (pp. 164-170)
//!   on the PC-8001, which cover initialization, the light pen and attributes.
//! - Interface (インターフェース, June 1981, pp. 110-121): an article on the PC-8001 that repeats what NEC says of the
//!   pins and of the attributes. It could only be read through the text search of the National Diet Library
//!   (<https://dl.ndl.go.jp/pid/3275360>).
//! - The PC-8001 schematic.
//! - okuyam2y: measurements on a PC-8801FH and a PC-8801MA2, documented in pull requests of the MiSTer PC-8801 core
//!   (<https://github.com/MiSTer-devel/PC88_MiSTer>, notably #229, #265, #271, #273, #274, #276, #278, #280 and #292).
//! - Koichi Yasuoka: an article on attributes, based on experiments on a PC-8001
//!   (<https://qiita.com/KoichiYasuoka/items/69aeafa278a5d348b012>).
//! - Akira Kawamata: a book on attributes, based on experiments on a PC-8801mkIISR in N-BASIC mode
//!   (PC-8001におけるμPD3301のビックリドッキリな振る舞い, 2019).
//! - "PC-8801 Programing - VRAM Information": experiments on the PC-8801
//!   (<http://mydocuments.g2.xrea.com/html/p8/vraminfo.html>).
//! - The data sheet of the Intel 8275. The chip was reverse engineered from it, according to Tetsuji Oguchi, a former
//!   engineer of NEC
//!   (<https://www.oguchi-rd.com/PC8001/8275%20vs%203301%20Comparison/8275%20vs%203301%20Comparison.pdf>). The data
//!   sheet is only used to fill gaps.
//! - The emulators M88 (cisc), CSCP (Toshiya Takeda) and MAME.
//!
//! The PC-8001 has a µPD3301D, where the letter stands for the ceramic package of the original chip. The technical
//! memo, the LSI handbook and the PC-8801 measurements relate to later machines, which have its revision, the
//! µPD3301A, or an equivalent. No difference between the two is documented, but there may be some.

mod attributes;
mod dma;
mod format;
mod outputs;
mod raster;
mod row_buffer;

use attributes::Attributes;
use dma::Transfer;
use format::ScreenFormat;
pub use outputs::Outputs;
use raster::Raster;
use row_buffer::RowBuffer;
use std::mem;

/// Number of rising edges of the character clock before a CPU write takes effect.
///
/// According to the data sheet, INT drops between 1 clock + 20 ns and 2 clocks + 300 ns after a write, which matches
/// a command that is executed on the second edge. Other commands are assumed to be executed in the same way,
/// as the command cycle time of 2 clocks + 200 ns suggests.
const WRITE_DELAY: u8 = 2;

/// Number of character clocks by which HRTC and VRTC precede the other video outputs.
///
/// The data sheet does not mention it, and HRTC changes along with the characters on the Intel 8275 (1981 data sheet,
/// line timing). It follows from the circuits of the first PC-8801 (川村清, PC-8801 N88-BASIC 解析マニュアル, 1982, pp.
/// 252-255 and 262). There, HRTC takes three character clocks to open or close the text area and to start or stop the
/// graphics, whereas a character only takes one to reach the screen. The text, the graphics and the border are only
/// aligned if HRTC comes two characters early. In addition, the character clock of this machine and that of the
/// PC-8001 synchronize with HRTC once VSP is active, a condition that would be redundant if both changed together.
///
/// The chip of the PC-8001 is assumed to have the same delay. HSYNC, which is timed from HRTC, then begins 8 characters
/// after the text, instead of 10 without the delay. This is closer to the 7 characters that NEC recommends for lines of
/// the same length (JC-1203DHE Service Manual, p. 5).
///
/// VRTC is assumed to change along with HRTC. The circuits delay both equally, and do not show its exact position.
const CHARACTER_DELAY: usize = 2;

/// Number of rising edges of the character clock between the one that samples a rising edge of LPEN and the one that
/// records the position.
///
/// The column that NEC's light pen gives on a PC-8001 is at least 4 characters too high, due to delays in the pen and
/// in the "internal processing", and 5 too high in an example (月刊マイコン, January 1981, p. 130). N88-BASIC subtracts 6
/// on a PC-8801 (ASCII, February 1986, p. 179). The chip accounts for 2 of the 5, as its counters are ahead of the
/// characters (see [`CHARACTER_DELAY`]), and the board for another one, since a character appears one clock after the
/// chip outputs it. The pen is taken to account for one as well. The last one is attributed to the chip, which verifies
/// the signal twice (日本電気技報, October 1980, pp. 67-69).
const LIGHT_PEN_DELAY: u8 = 1;

/// Number of lines per row under which the underline cursor does not appear, according to Enri.
const UNDERLINE_CURSOR_MIN_LINES: u8 = 14;

/// The state of the display.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Display {
    /// The display and DMA requests are stopped.
    Stopped,
    /// The display is started, but waits for the last row of the frame to begin operating.
    Starting,
    /// Rows are transferred and displayed.
    Running,
}

/// The register accessed through the parameter port, which depends on the last command and on the parameters that
/// followed it.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Parameter {
    None,
    /// One of the five screen format registers, from 0 to 4
    ScreenFormat(u8),
    LightPenColumn,
    LightPenRow,
    CursorColumn,
    CursorRow,
}

/// A CPU write that has not taken effect yet.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct PendingWrite {
    address: u8,
    value: u8,
    /// Remaining number of character clocks
    delay: u8,
}

/// The events that the chip reports through its status register.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Events {
    /// A row was not entirely transferred by the time it had to be displayed (U).
    underrun: bool,
    /// A special control character requested an interrupt (N).
    special_control: bool,
    /// The last row of the screen was displayed (E).
    end_of_screen: bool,
    /// The light pen position was recorded (LP).
    light_pen: bool,
}

/// The interrupt sources that are disabled by the SET INTERRUPT MASK command.
///
/// They do not set their status flag either, since N and E report that INT became active (technical memo, p. 85). The
/// author of "PC-8801 Programing" never read them as 1 while they were masked.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct InterruptMask {
    special_control: bool,
    end_of_screen: bool,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Cursor {
    enabled: bool,
    column: u8,
    row: u8,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct LightPen {
    /// Levels sampled on the LPEN pin, from the last one in bit 0
    levels: u8,
    /// Character counter, along with the horizontal retrace flag (HR) in bit 7
    column: u8,
    row: u8,
}

/// Represents a µPD3301 CRT controller.
///
/// The signals related to the CPU and the DMA controller are asynchronous to the character clock,
/// and can be driven at any time between two calls to [`Upd3301::tick`].
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Upd3301 {
    format: ScreenFormat,
    display: Display,
    /// Whether the whole screen is reversed.
    reverse_screen: bool,
    cursor: Cursor,
    light_pen: LightPen,
    events: Events,
    interrupt_mask: InterruptMask,
    parameter: Parameter,
    pending_write: Option<PendingWrite>,

    raster: Raster,
    /// Frame counter for blinking
    frame: u8,

    /// The row buffers, one of which is displayed while the other is filled
    buffers: [RowBuffer; 2],
    /// Index of the row buffer being displayed
    displayed: usize,
    /// The row being transferred
    transfer: Option<Transfer>,
    dack: bool,
    /// Whether a special control character stopped transfers until the end of the frame.
    dma_stopped: bool,
    /// Whether a special control character stopped the display until the end of the frame.
    display_stopped: bool,
    /// Whether the display was running when the current row began.
    row_enabled: bool,

    /// Attributes in effect at the current character
    attributes: Attributes,
    /// Attributes in effect at the beginning of the row, which each line starts with
    row_attributes: Attributes,
    /// Position of the next attribute code in the FIFO
    next_code: usize,

    /// The outputs that go with the next positions of the raster counters, from the first one
    next_outputs: [Outputs; CHARACTER_DELAY],
    outputs: Outputs,
}

impl Default for Upd3301 {
    /// Returns a stopped controller. The chip has no reset pin, and its actual state is undefined at power-on.
    fn default() -> Self {
        let blank = Outputs { vsp: true, ..Outputs::default() };
        Upd3301 {
            format: ScreenFormat::default(),
            display: Display::Stopped,
            reverse_screen: false,
            cursor: Cursor::default(),
            light_pen: LightPen::default(),
            events: Events::default(),
            interrupt_mask: InterruptMask { special_control: true, end_of_screen: true },
            parameter: Parameter::None,
            pending_write: None,
            raster: Raster::default(),
            frame: 0,
            buffers: Default::default(),
            displayed: 0,
            transfer: None,
            dack: false,
            dma_stopped: false,
            display_stopped: false,
            row_enabled: false,
            attributes: Attributes::default(),
            row_attributes: Attributes::default(),
            next_code: 0,
            next_outputs: [blank.clone(), blank.clone()],
            outputs: blank,
        }
    }
}

impl Upd3301 {
    /// Returns the video outputs.
    pub fn outputs(&self) -> &Outputs {
        &self.outputs
    }

    /// Returns the level of the DMA request pin.
    ///
    /// It follows DACK immediately, whereas the data sheet allows a delay of up to 250 ns.
    pub fn drq(&self) -> bool {
        // An interrupt takes priority over DMA requests, which stop until the RESET INTERRUPT command enables them
        // again (technical memo, p. 84). This gives the CPU time to set up the DMA controller, and explains why the
        // text disappears when software enables the end of screen interrupt and never resets it, as MAME reports of
        // a PC-8801 program.
        let is_enabled = !self.events.special_control && !self.events.end_of_screen;
        let is_requested =
            self.transfer.as_ref().is_some_and(|transfer| transfer.is_requested(self.dack));
        is_enabled && is_requested
    }

    /// Returns the level of the interrupt pin.
    pub fn int(&self) -> bool {
        self.events.underrun || self.events.special_control || self.events.end_of_screen
    }

    /// Sets the level of the DMA acknowledge pin.
    pub fn set_dack(&mut self, dack: bool) {
        self.dack = dack;
    }

    /// Receives a byte from the DMA controller, which must have activated DACK.
    pub fn write_dma(&mut self, value: u8) {
        if !self.dack {
            return;
        }

        // A byte transferred while the cursor position is expected is mistaken for it (Interface, pp. 116-117, and
        // ASCII, February 1986, p. 179), which is why N-BASIC waits for the vertical retrace to write it. The byte is
        // assumed to be stored in the row buffer as well.
        if matches!(self.parameter, Parameter::CursorColumn | Parameter::CursorRow) {
            self.write_parameter(value);
        }

        let Some(transfer) = self.transfer.as_mut() else { return };

        let buffer = &mut self.buffers[self.displayed ^ 1];
        buffer.write(transfer.receive(), value, &self.format);

        if transfer.is_complete() {
            self.transfer = None;

            let special_control = buffer.special_control();
            self.dma_stopped |= special_control.stop_dma;
            self.events.special_control |=
                special_control.interrupt && !self.interrupt_mask.special_control;
        }
    }

    /// Begins a read, and returns the status register (A0 high) or a parameter (A0 low). The chip outputs it for as
    /// long as it is selected and RD is active.
    ///
    /// This does not change anything by itself: [`Self::end_read`] moves on to the next parameter once the read is
    /// over. Reading the status register does not have any effect, unlike on the Intel 8275.
    pub fn start_read(&self, address: u8) -> u8 {
        if address & 1 != 0 {
            return self.status();
        }

        // A PC-8801FH reads 0 when there is no parameter to return, according to okuyam2y (PC88_MiSTer #237).
        // The same is assumed of further reads after both coordinates of the light pen.
        match self.parameter {
            Parameter::LightPenColumn => self.light_pen.column,
            Parameter::LightPenRow => self.light_pen.row,
            _ => 0,
        }
    }

    /// Completes a read, when RD or CS becomes inactive.
    ///
    /// NEC does not specify when the chip moves on to the next parameter. It is assumed to wait for the end of the
    /// read, since the value would otherwise change while the CPU reads it. This is also when the 8257 toggles its
    /// first/last flip-flop, and when the 8275 resets its interrupt request after its status is read (Intel).
    pub fn end_read(&mut self, address: u8) {
        if address & 1 != 0 {
            return;
        }

        match self.parameter {
            Parameter::LightPenColumn => self.parameter = Parameter::LightPenRow,
            Parameter::LightPenRow => {
                // The second read resets LP, according to 月刊マイコン (January 1981, p. 128). The technical memo
                // (p. 84) only states that it is reset after the execution of the command.
                self.events.light_pen = false;
                self.parameter = Parameter::None;
            }
            _ => {}
        }
    }

    /// Writes a command (A0 high) or a parameter (A0 low).
    ///
    /// It takes effect on the second call to [`Upd3301::tick`], or just before the next write if it comes sooner,
    /// which would violate the timing requirements of the chip.
    pub fn write(&mut self, address: u8, value: u8) {
        if let Some(write) = self.pending_write.take() {
            self.execute_write(write);
        }
        self.pending_write = Some(PendingWrite { address, value, delay: WRITE_DELAY });
    }

    /// Advances by one character clock, on the rising edge of C CLK.
    ///
    /// All the output delays in the data sheet refer to this edge, so nothing is known to happen on the other one.
    /// `light_pen` is the level of the LPEN pin.
    pub fn tick(&mut self, light_pen: bool) {
        self.sample_light_pen(light_pen);

        if let Some(transfer) = &mut self.transfer {
            transfer.tick();
        }

        if self.raster.advance(&self.format) {
            self.begin_row();
            // A command that stops the display only blanks it from the next row on (technical memo, pp. 80 and 83).
            self.row_enabled = self.display == Display::Running;
        }

        if let Some(write) = &mut self.pending_write {
            write.delay -= 1;
        }
        if let Some(write) = self.pending_write.take_if(|write| write.delay == 0) {
            self.execute_write(write);
        }

        self.update_outputs();
    }

    /// Returns the value of the status register, as described by Enri.
    ///
    /// Reading it does not reset any bit: Enri gives a command to reset each of them, and okuyam2y read the underrun
    /// flag repeatedly on a PC-8801FH. Bits 7-5 are 0 in both cases, unlike in CSCP and MAME, which set bit 7. MAME
    /// also resets the other flags after a read, as on the Intel 8275.
    fn status(&self) -> u8 {
        // VE is set by the START DISPLAY command according to Enri and the technical memo, but okuyam2y noticed
        // that it still reads 0 right after the command, and reads 1 during the following frame. It is thus assumed
        // to be set when the display begins to operate, on the last row of the frame that receives the command.
        u8::from(self.display == Display::Running) << 4
            | u8::from(self.events.underrun) << 3
            | u8::from(self.events.special_control) << 2
            | u8::from(self.events.end_of_screen) << 1
            | u8::from(self.events.light_pen)
    }

    /// Applies the effects of a CPU write.
    fn execute_write(&mut self, PendingWrite { address, value, .. }: PendingWrite) {
        if address & 1 != 0 {
            self.execute_command(value);
        } else {
            self.write_parameter(value);
        }
    }

    /// Writes the parameter that follows the last command, if it expects one.
    fn write_parameter(&mut self, value: u8) {
        self.parameter = match self.parameter {
            Parameter::ScreenFormat(index) => {
                self.format.set_parameter(index, value);
                if index < 4 {
                    Parameter::ScreenFormat(index + 1)
                } else {
                    Parameter::None
                }
            }
            Parameter::CursorColumn => {
                self.cursor.column = value & 0x7F;
                Parameter::CursorRow
            }
            Parameter::CursorRow => {
                self.cursor.row = value & 0x3F;
                Parameter::None
            }
            _ => return,
        };
    }

    /// Executes a command, as described by Enri unless stated otherwise.
    fn execute_command(&mut self, command: u8) {
        self.parameter = Parameter::None;

        match command >> 5 {
            // RESET, or STOP DISPLAY when it is not followed by parameters
            0b000 => {
                self.display = Display::Stopped;
                self.transfer = None;
                self.reset_interrupts();
                // Observed by okuyam2y on a PC-8801FH (PC88_MiSTer #229 and #273)
                self.attributes = Attributes::default();
                self.row_attributes = Attributes::default();
                self.parameter = Parameter::ScreenFormat(0);
            }
            // START DISPLAY
            0b001 => {
                // It is the only command that resets the underrun flag according to Enri and the technical memo
                // (p. 85), which explicitly exclude it from the effects of RESET (p. 80). okuyam2y mentions that it
                // lasts "until a CRTC reset or start command", but not whether RESET was tried on its own.
                self.events.underrun = false;
                self.reverse_screen = command & 1 != 0;
                // The command does not disturb a display that is already running: software sends it at any time to
                // reverse the screen of the PC-8001, or to restore it (月刊マイコン, January 1981, p. 129).
                if self.display == Display::Stopped {
                    self.display = Display::Starting;
                }
            }
            // SET INTERRUPT MASK
            0b010 => {
                // A pending interrupt is assumed to remain, as this command is not among those that reset its flag
                // (technical memo, p. 85).
                self.interrupt_mask.special_control = command & 2 != 0;
                self.interrupt_mask.end_of_screen = command & 1 != 0;
            }
            // READ LIGHT PEN
            0b011 => self.parameter = Parameter::LightPenColumn,
            // LOAD CURSOR POSITION
            0b100 => {
                self.cursor.enabled = command & 1 != 0;
                self.parameter = Parameter::CursorColumn;
            }
            // RESET INTERRUPT
            0b101 => self.reset_interrupts(),
            // RESET COUNTERS
            0b110 => {
                // All the counters are held in their initial state for one character, which is the one output on this
                // clock. It corresponds to the top left corner of the screen on the Intel 8275. The ongoing transfer is
                // dropped, since its bytes are counted as well. What happens to a running display is otherwise unknown:
                // it simply continues from there, without data for the first rows.
                self.raster = Raster::default();
                self.transfer = None;
                self.reset_interrupts();
            }
            // Undocumented
            _ => {}
        }
    }

    /// Resets the interrupts that are not caused by an underrun.
    fn reset_interrupts(&mut self) {
        self.events.special_control = false;
        self.events.end_of_screen = false;
    }

    /// Records the values of the counters after a rising edge of LPEN.
    ///
    /// They are then held for as long as LP is set (月刊マイコン, January 1981, p. 128), so a new signal cannot replace
    /// them before the CPU has read both. What is recorded during the vertical retrace is not documented. The row is
    /// taken to be that of the internal counter, which starts over, and HR to only stand for the horizontal retrace.
    fn sample_light_pen(&mut self, level: bool) {
        self.light_pen.levels = self.light_pen.levels << 1 | u8::from(level);
        if self.light_pen.levels >> LIGHT_PEN_DELAY & 0b11 == 0b01 && !self.events.light_pen {
            self.light_pen.column =
                u8::from(self.raster.horizontal_retrace) << 7 | self.raster.character & 0x7F;
            self.light_pen.row = self.raster.row & 0x3F;
            self.events.light_pen = true;
        }
    }

    /// Handles the transition to another row, which occurs at the beginning of a horizontal retrace.
    fn begin_row(&mut self) {
        self.attributes.end_row();
        self.row_attributes = self.attributes;

        let row = self.raster.row;
        if self.raster.vertical_retrace {
            if row == 0 {
                self.display_stopped = false;
                // Enri equates this interrupt with the beginning of the vertical retrace. The Intel 8275 requests it
                // as early as the beginning of the last row.
                self.events.end_of_screen |=
                    self.display == Display::Running && !self.interrupt_mask.end_of_screen;
            }
            return;
        }

        if row == 0 {
            self.frame = (self.frame + 1) % (4 * self.format.blink_unit);
        } else {
            // The row that holds the special control character is itself displayed.
            self.display_stopped |= self.buffers[self.displayed].special_control().stop_display;
        }

        if self.format.is_row_displayed(row) {
            if self.transfer.take().is_some() {
                // The row to display was not entirely received. This deadline matches the observations of okuyam2y: an
                // underrun occurs when a row takes longer to transfer than to display, or when the DMA controller is
                // disabled for the duration of a row, but not if it is only disabled during the vertical retrace.
                self.events.underrun = true;
                self.display = Display::Stopped;
            }

            // The buffers are swapped even if nothing was transferred. As a consequence, the last two rows are repeated
            // in turn after a special control character stops transfers, as okuyam2y observed (PC88_MiSTer #273).
            self.displayed ^= 1;
        }

        let is_last_row = row + 1 >= self.format.rows;
        if is_last_row {
            // On a PC-8801FH, no row is transferred between the command that starts the display and this request, and
            // the last row is the only one to appear on that frame (okuyam2y, PC88_MiSTer #265 and #271). It was seen
            // to hold the same contents as the row being transferred, for a reason that is not known. 内藤時浩 noticed
            // a ghost at the bottom left of the screen of a PC-8001 as well. Here, the row shows what was left in the
            // row buffer. This amounts to the same thing when 25 rows are restarted during the vertical retrace, since
            // the number of swaps is odd, but not in general: 20 rows end with the previous last row.
            if self.display == Display::Starting {
                self.display = Display::Running;
            }
            self.dma_stopped = false;
        }

        // The last row is followed by the first one of the next frame, which is always displayed.
        let is_next_displayed = is_last_row || self.format.is_row_displayed(row + 1);
        if is_next_displayed && self.display == Display::Running && !self.dma_stopped {
            self.transfer = Some(Transfer::new(&self.format));
        }
    }

    /// Updates the video outputs, prepares those of the character at the current position, and moves on to the next
    /// attributes.
    fn update_outputs(&mut self) {
        let Raster { character, line, row, horizontal_retrace, vertical_retrace } = self.raster;

        let is_displayed = !horizontal_retrace && !vertical_retrace;
        let is_visible = is_displayed
            && self.row_enabled
            && !self.display_stopped
            && self.format.is_row_displayed(row);

        // VSP is active in the retrace intervals (LSI handbook). The other outputs are not documented. Characters and
        // attributes are not output here, since the PC-8001 requires RVV to be inactive to blank the screen.
        let mut outputs = if is_visible {
            self.character_outputs(character, line, row)
        } else {
            Outputs { vsp: true, ..Outputs::default() }
        };
        outputs.lc = if self.format.color && !horizontal_retrace {
            self.attributes.color
        } else {
            line & 0x0F
        };

        let [first, second] = &mut self.next_outputs;
        self.outputs = Outputs {
            hrtc: horizontal_retrace,
            vrtc: vertical_retrace,
            ..mem::replace(first, mem::replace(second, outputs))
        };
    }

    /// Returns the outputs for a visible character with its attributes, except for LC.
    fn character_outputs(&mut self, column: u8, line: u8, row: u8) -> Outputs {
        // Attributes are read again on each line of the row.
        if column == 0 {
            self.attributes = self.row_attributes;
            self.next_code = 0;
        }

        let buffer = &self.buffers[self.displayed];
        let cell = buffer.cell(column);
        if cell.reads_attribute && !self.format.non_transparent {
            if let Some(code) = buffer.code(self.next_code) {
                self.attributes.apply(code, self.format.color);
            }
            self.next_code += 1;
        }

        // In the non-transparent mode, attribute codes are distinguished from characters by bit 7, and occupy a
        // position on the screen, where VSP is active (LSI handbook). Their other bits are those of monochrome codes
        // (Enri). The codes are assumed to affect the characters that follow, like visible field attributes on the
        // Intel 8275. CSCP only looks for them at odd columns, where software can hide them when the machine displays
        // 40 characters per row (PC-Techknow 8801mkII, p. 91). The chip has no such mode.
        let is_attribute = self.format.non_transparent && cell.character & 0x80 != 0;

        let attributes = &self.attributes;
        let is_last_line = line + 1 >= self.format.lines;
        let outputs = Outputs {
            cc: cell.character,
            csr: self.is_cursor_active(column, line, row),
            rvv: attributes.reverse != self.reverse_screen,
            vsp: attributes.secret || attributes.blink && self.blink_phase() == 0 || is_attribute,
            // The vertical line is output on SL0 (LSI handbook, p. 121). The PC-8001 has no circuit for this pin nor
            // for HLGT, so both attributes have no effect there (月刊マイコン, February 1981, p. 165).
            sl0: attributes.vertical_line,
            // The overline appears on the first line of a row and the underline on the last one, regardless of their
            // number (okuyam2y, PC88_MiSTer #98, #269 and #278).
            sl12: attributes.overline && line == 0 || attributes.underline && is_last_line,
            hlgt: attributes.highlight,
            gpa: attributes.general_purpose,
            ..Outputs::default()
        };

        self.attributes.end_character();
        if is_attribute {
            self.attributes.apply(cell.character & 0x7F, false);
        }
        outputs
    }

    /// Returns the current phase of the attribute blinking period, from 0 to 3.
    ///
    /// Blinking characters are hidden during 1 phase out of 4, and the blinking cursor during 1 phase out of 2
    /// (Enri). Which phases these are is not documented, and only shows in whether the cursor and the characters
    /// disappear together. They do here, as in M88: both are hidden in the first phase, and the cursor in the third
    /// one as well.
    fn blink_phase(&self) -> u8 {
        self.frame / self.format.blink_unit % 4
    }

    /// Returns whether the cursor is visible on a line of the given character.
    ///
    /// The block cursor is output on CSR like the underline cursor, unlike the one of the Intel 8275, even though Enri
    /// names it a reverse block: the format of the cursor determines the mode of CSR, and RVV only depends on the START
    /// DISPLAY command and on the reverse attribute (LSI handbook, p. 121).
    fn is_cursor_active(&self, column: u8, line: u8, row: u8) -> bool {
        // The position of the underline cursor is unknown. It is assumed to be the same as that of the underline
        // attribute.
        let is_on_line = self.format.block_cursor
            || self.format.lines >= UNDERLINE_CURSOR_MIN_LINES && line + 1 >= self.format.lines;
        let is_lit = !self.format.cursor_blinks || self.blink_phase() % 2 != 0;

        self.cursor.enabled
            && (column, row) == (self.cursor.column, self.cursor.row)
            && is_on_line
            && is_lit
    }
}
