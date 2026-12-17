//! Tests of the USART through its pins and registers, as the system sees it.
//!
//! Documents are referred to in the same way as in the documentation of the module.

mod loopback;
mod programming;
mod receiver;
mod transmitter;

use hacchi::usart::{Variant, I8251};

const VARIANTS: [Variant; 2] = [Variant::I8251, Variant::I8251A];

const DATA: u8 = 0;
const CONTROL: u8 = 1;

/// Commands.
const TXEN: u8 = 0x01;
const DTR: u8 = 0x02;
const RXE: u8 = 0x04;
const SBRK: u8 = 0x08;
const ER: u8 = 0x10;
const RTS: u8 = 0x20;
const IR: u8 = 0x40;
const EH: u8 = 0x80;

/// Status flags.
const TXRDY: u8 = 0x01;
const RXRDY: u8 = 0x02;
const TXEMPTY: u8 = 0x04;
const PE: u8 = 0x08;
const OE: u8 = 0x10;
const FE: u8 = 0x20;
const SYNDET: u8 = 0x40;
const DSR: u8 = 0x80;

/// Returns a chip that is cleared to send, after writing the given control words to it.
fn program(variant: Variant, control_words: &[u8]) -> I8251 {
    let mut usart = I8251::new(variant);
    usart.set_cts(true);
    for &word in control_words {
        usart.write(CONTROL, word);
    }

    usart
}

/// Parses a series of bits in their order of transmission, where spaces only serve readability.
fn parse_bits(bits: &str) -> impl Iterator<Item = bool> + '_ {
    bits.chars().filter(|c| !c.is_whitespace()).map(|c| c == '1')
}

/// Runs the transmitter for the given number of clock periods, and returns the level of TxD in each
/// of them. Falling edges come first, as they mark the beginning of bits.
fn transmit(usart: &mut I8251, periods: usize) -> String {
    (0..periods)
        .map(|_| {
            usart.txc_falling_edge();
            let level = usart.txd();
            usart.txc_rising_edge();
            if level {
                '1'
            } else {
                '0'
            }
        })
        .collect()
}

/// Feeds bits to the receiver, each one lasting the given number of clock periods.
fn receive(usart: &mut I8251, bits: &str, clock_factor: usize) {
    for bit in parse_bits(bits) {
        for _ in 0..clock_factor {
            usart.rxc_falling_edge(false);
            usart.rxc_rising_edge(bit);
        }
    }
}
