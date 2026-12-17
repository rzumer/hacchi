use super::*;

// Intel (1986), figures 8 and 9; NEC (1977), "Transmit/receive format asynchronous mode".
#[test]
fn receive_asynchronous_formats() {
    // The clock factor is replaced by each of the possible ones.
    for (mode, bits, expected) in [
        // 5 to 8 data bits without parity. Unused bits are zeros.
        (0x40, "0 10101 1", 0x15),
        (0x44, "0 101011 1", 0x35),
        (0x48, "0 1010101 1", 0x55),
        (0x4C, "0 10101011 1", 0xD5),
        // Odd, then even parity.
        (0x5C, "0 10101010 1 1", 0x55),
        (0x7C, "0 10101010 0 1", 0x55),
        // A single stop bit is required, even if another number is programmed.
        (0x8C, "0 10101010 1", 0x55),
        (0xCC, "0 10101010 1", 0x55),
    ] {
        for (clock_bits, clock_factor) in [(1, 1), (2, 16), (3, 64)] {
            for variant in VARIANTS {
                let mut usart = program(variant, &[mode | clock_bits, RXE]);
                receive(&mut usart, "1", clock_factor);

                // Receive two characters back to back.
                for _ in 0..2 {
                    assert!(!usart.rxrdy());
                    receive(&mut usart, bits, clock_factor);
                    assert!(usart.rxrdy(), "mode {:02X}", mode | clock_bits);
                    assert_eq!(RXRDY | TXEMPTY | TXRDY, usart.read(CONTROL));
                    assert_eq!(expected, usart.read(DATA));
                    assert_eq!(TXEMPTY | TXRDY, usart.read(CONTROL));
                }
            }
        }
    }
}

// Intel (1986), "Receiver clock and data"; NEC (1977), same. Bits are sampled at their center, 8
// periods into the start bit with a clock factor of 16, then every 16 periods.
#[test]
fn sample_center_of_bits() {
    for (clock_bits, clock_factor) in [(2, 16), (3, 64)] {
        for variant in VARIANTS {
            let mut usart = program(variant, &[0x4C | clock_bits, RXE]);
            receive(&mut usart, "1", 1);

            for (index, bit) in parse_bits("0 10110010 1").enumerate() {
                // Only present the right level around the center of each bit, except for the start
                // bit, which starts with a transition.
                for period in 0..clock_factor {
                    let center = clock_factor / 2;
                    let is_stable = (center - 1..=center + 1).contains(&period);
                    let is_start = index == 0 && period == 0;
                    let is_ready = usart.rxrdy();
                    usart.rxc_rising_edge(bit == (is_stable || is_start));

                    // RxRDY is activated at the center of the stop bit.
                    assert_eq!(index == 9 && period >= center, usart.rxrdy());
                    assert!(is_ready <= usart.rxrdy());
                }
            }

            assert_eq!(0, usart.read(CONTROL) & (PE | OE | FE));
            assert_eq!(0x4D, usart.read(DATA));
        }
    }
}

// Intel (1986), "False start bit detection"; Smith: "if the RxD line is high when it is sampled [...]
// the receiver aborts its operation and prepares itself to accept a new character".
#[test]
fn reject_false_start_bits() {
    for variant in VARIANTS {
        let mut usart = program(variant, &[0x4E, RXE]);
        receive(&mut usart, "1", 16);

        for duration in [1, 4, 8] {
            for period in 0..200 {
                usart.rxc_rising_edge(period >= duration);
            }
            assert!(!usart.rxrdy(), "{duration}");
        }

        // A character can be received right after noise.
        receive(&mut usart, "00 111111", 1);
        receive(&mut usart, "11 0 10101010 1", 16);
        assert_eq!(0x55, usart.read(DATA));
        assert_eq!(TXEMPTY | TXRDY, usart.read(CONTROL));
    }
}

