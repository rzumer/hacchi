use super::*;

/// Runs a clock period on both the transmitter and the receiver, with RxD connected to TxD.
fn run_period(usart: &mut I8251) {
    usart.txc_falling_edge();
    usart.rxc_falling_edge(false);

    let data = usart.txd();
    usart.txc_rising_edge();
    usart.rxc_rising_edge(data);
}

/// Sends every character in turn, keeping the transmitter busy, and checks that they come back.
fn check_characters(usart: &mut I8251, mode: u8) {
    let character_count = 1 << (5 + (mode >> 2 & 0x03));
    let mut characters_to_send = 0..character_count;
    let mut characters_to_receive = 0..character_count;

    // This is more than enough for 12 bits per character, with up to 64 periods per bit.
    for _ in 0..(character_count + 2) * 12 * 64 {
        if usart.txrdy() {
            if let Some(character) = characters_to_send.next() {
                usart.write(DATA, character as u8);
            }
        }

        run_period(usart);

        let status = usart.read(CONTROL);
        assert_eq!(0, status & (PE | OE | FE), "mode {mode:02X}");
        if status & RXRDY != 0 {
            let character = usart.read(DATA);
            let Some(expected) = characters_to_receive.next() else {
                // SYNC characters follow the data in synchronous mode.
                assert_eq!(0, mode & 0x03);
                return;
            };
            assert_eq!(expected as u8, character, "mode {mode:02X}");
        }
    }

    assert!(characters_to_receive.is_empty(), "mode {mode:02X}");
}

// All of the asynchronous formats, except for the invalid number of stop bits.
#[test]
fn asynchronous_loopback() {
    for variant in VARIANTS {
        for mode in (0x40..=0xFF).filter(|mode| mode & 0x03 != 0) {
            let mut usart = program(variant, &[mode, TXEN | RXE]);
            run_period(&mut usart);
            check_characters(&mut usart, mode);
        }
    }
}

// All of the synchronous formats with internal synchronization.
#[test]
fn synchronous_loopback() {
    for variant in VARIANTS {
        for mode in (0x00..=0xFF).filter(|mode| mode & 0x43 == 0) {
            let sync_characters: &[u8] = if mode & 0x80 == 0 { &[0x16, 0x19] } else { &[0x16] };
            let mut usart = program(variant, &[mode]);
            for &character in sync_characters {
                usart.write(CONTROL, character);
            }
            usart.write(CONTROL, EH | TXEN | RXE);

            // The CPU is responsible for sending the first SYNC characters.
            for &character in sync_characters {
                while !usart.txrdy() {
                    run_period(&mut usart);
                }
                usart.write(DATA, character);
            }

            check_characters(&mut usart, mode);
        }
    }
}

// The SYNC characters that the transmitter inserts between data characters are received as well, and
// activate SYNDET.
#[test]
fn synchronous_loopback_with_gap() {
    for variant in VARIANTS {
        let mut usart = program(variant, &[0x0C, 0x16, 0x19, EH | TXEN | RXE]);
        let mut data_to_send = [0x16, 0x19, 0x01, 0x02].into_iter();
        let mut characters = Vec::new();

        for period in 0..80 {
            // The last character is late by about one character.
            let is_late = data_to_send.len() == 1 && period < 32;
            if usart.txrdy() && !is_late {
                if let Some(character) = data_to_send.next() {
                    usart.write(DATA, character);
                }
            }

            run_period(&mut usart);
            if usart.rxrdy() {
                characters.push((usart.read(CONTROL) & SYNDET != 0, usart.read(DATA)));
            }
        }

        // The initial SYNC characters are not received, but activate SYNDET beforehand.
        let expected = [(true, 0x01), (false, 0x16), (true, 0x19), (false, 0x02), (false, 0x16)];
        assert_eq!(expected, characters[..5]);
    }
}
