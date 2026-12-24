//! The connector of a serial port, and a link that connects it to the host and exchanges bytes with the machine through
//! its data lines.
//!
//! The link stands for a device at the other end of the cable that is set for the same format of characters as the
//! USART of the port, and that runs from the same clock. It thus turns what the machine sends into bytes of its data
//! bits, without their framing and parity bits, and sends the bytes of the host to the machine with the framing and
//! the parity that the machine expects. The machine therefore never sees a parity error, and the host never has to
//! deal with a parity bit. A program that uses 7 data bits with even parity, for example, exchanges 7-bit ASCII with
//! the host, like with a terminal that is set for that format.
//!
//! It works on the levels of the lines of the connector, so that the machine sees the start bit, the data bits, the
//! parity bit and the stop bits of each byte at the times where a real device would put them.
//!
//! The RTS and DTR lines of the machine go to the CTS and DSR inputs of the device, as through a crossed cable. The
//! device only starts to send a character while both are active, so that a program can pause it by turning either one
//! off. The bytes of the host wait in the meantime. N-BASIC, for one, activates both lines in its terminal mode
//! (`TERM`), and turns them off while the USART serves the cassette interface. The device itself never pauses the
//! machine.

use crate::usart::{CharacterFormat, I8251};
use std::collections::VecDeque;

/// The lines of a serial connector that the machine reads, as their levels on the connector. By default, they are all
/// high, as on a PC-8001 with nothing connected: it pulls up CTS, DSR and CD (R49, R45 and R73), and leaves RxD
/// floating. The PC-8001mkII takes RxD as low instead.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct SerialInputs {
    /// Received data. It is low for a 1, and when the line is idle.
    pub rxd: bool,
    /// Clear to send. It lets the machine send data when it is high.
    pub cts: bool,
    /// Data set ready. It is bit 7 of the status of the USART.
    pub dsr: bool,
    /// Carrier detect. The PC-8001 reads it from bit 2 of port 40 while its serial connector is selected, and the
    /// PC-8001mkII reads its inverse.
    pub cd: bool,
}

impl Default for SerialInputs {
    fn default() -> Self {
        Self { rxd: true, cts: true, dsr: true, cd: true }
    }
}

/// The lines of a serial connector that the machine drives, as their levels on the connector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SerialOutputs {
    /// Transmitted data. It is low for a 1, and when the line is idle.
    pub txd: bool,
    /// Request to send. It is high while the output of the USART is active.
    pub rts: bool,
    /// Data terminal ready. It is high while the output of the USART is active.
    pub dtr: bool,
}

impl From<&I8251> for SerialOutputs {
    /// Returns the lines of a connector that a USART drives through inverters. Its RTS and DTR outputs are active low,
    /// so their lines are high while they are active.
    fn from(usart: &I8251) -> Self {
        Self { txd: !usart.txd(), rts: usart.rts(), dtr: usart.dtr() }
    }
}

/// A serial connector, along with the link that is connected to it, if any, which then drives the lines that the
/// machine reads.
#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct Connector {
    /// The lines that the machine reads while no link is connected.
    pub lines: SerialInputs,
    /// The link is boxed so that connectors do not take much more space when there is none.
    pub link: Option<Box<Link>>,
}

impl Connector {
    /// Returns the lines that the machine reads.
    pub fn inputs(&self) -> SerialInputs {
        self.link.as_deref().map_or(self.lines, Link::inputs)
    }

    /// Passes an edge of the clock of the port on to the link, given the lines that the machine drives and the format
    /// of its characters, if it is set. The USART goes through it first, so that the data of each one is sampled before
    /// it changes.
    pub fn clock_edge(
        &mut self,
        is_rising: bool,
        outputs: SerialOutputs,
        format: Option<CharacterFormat>,
    ) {
        if let Some(link) = &mut self.link {
            if is_rising {
                link.rising_edge(outputs, format);
            } else {
                link.falling_edge(outputs, format);
            }
        }
    }
}

/// A character that is being sent or received, as the levels of its bits from the first one, where a 1 is a mark.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Character {
    format: CharacterFormat,
    /// The bits that remain to be sent, from the next one, or those received so far, from the first one.
    bits: u16,
    /// The number of bits that remain, including the start bit and the stop bit.
    length: u8,
    /// The number of clock periods that remain until the next bit is sent or sampled.
    clocks: u8,
}

impl Character {
    /// Returns a character to send, which holds as many of the lowest bits of a byte as there are data bits.
    fn new(format: CharacterFormat, byte: u8) -> Self {
        let data = byte & (0xFF >> (8 - format.data_bits));
        let length = character_length(&format);
        // The start bit is a 0, and the stop bit a 1. The parity bit precedes the latter.
        let mut bits = u16::from(data) << 1 | 1 << (length - 1);
        if let Some(parity) = format.parity {
            bits |= u16::from(parity.bit(data)) << (length - 2);
        }
        Self { format, bits, length, clocks: 0 }
    }
}