// Intel (1986), figure 13; NEC (1977), "Status read format". Errors do not inhibit the receiver, and
// the flags remain until they are reset by a command.
#[test]
fn report_errors() {
    for variant in VARIANTS {
        for (bits, expected) in [
            ("0 10101010 0 1", 0),
            ("0 10101010 1 1", PE),
            ("0 10101010 0 0 1", FE),
            ("0 10101010 1 0 1", PE | FE),
            ("0 11111111 0 1 0 10101010 0 1", OE),
        ] {
            // Asynchronous, 8 data bits, even parity.
            let mut usart = program(variant, &[0x7D, RXE]);
            receive(&mut usart, "1", 1);
            receive(&mut usart, bits, 1);
            assert_eq!(RXRDY | expected, usart.read(CONTROL) & (RXRDY | PE | OE | FE), "{bits}");

            // The last character replaces the previous one.
            assert_eq!(0x55, usart.read(DATA));

            receive(&mut usart, "11 0 00000000 0 1", 1);
            assert_eq!(RXRDY | expected, usart.read(CONTROL) & (RXRDY | PE | OE | FE), "{bits}");
            assert_eq!(0x00, usart.read(DATA));

            usart.write(CONTROL, RXE);
            assert_eq!(expected, usart.read(CONTROL) & (PE | OE | FE));
            usart.write(CONTROL, RXE | ER);
            assert_eq!(0, usart.read(CONTROL) & (PE | OE | FE));
        }
    }
}

// Intel (1979), "Receiver control & flag timing (async mode)", p. 1-40: the break results in two
// characters, the second of which comes with break detect.
#[test]
fn detect_break_8251a() {
    for (clock_bits, clock_factor) in [(1, 1), (2, 16), (3, 64)] {
        // Asynchronous, 7 data bits, even parity, 2 stop bits.
        let mut usart = program(Variant::I8251A, &[0xF8 | clock_bits, RXE]);
        receive(&mut usart, "11", clock_factor);

        receive(&mut usart, "0 0000000 0 0", clock_factor);
        assert_eq!(FE | RXRDY, usart.read(CONTROL) & !(TXEMPTY | TXRDY));
        assert!(!usart.syndet());
        assert_eq!(0x00, usart.read(DATA));

        receive(&mut usart, "0 0000000 0 0", clock_factor);
        assert_eq!(SYNDET | FE | RXRDY, usart.read(CONTROL) & !(TXEMPTY | TXRDY));
        assert!(usart.syndet());
        assert_eq!(0x00, usart.read(DATA));

        // Reading the status has no effect on break detect, and there are no further characters.
        receive(&mut usart, &"0".repeat(100), clock_factor);
        assert_eq!(SYNDET | FE, usart.read(CONTROL) & !(TXEMPTY | TXRDY));
        assert!(usart.syndet());

        // It ends when the line returns to a mark.
        receive(&mut usart, "1", 1);
        assert_eq!(FE, usart.read(CONTROL) & !(TXEMPTY | TXRDY));
        assert!(!usart.syndet());
        receive(&mut usart, "1 0 1010101 0 1", clock_factor);
        assert_eq!(0x55, usart.read(DATA));
    }
}

// NEC (1984), item 6: a null character with a framing error could be confused with a break if one
// character were enough to detect it. The line must remain low throughout both (Intel 1986).
#[test]
fn distinguish_null_characters_from_break() {
    for (bits, errors) in [
        ("0 00000000 0 1 0 00000000 0", FE | OE),
        ("0 00000001 0 0 00000000 0", FE | OE),
        ("0 00000000 1 0 00000000 1 0 00000000 1", OE),
    ] {
        let mut usart = program(Variant::I8251A, &[0x4D, RXE]);
        receive(&mut usart, "1", 1);
        receive(&mut usart, bits, 1);
        assert_eq!(errors | RXRDY, usart.read(CONTROL) & !(TXEMPTY | TXRDY), "{bits}");
    }
}

