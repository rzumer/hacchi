//! An emulator of a printer with a parallel interface, such as those of the NEC PC-8001.
//!
//! No manual of NEC's printers was found with the timing of their interface, so it is that of the C.Itoh 8510A, a dot
//! matrix printer of the same years (User's Manual, November 1982, pp. 22-25).

use std::collections::VecDeque;

/// A printer, which keeps the bytes that it prints instead of putting them on paper.
///
/// It reads the data lines when STROBE becomes active, then acknowledges the byte with a pulse on ACK. It is BUSY in
/// between, from the beginning of STROBE to that of ACK. This is the signal that the 8510A calls INPUT BUSY, which is
/// the one that it sends on the BUSY pin of its connector unless a jumper is moved.
///
/// The bytes wait in a buffer until they are printed, which takes as long as it does for the 8510A. Once the buffer is
/// full, the printer stays busy and does not acknowledge the last byte until there is room again (p. 25).
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Printer {
    input_rate: u64,
    /// The bytes that were received and have yet to be printed, and the number of print commands among them.
    buffer: VecDeque<u8>,
    print_commands: usize,
    /// The byte that is being printed, and the number of periods of the input rate until it is done.
    printing: u8,
    printing_periods: u64,
    /// The number of characters printed on the current line.
    column: usize,
    printed: Vec<u8>,
    /// The last state of STROBE, which is unknown until the printer is first told about it.
    is_strobe_active: Option<bool>,
    /// The number of periods of the input rate until the end of the ACK pulse, which only begins once the last
    /// [`Self::ack_periods`] of them remain.
    remaining_periods: u64,
}

impl Printer {
    /// The delay between the end of STROBE and the ACK pulse, in microseconds. The manual only gives its maximum,
    /// which is 2 ms, so this is what the printer takes for every byte.
    const ACK_DELAY: u64 = 2000;
    /// The duration of the ACK pulse, in tenths of a microsecond: 5.5 µs.
    const ACK_DURATION: u64 = 55;

    /// The size of the buffer in bytes, without the optional extension (p. 21).
    const BUFFER_SIZE: usize = 1024;
    /// The number of characters in a line at the pitch that the printer starts with, 10 per inch.
    const LINE_LENGTH: usize = 80;
    /// The speed of the head in characters per second at that pitch (p. 60).
    const CHARACTERS_PER_SECOND: u64 = 120;
    /// The number of whole lines that are printed in a minute (p. 60). This is less than the speed of the head allows,
    /// as the head has to stop and the paper to move between lines.
    const LINES_PER_MINUTE: u64 = 63;
    /// The duration of a line feed in milliseconds, which the manual gives as a maximum (p. 60).
    const LINE_FEED_DURATION: u64 = 100;
    /// The print command and the line feed command.
    const CARRIAGE_RETURN: u8 = 0x0D;
    const LINE_FEED: u8 = 0x0A;

    /// Returns a printer whose inputs are given at `input_rate`, in Hz.
    pub fn new(input_rate: u64) -> Self {
        Self {
            input_rate,
            buffer: VecDeque::new(),
            print_commands: 0,
            printing: 0,
            printing_periods: 0,
            column: 0,
            printed: Vec::new(),
            is_strobe_active: None,
            remaining_periods: 0,
        }
    }

    /// Receives the state of the data lines and of STROBE for one period of the input rate.
    pub fn tick(&mut self, data: u8, is_strobe_active: bool) {
        // The byte that filled the buffer is only acknowledged once another one has left it.
        let is_full = self.buffer.len() >= Self::BUFFER_SIZE;
        if !(is_full && self.remaining_periods == self.ack_periods() + 1) {
            self.remaining_periods = self.remaining_periods.saturating_sub(1);
        }

        match (self.is_strobe_active.replace(is_strobe_active), is_strobe_active) {
            // A byte that is sent although the printer is busy with a full buffer is lost.
            (Some(false), true) if !is_full => {
                self.buffer.push_back(data);
                self.print_commands += usize::from(data == Self::CARRIAGE_RETURN);
            }
            (Some(true), false) => {
                self.remaining_periods =
                    self.input_rate * Self::ACK_DELAY / 1_000_000 + self.ack_periods();
            }
            _ => {}
        }

        self.print();
    }

    /// Prints for one period of the input rate.
    ///
    /// The printer starts in its logic seek mode, in which characters wait in the buffer until a print command comes,
    /// or until they make a whole line (p. 46). Other commands are carried out as soon as they come first.
    fn print(&mut self) {
        if self.printing_periods > 0 {
            self.printing_periods -= 1;
            if self.printing_periods == 0 {
                self.printed.push(self.printing);
            }
            return;
        }

        let is_line_whole = self.column + self.buffer.len() >= Self::LINE_LENGTH;
        let is_line_ready = self.print_commands > 0 || is_line_whole;
        let Some(byte) = self.buffer.front().copied().filter(|byte| *byte < b' ' || is_line_ready)
        else {
            return;
        };
        self.buffer.pop_front();
        self.print_commands -= usize::from(byte == Self::CARRIAGE_RETURN);
        self.column = match byte {
            Self::CARRIAGE_RETURN => 0,
            b' '.. => (self.column + 1) % Self::LINE_LENGTH,
            _ => self.column,
        };
        self.printing = byte;
        self.printing_periods = self.printing_duration(byte);
        if self.printing_periods == 0 {
            self.printed.push(byte);
        }
    }

