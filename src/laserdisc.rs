//! Wired control of the Pioneer LD-7000 on the PC-8001mkII PORT.
//!
//! The cable and driver in Monthly ASCII, March 1984, pp. 123-124 and 141,
//! target the PC-8801mkII. Their use on the PC-8001mkII is an adaptation.
//! The caller supplies the pictures and sound of one NTSC CAV side.

use crate::pc8001::CPU_FREQUENCY;

// Time in units of 1/30000 of a CPU cycle, to keep the fraction across frames.
const FRAME: u64 = CPU_FREQUENCY * 1001;
const RATE: u64 = 30_000;

// Provisional receiver tolerances, repeat window and delays. The magazine
// documents the transmitter, but not the timing of the Japanese player.
const SEEK: u64 = CPU_FREQUENCY / 2;
const ACK: u64 = CPU_FREQUENCY / 20;

#[derive(Default)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
struct Receiver {
    high: bool,
    edge: u64,
    bits: Option<u32>,
    count: u32,
}

impl Receiver {
    // Monthly ASCII, March 1984, p. 141. The Z80 sends a leader, four bytes
    // (LSB first) and a final low pulse. Allow for DMA stretching the delays.
    fn sample(&mut self, now: u64, high: bool) -> Option<u8> {
        if high == self.high {
            return None;
        }
        let us = now.saturating_sub(self.edge).saturating_mul(1_000_000) / CPU_FREQUENCY;
        self.edge = now;
        self.high = high;
        if high {
            if (7000..=13000).contains(&us) {
                self.bits = Some(0);
                self.count = 0;
            } else if !(350..=1000).contains(&us) {
                self.bits = None;
            } else if self.count == 33 {
                let [address, inverse, command, check] = self.bits.take()?.to_le_bytes();
                if address == 0xa8 && inverse == 0x57 && command == !check {
                    return Some(command);
                }
            }
        } else if let Some(bits) = &mut self.bits {
            match (self.count, us) {
                (0, 3300..=7500) | (1..=32, 350..=1000) => {}
                (1..=32, 1250..=2800) => *bits |= 1 << (self.count - 1),
                _ => self.bits = None,
            }
            self.count += 1;
        }
        None
    }
}

/// One run of the disc. The end is exclusive and is shortened by pause, stop or search.
#[derive(Clone, Copy)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Playback {
    pub first_frame: u32,
    pub since: u64,
    pub until: u64,
}

#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
enum Transport {
    Stopped,
    Seeking(u32),
    Still(u32),
    Playing(Playback),
}

/// Identifies the mounted side in a saved state without embedding the media.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Side {
    pub frames: u32,
    pub checksum: u32,
}

/// A player with one side loaded. Time is measured in CPU cycles since power-on.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct Player {
    side: Side,
    receiver: Receiver,
    transport: Transport,
    last_playback: Option<Playback>,
    digits: Option<u32>,
    previous: Option<(u8, u64)>,
    ack_until: u64,
}

impl Player {
    pub(crate) fn new(side: Side) -> Self {
        Self {
            side,
            receiver: Receiver::default(),
            transport: Transport::Stopped,
            last_playback: None,
            digits: None,
            previous: None,
            ack_until: 0,
        }
    }

    pub fn side(&self) -> Side {
        self.side
    }

    /// The one-based CAV address. The video is blank during a seek and after the last frame.
    pub fn frame(&self, now: u64) -> Option<u32> {
        let frame = match self.transport {
            Transport::Stopped => return None,
            Transport::Seeking(_) if !self.ready(now) => return None,
            Transport::Seeking(frame) | Transport::Still(frame) => u64::from(frame),
            Transport::Playing(run) if now >= run.since && now < run.until => {
                u64::from(run.first_frame) + (now - run.since).saturating_mul(RATE) / FRAME
            }
            Transport::Playing(_) => return None,
        };
        (1..=u64::from(self.side.frames)).contains(&frame).then_some(frame as u32)
    }

    pub fn playing(&self, now: u64) -> bool {
        matches!(self.transport, Transport::Playing(_)) && self.frame(now).is_some()
    }

    /// Include the last run so the host can finish its audio after a stop within a video frame.
    pub fn playback(&self) -> impl Iterator<Item = Playback> {
        let current = match self.transport {
            Transport::Playing(run) => Some(run),
            _ => None,
        };
        self.last_playback.into_iter().chain(current)
    }

    fn change(&mut self, now: u64, transport: Transport) {
        if let Transport::Playing(mut run) = self.transport {
            run.until = run.until.min(now);
            self.last_playback = Some(run);
        }
        self.transport = transport;
    }