// Smith, hint 5: "a BREAK (i.e., long space) detected by the receiver results in a string of
// characters which have framing errors".
#[test]
fn receive_break_8251() {
    let mut usart = program(Variant::I8251, &[0x4D, RXE]);
    receive(&mut usart, "1", 1);

    for _ in 0..5 {
        receive(&mut usart, "0 00000000 0", 1);
        assert_eq!(FE | RXRDY, usart.read(CONTROL) & !(TXEMPTY | TXRDY));
        assert!(!usart.syndet());
        assert_eq!(0x00, usart.read(DATA));
        usart.write(CONTROL, RXE | ER);
    }
}

// Intel (1986), "Receiver control": "before starting to receive serial characters on the RxD line, a
// valid '1' must first be detected after a chip master reset". This is an enhancement of the 8251A.
#[test]
fn ignore_unused_line_after_reset() {
    for variant in VARIANTS {
        let mut usart = program(variant, &[0x4E, RXE]);
        receive(&mut usart, &"0".repeat(10), 16);
        assert_eq!(variant == Variant::I8251, usart.rxrdy());
    }

    let mut usart = program(Variant::I8251A, &[0x4E, RXE]);
    receive(&mut usart, "00000 1 0 10101010 1", 16);
    assert_eq!(0x55, usart.read(DATA));
    assert_eq!(0, usart.read(CONTROL) & FE);
}

// Smith, hint 2: "RxE only acts as a mask to RxRDY; it does not control the operation of the
// receiver. When the receiver is enabled, it is possible for it to already contain [...] characters."
#[test]
fn receive_while_disabled_8251() {
    let mut usart = program(Variant::I8251, &[0x4D, 0]);
    receive(&mut usart, "1 0 10101010 1", 1);
    assert!(!usart.rxrdy());
    assert_eq!(0, usart.read(CONTROL) & (RXRDY | OE));

    // Another character overruns the first one.
    receive(&mut usart, "0 11110000 1", 1);
    assert_eq!(OE, usart.read(CONTROL) & (RXRDY | OE));

    usart.write(CONTROL, RXE);
    assert!(usart.rxrdy());

    // NEC (1977): there may be a "faulty RxRDY" after enabling the receiver again as well.
    usart.write(CONTROL, 0);
    assert!(!usart.rxrdy());
    usart.write(CONTROL, RXE);
    assert!(usart.rxrdy());

    assert_eq!(0x0F, usart.read(DATA));
    assert!(!usart.rxrdy());
}

// Intel (1986), "RxRDY": "RxEnable, when off, holds RxRDY in the reset condition. For asynchronous
// mode, to set RxRDY, the receiver must be enabled to sense a start bit".
#[test]
fn receive_while_disabled_8251a() {
    let mut usart = program(Variant::I8251A, &[0x4D, 0]);
    receive(&mut usart, "1 0 10101010 1 0 11110000 1", 1);
    assert_eq!(0, usart.read(CONTROL) & (RXRDY | OE));
    usart.write(CONTROL, RXE);
    assert!(!usart.rxrdy());

    // Disabling the receiver discards a character that was not read.
    receive(&mut usart, "0 10101010 1", 1);
    assert!(usart.rxrdy());
    usart.write(CONTROL, 0);
    assert!(!usart.rxrdy());
    usart.write(CONTROL, RXE);
    assert!(!usart.rxrdy());

    // This also applies to a character that ends while the receiver is disabled.
    receive(&mut usart, "0 1010", 1);
    usart.write(CONTROL, 0);
    receive(&mut usart, "1010 1", 1);
    usart.write(CONTROL, RXE);
    assert!(!usart.rxrdy());

    // A character is not received if the receiver was disabled during its start bit.
    usart.write(CONTROL, 0);
    receive(&mut usart, "0", 1);
    usart.write(CONTROL, RXE);
    receive(&mut usart, "11111111 1", 1);
    assert!(!usart.rxrdy());
}