    /// Returns the time that the given byte takes to print, in periods of the input rate.
    ///
    /// A character takes the time that the head needs to pass over it, and a line feed its maximum duration. The rate
    /// of whole lines tells how long the rest takes: 63 lines of 80 characters per minute leave 286 ms per line
    /// besides its characters, and 186 ms besides its line feed. This is taken to be the duration of the print
    /// command that ends the line, during which the head stops and turns back. Other commands take no time.
    fn printing_duration(&self, byte: u8) -> u64 {
        let line = 60 * self.input_rate / Self::LINES_PER_MINUTE;
        let characters = Self::LINE_LENGTH as u64 * self.input_rate / Self::CHARACTERS_PER_SECOND;
        let line_feed = self.input_rate * Self::LINE_FEED_DURATION / 1000;
        match byte {
            Self::CARRIAGE_RETURN => line - characters - line_feed,
            Self::LINE_FEED => line_feed,
            b' '.. => self.input_rate / Self::CHARACTERS_PER_SECOND,
            _ => 0,
        }
    }

    /// Returns the duration of the ACK pulse in periods of the input rate.
    fn ack_periods(&self) -> u64 {
        (self.input_rate * Self::ACK_DURATION).div_ceil(10_000_000)
    }

    /// Returns whether BUSY is active, which means that the printer cannot receive a byte. The 8510A takes up to
    /// 400 ns to raise it once STROBE is active, which is neglected.
    pub fn is_busy(&self) -> bool {
        self.is_strobe_active == Some(true) || self.remaining_periods > self.ack_periods()
    }

    /// Returns whether ACK is active.
    pub fn is_acknowledging(&self) -> bool {
        (1..=self.ack_periods()).contains(&self.remaining_periods)
    }

    /// Removes and returns the bytes printed since the last call.
    pub fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.printed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u64 = 1_000_000;

    /// Sends a byte with a strobe of 2 periods, then waits for the printer to be ready. Returns the time that this
    /// took, in periods.
    fn send(printer: &mut Printer, byte: u8) -> u64 {
        printer.tick(byte, false);
        printer.tick(byte, true);
        printer.tick(byte, true);
        let mut periods = 3;
        while printer.is_busy() {
            printer.tick(0, false);
            periods += 1;
        }
        periods
    }

    /// A byte is read at the beginning of STROBE, and acknowledged for 5.5 µs, 2 ms after its end. The printer is busy
    /// from the former to the beginning of the latter.
    #[test]
    fn byte() {
        let mut printer = Printer::new(RATE);
        printer.tick(0x41, false);
        assert!(!printer.is_busy());
        printer.tick(0x42, true);
        assert!(printer.is_busy());
        printer.tick(0x43, true);
        assert!(printer.is_busy());

        let states: Vec<_> = (0..2100)
            .map(|_| {
                printer.tick(0, false);
                (printer.is_busy(), printer.is_acknowledging())
            })
            .collect();
        let busy: Vec<_> = (0..2100).filter(|index| states[*index].0).collect();
        let acknowledged: Vec<_> = (0..2100).filter(|index| states[*index].1).collect();
        assert_eq!((0..2000).collect::<Vec<_>>(), busy);
        assert_eq!((2000..2006).collect::<Vec<_>>(), acknowledged);
    }

    /// Characters are only printed once a print command follows them, at 120 per second. A whole line with its line
    /// feed would take 1/63 of a minute.
    #[test]
    fn line() {
        let mut printer = Printer::new(RATE);
        for byte in [b'A'; 79] {
            send(&mut printer, byte);
        }
        (0..1_000_000).for_each(|_| printer.tick(0, false));
        assert!(printer.take_output().is_empty());

        send(&mut printer, b'\r');
        send(&mut printer, b'\n');
        let mut times = vec![];
        for time in 0..1_000_000u64 {
            printer.tick(0, false);
            times.extend(std::iter::repeat_n(time, printer.take_output().len()));
        }
        assert_eq!(81, times.len());
        assert!((times[1] - times[0]).abs_diff(RATE / 120) <= 1, "{times:?}");
        // The first character began to print when the print command came, 2 strobes and their delays earlier. The line
        // is one character short of a whole one.
        let duration = times[80] + 2 * 2003;
        assert!(duration.abs_diff(60 * RATE / 63 - RATE / 120) <= 100, "{duration}");
    }

    /// The printer stays busy once its buffer is full, until it has printed a character.
    #[test]
    fn full_buffer() {
        let mut printer = Printer::new(RATE);
        // Lines of 80 characters begin to print while the rest is sent, which takes 2 ms per byte.
        let mut longest = 0;
        let mut sent = 0;
        while longest < 3000 {
            longest = send(&mut printer, b'A');
            sent += 1;
        }
        // Printing a character takes 8.3 ms, which is the time to wait for room in the buffer.
        assert!(sent > Printer::BUFFER_SIZE, "{sent}");
        assert!(longest <= RATE / 120 + 2010, "{longest}");

        (0..10_000_000).for_each(|_| printer.tick(0, false));
        assert_eq!(sent / 80 * 80, printer.take_output().len());
    }
}
