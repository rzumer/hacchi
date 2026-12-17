use super::*;

/// Asynchronous, clock factor of 1, 7 data bits, even parity, 2 stop bits.
/// This is the format of the timing diagrams of Intel and NEC, apart from the type of parity.
const DIAGRAM_ASYNCHRONOUS: u8 = 0xF9;
/// Synchronous, 5 data bits, even parity, 2 SYNC characters, as in the timing diagrams.
const DIAGRAM_SYNCHRONOUS: u8 = 0x30;

/// Asserts the state of TxEMPTY, then those of the TxRDY status bit and pin.
#[track_caller]
fn assert_flags(usart: &mut I8251, txempty: bool, txrdy_status: bool, txrdy_pin: bool) {
    let status = usart.read(CONTROL);
    assert_eq!(txempty, usart.txempty(), "TxEMPTY");
    assert_eq!(txempty, status & TXEMPTY != 0, "TxEMPTY status bit");
    assert_eq!(txrdy_status, status & TXRDY != 0, "TxRDY status bit");
    assert_eq!(txrdy_pin, usart.txrdy(), "TxRDY pin");
}

// Intel (1986), figures 8 and 9; NEC (1977), "Mode instruction format asynchronous mode".
#[test]
fn transmit_asynchronous_formats() {
    // The clock factor is replaced by each of the possible ones.
    for (mode, character, expected) in [
        // 5 to 8 data bits without parity. Unused bits are ignored.
        (0x40, 0xF5, "0 10101 1"),
        (0x44, 0xD5, "0 101010 1"),
        (0x48, 0xD5, "0 1010101 1"),
        (0x4C, 0x55, "0 10101010 1"),
        // Odd parity.
        (0x50, 0xF5, "0 10101 0 1"),
        (0x5C, 0x55, "0 10101010 1 1"),
        // Even parity.
        (0x70, 0xF5, "0 10101 1 1"),
        (0x7C, 0x55, "0 10101010 0 1"),
        // Parity is disabled regardless of its type.
        (0x6C, 0x55, "0 10101010 1"),
    ] {
        for (clock_bits, clock_factor) in [(1, 1), (2, 16), (3, 64)] {
            for variant in VARIANTS {
                let mut usart = program(variant, &[mode | clock_bits, TXEN]);
                usart.write(DATA, character);

                for bit in parse_bits(expected) {
                    let expected_level = if bit { "1" } else { "0" };
                    assert_eq!(
                        expected_level.repeat(clock_factor),
                        transmit(&mut usart, clock_factor),
                        "mode {:02X}",
                        mode | clock_bits
                    );
                }

                // The line is marking in the absence of further characters.
                assert_eq!("1".repeat(200), transmit(&mut usart, 200));
            }
        }
    }
}

// Same sources. 1.5 stop bits are only achievable with a clock factor of 16 or 64, as data is
// shifted out on falling edges of the clock. Rounding them up is an assumption.
#[test]
fn transmit_stop_bits() {
    for (clock_bits, stop_bits, periods) in [
        (1, 1, 10),
        (1, 2, 11),
        (1, 3, 11),
        (2, 1, 160),
        (2, 2, 168),
        (2, 3, 176),
        (3, 1, 640),
        (3, 2, 672),
        (3, 3, 704),
    ] {
        let mut usart = program(Variant::I8251, &[stop_bits << 6 | 0x0C | clock_bits, TXEN]);

        // All zeros, such that the line is only marking during the stop bits.
        usart.write(DATA, 0x00);
        transmit(&mut usart, 1);
        usart.write(DATA, 0x00);
        let levels = transmit(&mut usart, periods);
        assert_eq!(periods, 1 + levels.rfind('1').unwrap() + 1, "{clock_bits}, {stop_bits}");
        assert!(levels.ends_with("10"));
    }
}