// Intel (1986), "Synchronous mode (receive)"; NEC (1977), "Internal sync detect".
#[test]
fn synchronize_with_single_sync() {
    for variant in VARIANTS {
        // Synchronous, 8 data bits, no parity, 1 SYNC character.
        let mut usart = program(variant, &[0x8C, 0x96, EH | RXE]);

        // SYNDET is activated by the last bit, wherever the character starts.
        receive(&mut usart, "111 0110100", 1);
        assert!(!usart.syndet());
        receive(&mut usart, "1", 1);
        assert!(usart.syndet());
        assert!(!usart.rxrdy());

        // It is deactivated by reading the status, which does not affect synchronization.
        assert_eq!(SYNDET, usart.read(CONTROL) & (SYNDET | RXRDY));
        assert!(!usart.syndet());
        assert_eq!(0, usart.read(CONTROL) & SYNDET);

        for (bits, character) in [("10101010", 0x55), ("00001111", 0xF0)] {
            receive(&mut usart, bits, 1);
            assert_eq!(RXRDY, usart.read(CONTROL) & (SYNDET | RXRDY | FE | OE | PE));
            assert_eq!(character, usart.read(DATA));
        }

        // The SYNC character is then only detected at character boundaries, and is also received.
        receive(&mut usart, "0000 0110", 1);
        receive(&mut usart, "1001 0000", 1);
        assert!(!usart.syndet());
        receive(&mut usart, "01101001", 1);
        assert!(usart.syndet());
        assert_eq!(0x96, usart.read(DATA));

        // Other characters do not deactivate SYNDET.
        receive(&mut usart, "11111111", 1);
        assert!(usart.syndet());
    }
}

// Intel (1986), "Synchronous mode (receive)". SYNC characters must be contiguous.
#[test]
fn synchronize_with_double_sync() {
    for variant in VARIANTS {
        // Synchronous, 8 data bits, no parity, 2 SYNC characters.
        let control_words = [0x0C, 0x96, 0x0F, EH | RXE];

        for (bits, is_synchronized) in [
            ("01101001 11110000", true),
            ("1 01101001 11110000", true),
            ("01101001 01101001 11110000", true),
            ("01101001 1 11110000", false),
            ("01101001 11111111 11110000", false),
            ("01101001 11111111 01101001 11110000", true),
            ("11110000 01101001", false),
        ] {
            let mut usart = program(variant, &control_words);
            receive(&mut usart, bits, 1);
            assert_eq!(is_synchronized, usart.syndet(), "{bits}");
            assert!(!usart.rxrdy());

            receive(&mut usart, "10101010", 1);
            assert_eq!(is_synchronized, usart.rxrdy());
            if is_synchronized {
                assert_eq!(0x55, usart.read(DATA));

                // The second SYNC character has no effect on its own from this point on either.
                assert_eq!(SYNDET, usart.read(CONTROL) & SYNDET);
                receive(&mut usart, "11110000 01101001", 1);
                assert!(!usart.syndet());
                receive(&mut usart, "11110000", 1);
                assert!(usart.syndet());
            }
        }
    }
}