/// Returns the number of bits in a character, including its start bit, its parity bit, if any, and one stop bit.
fn character_length(format: &CharacterFormat) -> u8 {
    1 + format.data_bits + u8::from(format.parity.is_some()) + 1
}

/// A link between a serial port and the host.
///
/// It goes through the edges of the clock of the port, which gives the time of each bit, along with the format of
/// characters: [`Self::rising_edge`] samples what the machine sends, and [`Self::falling_edge`] changes what it
/// receives. The machine samples its data input on rising edges, so this one is stable by then.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Link {
    /// The bytes of the host that wait to be sent to the machine.
    pending: VecDeque<u8>,
    /// The bytes that the machine has sent, which the host has yet to take.
    received: Vec<u8>,
    /// The character that is being sent to the machine, if any.
    sending: Option<Character>,
    /// The character that is being received from the machine, if any.
    receiving: Option<Character>,
    /// The level of the data sent to the machine, which is a mark when the line is idle.
    is_marking: bool,
    /// The number of clock periods for which the line has been idle since the link was connected, until a character is
    /// sent.
    idle_clocks: u16,
}

impl Default for Link {
    fn default() -> Self {
        Self {
            pending: VecDeque::new(),
            received: Vec::new(),
            sending: None,
            receiving: None,
            is_marking: true,
            idle_clocks: 0,
        }
    }
}

impl Link {
    /// Puts bytes in the queue of those to send to the machine. Only as many of their lowest bits as the machine
    /// takes data bits are sent.
    pub fn send(&mut self, bytes: &[u8]) {
        self.pending.extend(bytes);
    }

    /// Returns the number of bytes that have yet to be sent to the machine, including the one that is being sent.
    pub fn pending_len(&self) -> usize {
        self.pending.len() + usize::from(self.sending.is_some())
    }