// Intel (1986), "TxC": "the falling edge of TxC shifts the serial data out".
// NEC (1984), item 14: "the first TxD bit will be shifted out on the first TxC [falling] edge".
#[test]
fn shift_on_falling_edge() {
    let mut usart = program(Variant::I8251A, &[0x4E, TXEN]);
    usart.write(DATA, 0xFF);
    assert!(usart.txd());
    usart.txc_rising_edge();
    assert!(usart.txd());
    usart.txc_falling_edge();
    assert!(!usart.txd());
}

// NEC (1977), "TxRDY and RxRDY timing (async mode)": TxRDY is activated once the first character has
// started, then at the center of the stop bit. TxEMPTY remains inactive in the meantime.
// Intel (1979) and NEC (1979) also show that the first stop bit is the one that matters.
#[test]
fn double_buffering() {
    for (stop_bits, extra_periods) in [(1, 0), (2, 8), (3, 16)] {
        // Asynchronous, clock factor of 16, 8 data bits, even parity.
        let mut usart = program(Variant::I8251, &[stop_bits << 6 | 0x3E, TXEN]);
        assert_flags(&mut usart, true, true, true);

        usart.write(DATA, 0x12);
        assert_flags(&mut usart, false, false, false);
        assert_eq!("0", transmit(&mut usart, 1));
        assert_flags(&mut usart, false, true, true);

        // The second character remains in the buffer until the center of the stop bit of the first
        // one, after a start bit, 8 data bits, a parity bit, and half a stop bit.
        usart.write(DATA, 0x34);
        for _ in 0..(10 * 16 + 8 - 1) {
            transmit(&mut usart, 1);
            assert_flags(&mut usart, false, false, false);
        }
        assert_eq!("1", transmit(&mut usart, 1));
        assert_flags(&mut usart, false, true, true);

        // The second start bit comes in immediately after the stop bits.
        assert_eq!("1".repeat(7 + extra_periods), transmit(&mut usart, 7 + extra_periods));
        assert_eq!("0", transmit(&mut usart, 1));
    }
}

// Intel (1979), "Transmitter control & flag timing (async mode)", p. 1-39; NEC (1979), p. 336.
// The transmitter completes the characters that were written before losing CTS, and no more.
#[test]
fn asynchronous_timing_diagram() {
    let mut usart = program(Variant::I8251A, &[DIAGRAM_ASYNCHRONOUS]);
    usart.set_cts(true);
    assert_flags(&mut usart, true, true, false);
    usart.write(CONTROL, TXEN);
    assert_flags(&mut usart, true, true, true);

    // Character 1.
    usart.write(DATA, 0x2A);
    assert_flags(&mut usart, false, false, false);
    assert_eq!("0", transmit(&mut usart, 1));
    assert_flags(&mut usart, false, true, true);

    // Character 2 enters the converter at the center of the first stop bit.
    usart.write(DATA, 0x55);
    assert_eq!("0101010 1", format!("{} {}", transmit(&mut usart, 7), transmit(&mut usart, 1)));
    usart.txc_falling_edge();
    assert_flags(&mut usart, false, false, false);
    usart.txc_rising_edge();
    assert_flags(&mut usart, false, true, true);
    assert_eq!("1", transmit(&mut usart, 1));

    // Character 3 is sent in full although CTS is lost beforehand.
    usart.write(DATA, 0x7F);
    assert_eq!("0", transmit(&mut usart, 1));
    usart.set_cts(false);
    assert_flags(&mut usart, false, false, false);
    assert_eq!("1010101 0 11", {
        let bits = transmit(&mut usart, 10);
        format!("{} {} {}", &bits[..7], &bits[7..8], &bits[8..])
    });
    assert_flags(&mut usart, false, true, false);

    // Character 4 is held, as it is written while the transmitter is disabled.
    assert_eq!("0", transmit(&mut usart, 1));
    usart.write(DATA, 0x00);
    assert_flags(&mut usart, false, false, false);
    assert_eq!("1111111 1", format!("{} {}", transmit(&mut usart, 7), transmit(&mut usart, 1)));
    usart.txc_falling_edge();
    assert_flags(&mut usart, false, false, false);
    usart.txc_rising_edge();
    assert_flags(&mut usart, true, false, false);
    assert_eq!("11111", transmit(&mut usart, 5));
    usart.set_cts(true);
    assert_flags(&mut usart, false, false, false);
    assert_eq!("0", transmit(&mut usart, 1));
    assert_flags(&mut usart, false, true, true);

    // The character proceeds behind a break, which does not delay TxEMPTY.
    assert_eq!("000", transmit(&mut usart, 3));
    usart.write(CONTROL, TXEN | SBRK);
    usart.set_cts(false);
    assert_flags(&mut usart, false, true, false);
    assert_eq!("00000", transmit(&mut usart, 5));
    usart.txc_falling_edge();
    assert_flags(&mut usart, false, true, false);
    usart.txc_rising_edge();
    assert_flags(&mut usart, true, true, false);
    assert!(!usart.txd());
}