// Intel (1979), "Receiver control & flag timing (sync mode)", p. 1-40, with internal synchronization.
// SYNDET waits for the parity bit of the second SYNC character.
#[test]
fn synchronous_timing_diagram() {
    for variant in VARIANTS {
        // Synchronous, 5 data bits, even parity, 2 SYNC characters.
        let mut usart = program(variant, &[0x30, 0x01, 0x03, EH | ER | RXE]);
        let sync_characters = "10000 1 11000 0";

        receive(&mut usart, "11111", 1);
        receive(&mut usart, &sync_characters[..sync_characters.len() - 1], 1);
        assert!(!usart.syndet());
        receive(&mut usart, "0", 1);
        assert!(usart.syndet());
        assert!(!usart.rxrdy());

        // Character 1 is read in time.
        receive(&mut usart, "10101 1", 1);
        assert!(usart.rxrdy());
        assert_eq!(0x15, usart.read(DATA));
        assert_eq!(SYNDET, usart.read(CONTROL) & (SYNDET | RXRDY));
        assert!(!usart.syndet());

        // Character 2 is lost to character 3.
        receive(&mut usart, "01010 0 11111 1", 1);
        assert_eq!(OE | RXRDY, usart.read(CONTROL) & (SYNDET | OE | PE | FE | RXRDY));
        assert_eq!(0x1F, usart.read(DATA));
        usart.write(CONTROL, RXE | ER);
        assert_eq!(0, usart.read(CONTROL) & (OE | RXRDY));

        // SYNC characters are received while synchronized.
        receive(&mut usart, "10000 1", 1);
        assert!(!usart.syndet());
        assert_eq!(0x01, usart.read(DATA));
        receive(&mut usart, "11000 0", 1);
        assert!(usart.syndet() && usart.rxrdy());
        assert_eq!(0x03, usart.read(DATA));

        // A parity error, which does not cause the loss of synchronization.
        assert_eq!(0, usart.read(CONTROL) & PE);
        receive(&mut usart, "11111 0", 1);
        assert_eq!(PE | RXRDY, usart.read(CONTROL) & (PE | RXRDY));
        assert_eq!(0x1F, usart.read(DATA));
    }
}

// Smith: "parity is not checked" in hunt mode.
// Intel (1986): "parity is checked when not in hunt, regardless of whether the receiver is enabled".
#[test]
fn check_parity_while_synchronized() {
    for variant in VARIANTS {
        // Synchronous, 5 data bits, even parity, 1 SYNC character.
        let mut usart = program(variant, &[0xB0, 0x01, EH]);
        receive(&mut usart, "11011 10000 0", 1);
        assert_eq!(SYNDET, usart.read(CONTROL) & (SYNDET | PE));
        receive(&mut usart, "11111 0", 1);
        assert_eq!(PE, usart.read(CONTROL) & (SYNDET | PE | RXRDY));
    }
}

// Intel (1986), "Synchronous mode (receive)": the CPU can command the receiver to enter hunt mode if
// synchronization is lost. Smith: hunt mode is also entered when the chip is initialized.
#[test]
fn enter_hunt() {
    for variant in VARIANTS {
        let mut usart = program(variant, &[0x8C, 0x96, RXE]);
        receive(&mut usart, "1 01101001 10101010", 1);
        assert_eq!(SYNDET | RXRDY, usart.read(CONTROL) & (SYNDET | RXRDY));
        assert_eq!(0x55, usart.read(DATA));

        usart.write(CONTROL, EH | RXE);
        receive(&mut usart, "111111111111", 1);
        assert!(!usart.rxrdy());

        // Further commands do not interrupt the hunt.
        usart.write(CONTROL, RXE | RTS);
        receive(&mut usart, "01101001", 1);
        assert!(usart.syndet());
        receive(&mut usart, "10101010", 1);
        assert_eq!(0x55, usart.read(DATA));
    }
}

// Both SYNC characters must follow the command, including when they are identical.
#[test]
fn restart_hunt_between_sync_characters() {
    for variant in VARIANTS {
        let mut usart = program(variant, &[0x0C, 0x16, 0x16, EH | RXE]);
        receive(&mut usart, "01101000", 1);
        usart.write(CONTROL, EH | RXE);
        receive(&mut usart, "01101000", 1);
        assert!(!usart.syndet());
        receive(&mut usart, "01101000", 1);
        assert!(usart.syndet());
    }
}