    /// Removes and returns the bytes that the machine has sent since the last call.
    pub fn take_received(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.received)
    }

    /// Returns the lines of the connector that the link drives. The device is always ready to receive, so that the
    /// control lines are active, and it sends a mark between characters.
    pub fn inputs(&self) -> SerialInputs {
        SerialInputs { rxd: !self.is_marking, cts: true, dsr: true, cd: true }
    }

    /// Goes through a rising edge of the clock, given the lines that the machine drives and the format of its
    /// characters, if it is set. Each bit is sampled at its center, which is half a bit after the edge where the line
    /// was first seen spacing, and a whole number of bits after it.
    pub fn rising_edge(&mut self, outputs: SerialOutputs, format: Option<CharacterFormat>) {
        let is_marking = !outputs.txd;
        if self.receiving.is_none() {
            let Some(format) = format.filter(|_| !is_marking) else { return };
            let length = character_length(&format);
            self.receiving =
                Some(Character { format, bits: 0, length, clocks: format.clock_factor / 2 });
        }

        let Some(character) = &mut self.receiving else { return };
        if character.length == 0 {
            // A break ends once the line is marking again.
            if is_marking {
                self.receiving = None;
            }
            return;
        }
        if character.clocks > 0 {
            character.clocks -= 1;
            return;
        }
        character.clocks = character.format.clock_factor - 1;
        let index = character_length(&character.format) - character.length;
        character.bits |= u16::from(is_marking) << index;
        character.length -= 1;

        // A start bit that does not last until its center is noise. A character whose stop bit is spacing is a break
        // or noise as well, which the host cannot be told about, so it is dropped. The next start bit can then only
        // come after a mark, or the end of a break could be taken for a character.
        if index == 0 && is_marking {
            self.receiving = None;
        } else if character.length == 0 && is_marking {
            let data = character.bits >> 1 & ((1 << character.format.data_bits) - 1);
            self.received.push(data as u8);
            self.receiving = None;
        }
    }

    /// Goes through a falling edge of the clock, which starts the next bit to send when the last one is over, given the
    /// lines that the machine drives and the format of its characters, if it is set. The next byte, if any, follows the
    /// stop bits of the last one right away, as long as RTS and DTR are active and there is a format. A character that
    /// has started goes on to its end, as with an 8251A.
    ///
    /// The first byte only goes out once the line has been idle for as long as a character lasts. The machine sees a
    /// space on a line that nothing drives, which a USART takes for the bits of a character, so it would otherwise
    /// take a byte that comes right after the link is connected for the end of that character.
    pub fn falling_edge(&mut self, outputs: SerialOutputs, format: Option<CharacterFormat>) {
        if let Some(character) = &mut self.sending {
            character.clocks -= 1;
            if character.clocks > 0 {
                return;
            }
        }
        let is_settled = |format: &CharacterFormat| {
            let length = u16::from(character_length(format) - 1);
            self.idle_clocks
                >= length * u16::from(format.clock_factor) + u16::from(format.stop_clocks)
        };
        if self.sending.as_ref().is_none_or(|character| character.length == 0) {
            let is_machine_ready = outputs.rts && outputs.dtr;
            let format = format.filter(|format| is_machine_ready && is_settled(format));
            self.sending =
                format.and_then(|format| Some(Character::new(format, self.pending.pop_front()?)));
        }

        let Some(character) = &mut self.sending else {
            self.is_marking = true;
            self.idle_clocks = self.idle_clocks.saturating_add(1);
            return;
        };
        self.idle_clocks = u16::MAX;
        self.is_marking = character.bits & 1 != 0;
        character.bits >>= 1;
        character.length -= 1;
        character.clocks = if character.length == 0 {
            character.format.stop_clocks
        } else {
            character.format.clock_factor
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usart::Parity;

    /// 7 data bits, even parity, 1 stop bit, with a clock factor of 16.
    const FORMAT: CharacterFormat = CharacterFormat {
        clock_factor: 16,
        data_bits: 7,
        parity: Some(Parity::Even),
        stop_clocks: 16,
    };

    /// The lines of a machine that is ready to receive, and that does not send anything.
    const READY: SerialOutputs = SerialOutputs { txd: false, rts: true, dtr: true };

    /// Returns a link whose line has been idle for longer than any character.
    fn settled_link() -> Link {
        let mut link = Link::default();
        for _ in 0..1000 {
            link.falling_edge(READY, None);
        }
        link
    }

    /// Returns the levels of the data that the link sends in the given number of clock periods, where a 1 is a mark, to
    /// a machine that drives the given lines.
    fn send_to(
        outputs: SerialOutputs,
        link: &mut Link,
        format: CharacterFormat,
        periods: usize,
    ) -> Vec<bool> {
        (0..periods)
            .map(|_| {
                link.falling_edge(outputs, Some(format));
                let level = !link.inputs().rxd;
                link.rising_edge(outputs, Some(format));
                level
            })
            .collect()
    }

    /// Returns the levels of the data that the link sends to a machine that is ready.
    fn send(link: &mut Link, format: CharacterFormat, periods: usize) -> Vec<bool> {
        send_to(READY, link, format, periods)
    }

    /// Returns the levels of the bits of a character, each one for a number of clock periods.
    fn waveform(bits: &str, clocks: usize, stop_clocks: usize) -> Vec<bool> {
        let bits: Vec<_> = bits.chars().filter(|c| !c.is_whitespace()).map(|c| c == '1').collect();
        let (stop, bits) = bits.split_last().unwrap();
        let mut levels: Vec<_> =
            bits.iter().flat_map(|bit| std::iter::repeat_n(*bit, clocks)).collect();
        levels.extend(std::iter::repeat_n(*stop, stop_clocks));
        levels
    }

    /// Feeds levels to the link as what the machine sends, one per clock period, and returns what it received.
    fn receive(link: &mut Link, format: CharacterFormat, levels: &[bool]) -> Vec<u8> {
        for level in levels {
            let outputs = SerialOutputs { txd: !level, ..READY };
            link.falling_edge(outputs, Some(format));
            link.rising_edge(outputs, Some(format));
        }
        link.take_received()
    }

    /// Bytes go out with a start bit, their data bits from the lowest one, the parity bit and the stop bits, each one
    /// for as many clock periods as the format says. The bits that do not fit in a character are left out.
    #[test]
    fn sending() {
        let mut link = settled_link();
        link.send(&[b'A', 0x80 | b'C']);
        // A has 2 ones, and C has 3.
        let mut expected = waveform("0 1000001 0 1", 16, 16);
        expected.extend(waveform("0 1100001 1 1", 16, 16));
        expected.extend([true; 16]);
        assert_eq!(expected, send(&mut link, FORMAT, expected.len()));
        assert_eq!(0, link.pending_len());

        let odd = CharacterFormat {
            clock_factor: 1,
            data_bits: 5,
            parity: Some(Parity::Odd),
            stop_clocks: 2,
        };
        link.send(&[0x03]);
        assert_eq!(waveform("0 11000 1 1", 1, 2), send(&mut link, odd, 9));

        // 1.5 stop bits last for 24 periods with a clock factor of 16, before the next start bit.
        let eight_bits =
            CharacterFormat { clock_factor: 16, data_bits: 8, parity: None, stop_clocks: 24 };
        link.send(&[0xFF, 0x00]);
        let mut expected = waveform("0 11111111 1", 16, 24);
        expected.extend(waveform("0 00000000 1", 16, 24));
        assert_eq!(expected, send(&mut link, eight_bits, expected.len()));
    }

    /// Nothing is sent until the machine has a format of characters.
    #[test]
    fn unknown_format() {
        let mut link = Link::default();
        link.send(&[0x00]);
        for _ in 0..1000 {
            link.falling_edge(READY, None);
            assert!(!link.inputs().rxd);
        }
        assert_eq!(1, link.pending_len());
        assert_eq!(waveform("0 0000000 0 1", 16, 16), send(&mut link, FORMAT, 160));
    }

    /// The first byte waits for the line to have been idle for a character, here of 10 bits of 16 periods, since the
    /// link was connected. The next ones do not wait.
    #[test]
    fn settling() {
        let mut link = Link::default();
        link.send(b"AA");
        let mut expected = vec![true; 160];
        expected.extend(waveform("0 1000001 0 1", 16, 16));
        expected.extend(waveform("0 1000001 0 1", 16, 16));
        assert_eq!(expected, send(&mut link, FORMAT, expected.len()));
    }

    /// Turning off RTS or DTR lets the character that is being sent end, then keeps the next one from starting until both
    /// are on again.
    #[test]
    fn pausing() {
        let characters = [waveform("0 1000001 0 1", 16, 16), waveform("0 1100001 1 1", 16, 16)];
        for paused in [
            SerialOutputs { rts: false, ..READY },
            SerialOutputs { dtr: false, ..READY },
            SerialOutputs { rts: false, dtr: false, ..READY },
        ] {
            let mut link = settled_link();
            link.send(b"AC");
            assert_eq!(characters[0][..40], send(&mut link, FORMAT, 40));
            assert_eq!(characters[0][40..], send_to(paused, &mut link, FORMAT, 120));
            assert_eq!([true; 500][..], send_to(paused, &mut link, FORMAT, 500));
            assert_eq!(1, link.pending_len());
            assert_eq!(characters[1], send(&mut link, FORMAT, 160));
        }
    }

    /// The bytes that the machine sends are their data bits, whatever their parity.
    #[test]
    fn receiving() {
        let mut link = Link::default();
        let mut levels = vec![true; 5];
        levels.extend(waveform("0 1000001 0 1", 16, 16));
        levels.extend(waveform("0 1100001 0 1", 16, 16));
        assert_eq!(vec![b'A', b'C'], receive(&mut link, FORMAT, &levels));

        let fast = CharacterFormat { clock_factor: 1, data_bits: 8, parity: None, stop_clocks: 1 };
        let levels = waveform("0 01010101 1 0 11110000 1", 1, 1);
        assert_eq!(vec![0xAA, 0x0F], receive(&mut link, fast, &levels));
    }

    /// Bits are sampled at their center, so that a character that is a bit late or early is still received.
    #[test]
    fn sampling() {
        let mut link = Link::default();
        let mut levels = waveform("0 1000001 0 1", 16, 16);
        // The start bit is 7 periods short, so that each bit is sampled a period before its end.
        levels.drain(..7);
        assert_eq!(vec![b'A'], receive(&mut link, FORMAT, &levels));
        // A start bit that is shorter than half a bit is noise, after which the next one is found.
        let mut levels = vec![false; 7];
        levels.extend([true; 4]);
        levels.extend(waveform("0 1000001 0 1", 16, 16));
        assert_eq!(vec![b'A'], receive(&mut link, FORMAT, &levels));
    }

    /// A character without its stop bit is dropped.
    #[test]
    fn framing_error() {
        let mut link = Link::default();
        let mut levels = waveform("0 1000001 0 0", 16, 16);
        levels.extend([true; 16]);
        levels.extend(waveform("0 1100001 1 1", 16, 16));
        assert_eq!(vec![b'C'], receive(&mut link, FORMAT, &levels));
    }

    /// A break is not received as a character, even if it lasts for longer than one.
    #[test]
    fn breaks() {
        let mut link = Link::default();
        // The break lasts for 15 bits, and a character has 10.
        let mut levels = vec![false; 15 * 16];
        levels.extend([true; 160]);
        levels.extend(waveform("0 1100001 1 1", 16, 16));
        assert_eq!(vec![b'C'], receive(&mut link, FORMAT, &levels));
    }

    /// The machine sees an idle line when nothing is sent, and the control lines active.
    #[test]
    fn inputs() {
        assert_eq!(
            SerialInputs { rxd: false, cts: true, dsr: true, cd: true },
            Link::default().inputs()
        );
    }
}