// Intel (1979), "Transmitter control & flag timing (sync mode)", p. 1-40; NEC (1979), p. 337.
#[test]
fn synchronous_timing_diagram() {
    const SYNC_1: u8 = 0x01; // Sent as 10000 1.
    const SYNC_2: u8 = 0x03; // Sent as 11000 0.

    let mut usart = program(Variant::I8251A, &[DIAGRAM_SYNCHRONOUS, SYNC_1, SYNC_2, TXEN]);
    usart.set_cts(false);
    assert_flags(&mut usart, true, true, false);
    usart.set_cts(true);
    assert_flags(&mut usart, true, true, true);

    // SYNC characters are not generated before the first character.
    assert_eq!("11111111", transmit(&mut usart, 8));

    // Character 1.
    usart.write(DATA, 0x04);
    assert_flags(&mut usart, false, false, false);
    assert_eq!("0", transmit(&mut usart, 1));
    assert_flags(&mut usart, false, true, true);

    // Character 2 enters the converter at the center of the parity bit.
    usart.write(DATA, 0x07);
    assert_eq!("0100", transmit(&mut usart, 4));
    usart.txc_falling_edge();
    assert!(usart.txd());
    assert_flags(&mut usart, false, false, false);
    usart.txc_rising_edge();
    assert_flags(&mut usart, false, true, true);

    // The first SYNC character follows, as there is no other character.
    assert_eq!("11100", transmit(&mut usart, 5));
    assert_flags(&mut usart, false, true, true);
    assert_eq!("1", transmit(&mut usart, 1));
    assert_flags(&mut usart, true, true, true);
    assert_eq!("10", transmit(&mut usart, 2));
    assert_flags(&mut usart, true, true, true);

    // Character 3 is written meanwhile, but the second SYNC character is sent first.
    usart.write(DATA, 0x00);
    assert_flags(&mut usart, false, false, false);
    assert_eq!("0001", transmit(&mut usart, 4));
    assert_flags(&mut usart, false, false, false);
    assert_eq!("11000", transmit(&mut usart, 5));
    assert_flags(&mut usart, false, false, false);
    assert_eq!("0", transmit(&mut usart, 1));
    assert_flags(&mut usart, false, true, true);
    assert_eq!("000", transmit(&mut usart, 3));

    // Character 4 is sent although CTS is lost beforehand, and is not followed by SYNC characters.
    usart.write(DATA, 0x1F);
    usart.set_cts(false);
    assert_flags(&mut usart, false, false, false);
    assert_eq!("000", transmit(&mut usart, 3));
    assert_flags(&mut usart, false, true, false);
    assert_eq!("111111", transmit(&mut usart, 6));
    assert_flags(&mut usart, true, true, false);
    assert_eq!("11111111", transmit(&mut usart, 8));

    // Breaks do not depend on CTS.
    usart.write(CONTROL, TXEN | SBRK);
    assert_eq!("00", transmit(&mut usart, 2));
    usart.write(CONTROL, TXEN);
    assert_eq!("11", transmit(&mut usart, 2));

    // Character 5 is held until CTS is active, then is followed by SYNC characters again.
    usart.write(DATA, 0x10);
    assert_flags(&mut usart, true, false, false);
    assert_eq!("11", transmit(&mut usart, 2));
    usart.set_cts(true);
    assert_flags(&mut usart, false, false, false);
    assert_eq!("000011", transmit(&mut usart, 6));
    assert_flags(&mut usart, true, true, true);
    assert_eq!("100001 110000 100001", {
        let bits = transmit(&mut usart, 18);
        format!("{} {} {}", &bits[..6], &bits[6..12], &bits[12..])
    });
}