// Intel (1986), figure 12: the enter hunt command has no effect in asynchronous mode. NEC (1984),
// item 11 describes the loss of characters caused by this command as a defect of the µPD8251A.
#[test]
fn enter_hunt_in_asynchronous_mode() {
    for variant in VARIANTS {
        let mut usart = program(variant, &[0x4D, RXE]);
        receive(&mut usart, "1 0 1010", 1);
        usart.write(CONTROL, EH | RXE);
        receive(&mut usart, "1010 1", 1);
        assert_eq!(0x55, usart.read(DATA));
    }
}

// Intel (1986), enhancements: the 8251A clears the receiver register to all ones when it enters hunt
// mode, which prevents previous bits from being taken as a part of a SYNC character.
#[test]
fn clear_bits_before_hunt() {
    for variant in VARIANTS {
        let mut usart = program(variant, &[0x8C, 0x96, EH | RXE]);
        receive(&mut usart, "0110", 1);
        usart.write(CONTROL, EH | RXE);
        receive(&mut usart, "1001", 1);
        assert_eq!(variant == Variant::I8251, usart.syndet());
    }
}

// Intel (1979), same diagram as above, with external synchronization; NEC (1977), "External sync
// detect". Characters start on the falling edge on which SYNDET is found active.
#[test]
fn synchronize_externally() {
    for variant in VARIANTS {
        // Synchronous, 8 data bits, no parity, external synchronization, 1 SYNC character.
        let mut usart = program(variant, &[0xCC, 0x96, EH | RXE]);
        receive(&mut usart, "00100", 1);
        assert_eq!(0, usart.read(CONTROL) & SYNDET);

        for (index, bit) in parse_bits("10101010").enumerate() {
            assert!(!usart.rxrdy());
            usart.rxc_falling_edge(index == 0);
            usart.rxc_rising_edge(bit);

            if index == 0 {
                // The status bit is reset by reading it on the 8251A. It is likely to reflect the
                // level of the pin on the 8251. Either way, the pin itself is not an output.
                assert_eq!(SYNDET, usart.read(CONTROL) & SYNDET);
                let expected = if variant == Variant::I8251 { SYNDET } else { 0 };
                assert_eq!(expected, usart.read(CONTROL) & SYNDET);
                assert!(!usart.syndet());
            }
        }

        assert_eq!(0x55, usart.read(DATA));
        assert_eq!(0, usart.read(CONTROL) & SYNDET);

        // The pin can be activated at any bit boundary, but does not affect synchronization anymore.
        for (index, bit) in parse_bits("11110000").enumerate() {
            usart.rxc_falling_edge(index >= 3);
            usart.rxc_rising_edge(bit);
        }
        assert_eq!(SYNDET | RXRDY, usart.read(CONTROL) & (SYNDET | RXRDY));
        assert_eq!(0x0F, usart.read(DATA));

        // Only its transition to the active state sets the flip-flop of the 8251A.
        usart.rxc_falling_edge(true);
        let expected = if variant == Variant::I8251 { SYNDET } else { 0 };
        assert_eq!(expected, usart.read(CONTROL) & SYNDET);
    }
}

// Intel (1986), enhancements: "when external sync detect is programmed, internal sync detect is
// disabled". It follows that it is not on the 8251.
#[test]
fn ignore_sync_characters_with_external_sync() {
    for variant in VARIANTS {
        let mut usart = program(variant, &[0xCC, 0x96, EH | RXE]);
        receive(&mut usart, "01101001 10101010", 1);
        assert_eq!(variant == Variant::I8251, usart.rxrdy());
    }

    // This is also the case once synchronized.
    let mut usart = program(Variant::I8251A, &[0xCC, 0x96, EH | RXE]);
    usart.rxc_falling_edge(true);
    assert_eq!(SYNDET, usart.read(CONTROL) & SYNDET);
    receive(&mut usart, "01101001", 1);
    assert_eq!(0x96, usart.read(DATA));
    assert_eq!(0, usart.read(CONTROL) & SYNDET);
}