    /// The level of /EXT ACK, polled on UIP2.
    pub(crate) fn ready(&self, now: u64) -> bool {
        now >= self.ack_until
    }

    /// The control line only changes when the output latch is written or cleared.
    pub(crate) fn control(&mut self, now: u64, high: bool) {
        let Some(command) = self.receiver.sample(now, high) else { return };
        // One press sends two complete packets. Consume the pair so that
        // a second press of the same digit is still recognized.
        if self.previous.take().is_some_and(|(last, time)| {
            last == command && now.saturating_sub(time) <= CPU_FREQUENCY / 8
        }) {
            return;
        }
        self.previous = Some((command, now));
        self.press(now, command);
    }

    fn press(&mut self, now: u64, command: u8) {
        if matches!(self.transport, Transport::Seeking(_)) && !self.ready(now) {
            return;
        }
        match command {
            0x41 => self.digits = Some(0),
            0..=9 => {
                let Some(number) = &mut self.digits else { return };
                *number = (*number * 10 + u32::from(command)) % 100_000;
            }
            0x42 => {
                let Some(frame) = self.digits.take().filter(|n| (1..=self.side.frames).contains(n))
                else {
                    return;
                };
                self.ack_until = now + SEEK;
                self.change(now, Transport::Seeking(frame));
                return;
            }
            0x17 => {
                if !self.playing(now) {
                    let first_frame = self.frame(now).unwrap_or(1);
                    let remaining = u64::from(self.side.frames - (first_frame - 1));
                    let until = now.saturating_add(remaining.saturating_mul(FRAME).div_ceil(RATE));
                    self.change(
                        now,
                        Transport::Playing(Playback { first_frame, since: now, until }),
                    );
                }
            }
            0x18 => {
                let Some(frame) = self.frame(now) else { return };
                self.change(now, Transport::Still(frame));
            }
            0x16 => self.change(now, Transport::Stopped),
            _ => return,
        }
        self.ack_until = now + ACK;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seek_holds_ack_low_and_play_preserves_the_fractional_frame_period() {
        let mut player = Player::new(Side { frames: 54000, checksum: 0 });
        for code in [0x41, 5, 0x42] {
            player.press(0, code);
        }
        assert!(!player.ready(SEEK - 1));
        assert_eq!(player.frame(SEEK - 1), None);
        assert!(player.ready(SEEK));
        assert_eq!(player.frame(SEEK), Some(5));
        player.press(SEEK, 0x17);
        let end = SEEK + FRAME;
        assert_eq!(player.frame(end - 1), Some(30004));
        assert_eq!(player.frame(end), Some(30005));
        player.press(end, 0x18);
        assert_eq!(player.frame(end + CPU_FREQUENCY), Some(30005));
    }

    #[test]
    fn end_of_side() {
        let mut player = Player::new(Side { frames: 2, checksum: 0 });
        for code in [0x41, 3, 0x42] {
            player.press(0, code);
        }
        assert_eq!(player.frame(SEEK), None);
        player.press(SEEK, 0x17);
        let end = SEEK + (2 * FRAME).div_ceil(RATE);
        assert_eq!(player.frame(end - 1), Some(2));
        assert_eq!(player.frame(end), None);
        assert!(!player.playing(end));
        assert_eq!(player.playback().next().unwrap().until, end);
        player.press(end, 0x17);
        assert_eq!(player.frame(end), Some(1));
        player.press(end + ACK, 0x16);
        assert_eq!(player.frame(end + ACK), None);
        assert_eq!(player.playback().next().unwrap().until, end + ACK);
    }

    #[test]
    fn reject_corrupt_packets_and_recover_on_the_next_leader() {
        let mut receiver = Receiver::default();
        let mut now = 0;
        let mut packet = |bytes: [u8; 4], low: u64| {
            receiver.sample(now, true);
            now += CPU_FREQUENCY / 100;
            receiver.sample(now, false);
            let mut pulse = |units: u64, high| {
                now += units * CPU_FREQUENCY / 2000;
                receiver.sample(now, high)
            };
            pulse(16, true);
            pulse(8, false);
            for byte in bytes {
                for bit in 0..8 {
                    pulse(low, true);
                    pulse(if byte & (1 << bit) == 0 { 1 } else { 3 }, false);
                }
            }
            pulse(1, true)
        };
        assert_eq!(packet([0xa8, 0x57, 0x17, 0xe9], 1), None);
        assert_eq!(packet([0xa7, 0x58, 0x17, 0xe8], 1), None);
        assert_eq!(packet([0xa8, 0x57, 0x17, 0xe8], 4), None);
        assert_eq!(packet([0xa8, 0x57, 0x17, 0xe8], 1), Some(0x17));
    }
}