// Intel (1986), "Tx Enable logic enhancement", and the TxEN bit has the same effect as CTS.
#[test]
fn complete_data_after_disabling_8251a() {
    let mut usart = program(Variant::I8251A, &[0x4D, TXEN]);
    usart.write(DATA, 0x0F);
    assert_eq!("011", transmit(&mut usart, 3));
    usart.write(DATA, 0xF0);
    usart.write(CONTROL, 0);
    assert_eq!("1100001", transmit(&mut usart, 7));
    assert_eq!("0000011111", transmit(&mut usart, 10));
    assert_eq!("11111111", transmit(&mut usart, 8));
    assert_flags(&mut usart, true, true, false);
}

// NEC (1984), item 3: "will output both sync characters on TxEnable [off] or CTS [off]".
#[test]
fn complete_sync_pair_after_disabling_8251a() {
    let mut usart = program(Variant::I8251A, &[0x00, 0x01, 0x03, TXEN]);
    usart.write(DATA, 0x00);
    assert_eq!("0000010", transmit(&mut usart, 7));
    usart.set_cts(false);
    assert_eq!("00011000", transmit(&mut usart, 8));
    assert_eq!("11111111", transmit(&mut usart, 8));
}

// Smith, hint 3: "loss of CTS or dropping TxEnable will immediately clamp the serial output line".
#[test]
fn clamp_output_after_disabling_8251() {
    // The output is marking in asynchronous mode.
    let mut usart = program(Variant::I8251, &[0x4D, TXEN]);
    usart.write(DATA, 0x00);
    assert_eq!("000", transmit(&mut usart, 3));
    usart.set_cts(false);
    assert!(usart.txd());
    assert_eq!("11", transmit(&mut usart, 2));
    usart.set_cts(true);
    assert!(!usart.txd());
    usart.write(CONTROL, 0);
    assert!(usart.txd());

    // It is spacing in synchronous mode, other than before the first character.
    let mut usart = program(Variant::I8251, &[0x8C, 0xFF, 0]);
    assert!(usart.txd());
    usart.write(CONTROL, TXEN);
    usart.write(DATA, 0xFF);
    assert_eq!("111", transmit(&mut usart, 3));
    usart.set_cts(false);
    assert!(!usart.txd());
    assert_eq!("00", transmit(&mut usart, 2));
}

// A character remains in the buffer of the 8251 while it is disabled.
#[test]
fn hold_data_after_disabling_8251() {
    let mut usart = program(Variant::I8251, &[0x4D, TXEN]);
    usart.write(DATA, 0x00);
    transmit(&mut usart, 1);
    usart.write(DATA, 0x00);
    usart.set_cts(false);
    assert_eq!("1".repeat(20), transmit(&mut usart, 20));
    assert_flags(&mut usart, true, false, false);

    usart.set_cts(true);
    assert_flags(&mut usart, false, false, false);
    assert_eq!("0000000001", transmit(&mut usart, 10));
    assert_flags(&mut usart, true, true, true);
}

// Smith, hint 1: "sending a command into the USART will overwrite any character which is stored in
// the buffer waiting for transfer to the parallel-to-serial converter".
#[test]
fn overwrite_buffer_with_command() {
    for (variant, expected) in [
        (Variant::I8251, "0 10000100 1"), // The command is sent instead.
        (Variant::I8251A, "0 11111111 1"),
    ] {
        let mut usart = program(variant, &[0x4D, TXEN]);

        // There is nothing to overwrite while the buffer is empty.
        usart.write(CONTROL, TXEN | DTR);
        assert_eq!("1111", transmit(&mut usart, 4));

        usart.write(DATA, 0x00);
        transmit(&mut usart, 1);
        usart.write(DATA, 0xFF);
        usart.write(CONTROL, TXEN | RTS);
        assert!(usart.rts());
        transmit(&mut usart, 9);

        let bits = transmit(&mut usart, 10);
        assert_eq!(expected, format!("{} {} {}", &bits[..1], &bits[1..9], &bits[9..]));
    }
}

// NEC (1977), "For single sync character operation": TxEMPTY pulses from the center of the last bit
// of a character to the beginning of the SYNC character, if there is no data by then. The 8251A
// activates it until data is available instead (Intel 1986, "TxE").
#[test]
fn fill_gap_with_single_sync() {
    for variant in VARIANTS {
        let is_8251a = variant == Variant::I8251A;

        // Synchronous, 8 data bits, no parity, 1 SYNC character.
        let mut usart = program(variant, &[0x8C, 0x0F, TXEN]);
        usart.write(DATA, 0x00);
        assert_eq!("0000000", transmit(&mut usart, 7));
        assert!(!usart.txempty());
        assert_eq!("0", transmit(&mut usart, 1));
        assert!(usart.txempty());

        assert_eq!("1", transmit(&mut usart, 1));
        assert_eq!(is_8251a, usart.txempty());
        assert_eq!("111000", transmit(&mut usart, 6));
        assert_eq!(is_8251a, usart.txempty());
        assert_eq!("0", transmit(&mut usart, 1));
        assert!(usart.txempty());

        // TxEMPTY does not pulse if data is available by the end of the SYNC character.
        assert_eq!("1", transmit(&mut usart, 1));
        usart.write(DATA, 0x55);
        assert!(!usart.txempty());
        assert_eq!("1110000", transmit(&mut usart, 7));
        assert!(!usart.txempty());
        assert_eq!("10101010", transmit(&mut usart, 8));
    }
}

// NEC (1977), "For double sync character operation (bisync)", and Smith: "both SYN characters will be
// transmitted before the message can be resumed".
#[test]
fn fill_gap_with_double_sync() {
    for is_first_sync in [true, false] {
        // Synchronous, 8 data bits, no parity, 2 SYNC characters.
        let mut usart = program(Variant::I8251, &[0x0C, 0x0F, 0x33, TXEN]);
        usart.write(DATA, 0x00);
        assert_eq!("00000000", transmit(&mut usart, 8));
        assert!(usart.txempty());

        assert_eq!("1", transmit(&mut usart, 1));
        assert!(!usart.txempty());
        if is_first_sync {
            usart.write(DATA, 0x55);
        }
        assert_eq!("1110000", transmit(&mut usart, 7));
        assert_eq!(!is_first_sync, usart.txempty());

        assert_eq!("1", transmit(&mut usart, 1));
        if !is_first_sync {
            usart.write(DATA, 0x55);
        }
        assert_eq!("1001100", transmit(&mut usart, 7));
        assert!(!usart.txempty());
        assert_eq!("10101010", transmit(&mut usart, 8));
    }
}

// Intel (1986), "Asynchronous mode (transmission)"; Smith: "the 8251 USART will transmit a BREAK
// condition as long as bit 3 (SBRK) of the command register is set".
#[test]
fn send_break() {
    for variant in VARIANTS {
        let mut usart = program(variant, &[0x4E, TXEN]);
        usart.write(CONTROL, TXEN | SBRK);
        assert!(!usart.txd());
        assert_eq!("0".repeat(1000), transmit(&mut usart, 1000));
        usart.write(CONTROL, TXEN);
        assert!(usart.txd());
        assert_eq!("1".repeat(1000), transmit(&mut usart, 1000));
    }
}
