use super::*;

/// Asynchronous, clock factor of 16, 8 data bits, no parity, 1 stop bit.
const ASYNCHRONOUS: u8 = 0x4E;

/// Returns whether the chip is waiting for a command, and not for another type of control word.
fn accepts_commands(usart: &mut I8251) -> bool {
    usart.write(CONTROL, DTR);
    usart.dtr()
}

/// Control words that leave the chip in each of the states in which it may power on.
const POWER_ON_STATES: [&[u8]; 5] = [&[], &[0x00], &[0x00, 0x00], &[0x80], &[ASYNCHRONOUS]];

// Intel (1986), "Internal Reset on Power-up" and NEC (1977), "µPD8251 programming".
#[test]
fn initialize_from_any_state() {
    for variant in VARIANTS {
        for power_on_state in POWER_ON_STATES {
            for sequence in [&[0x00, 0x00, 0x00, IR][..], &[0x80, 0x80, IR]] {
                let mut usart = program(variant, power_on_state);
                for &word in sequence {
                    usart.write(CONTROL, word);
                }

                // The next word must be a mode instruction, followed by commands.
                usart.write(CONTROL, ASYNCHRONOUS);
                assert!(!usart.dtr());
                assert!(accepts_commands(&mut usart), "{power_on_state:02X?}, {sequence:02X?}");
            }
        }
    }
}

// N-BASIC 1.1 writes this shorter sequence before it uses the cassette interface or the terminal
// mode (0D14). Since the PC-8001 resets the chip on power on, it only has to work when waiting for
// a mode instruction or a command.
#[test]
fn initialize_from_n_basic() {
    for variant in VARIANTS {
        for state in [&[][..], &[ASYNCHRONOUS]] {
            let mut usart = program(variant, state);
            for word in [0x0E, IR, ASYNCHRONOUS] {
                usart.write(CONTROL, word);
            }

            assert!(accepts_commands(&mut usart));
        }
    }
}

// Intel (1986), figure 7; NEC (1977), "Typical data block".
#[test]
fn program_sync_characters() {
    for variant in VARIANTS {
        for (mode, sync_character_count) in [(0x0C, 2), (0x8C, 1), (0x4C, 2), (0xCC, 1)] {
            let mut usart = program(variant, &[mode]);
            for _ in 0..sync_character_count {
                // This would be a command to activate DTR if it were interpreted as such.
                usart.write(CONTROL, DTR);
                assert!(!usart.dtr());
            }

            assert!(accepts_commands(&mut usart));
        }
    }
}

// Smith: "it will accept the command as a SYN character instead of resetting".
#[test]
fn reset_command_taken_as_sync_character() {
    let mut usart = program(Variant::I8251, &[0x0C, IR, IR]);
    assert!(accepts_commands(&mut usart));
}

// Intel (1986), figures 12 and 13; NEC (1977), "Command instruction format", "Status read format".
#[test]
fn control_modem_signals() {
    for variant in VARIANTS {
        let mut usart = program(variant, &[ASYNCHRONOUS]);

        for (command, dtr, rts) in
            [(DTR, true, false), (RTS, false, true), (DTR | RTS, true, true), (0, false, false)]
        {
            usart.write(CONTROL, command);
            assert_eq!((dtr, rts), (usart.dtr(), usart.rts()));
        }

        assert_eq!(0, usart.read(CONTROL) & DSR);
        usart.set_dsr(true);
        assert_eq!(DSR, usart.read(CONTROL) & DSR);
        usart.set_dsr(false);
        assert_eq!(0, usart.read(CONTROL) & DSR);
    }
}

// Intel (1986): "the TxD output will be held in the marking state upon reset", "a command reset
// operation also puts the device into the idle state", and BRKDET and SYNDET are reset as well.
#[test]
fn reset() {
    for variant in VARIANTS {
        for is_internal in [true, false] {
            let mut usart = program(variant, &[ASYNCHRONOUS, TXEN | DTR | RXE | RTS]);
            usart.set_dsr(true);

            // Cause every error and leave characters in all of the buffers.
            receive(&mut usart, "1 0 11110000 0 1 0 00001111 1", 16);
            usart.write(DATA, 0x00);
            transmit(&mut usart, 20);
            usart.write(DATA, 0x00);
            assert_eq!(DSR | RXRDY | OE | FE, usart.read(CONTROL));
            assert!(!usart.txd());

            if is_internal {
                usart.write(CONTROL, IR | DTR | RTS);
            } else {
                usart.reset();
            }

            // External inputs are not affected.
            assert_eq!(DSR | TXEMPTY | TXRDY, usart.read(CONTROL));
            assert!(usart.txd() && usart.txempty());
            assert!(!usart.dtr() && !usart.rts() && !usart.rxrdy() && !usart.syndet());

            // The character in the transmitter buffer is gone.
            usart.write(CONTROL, ASYNCHRONOUS);
            usart.write(CONTROL, TXEN);
            assert!(usart.txrdy());
            assert_eq!("1".repeat(200), transmit(&mut usart, 200));
        }
    }
}

// Intel (1986): "the device will remain at idle until a new set of control words is written".
#[test]
fn idle_until_programmed() {
    for variant in VARIANTS {
        for control_words in [&[][..], &[0x8C]] {
            let mut usart = program(variant, control_words);
            usart.write(DATA, 0x00);
            assert_eq!("1".repeat(1000), transmit(&mut usart, 1000));
            receive(&mut usart, &"01".repeat(500), 1);
            assert_eq!(TXEMPTY, usart.read(CONTROL));
        }
    }
}

/// The mode instruction sets the format of characters in asynchronous mode (Intel 1986, figure 8). It is unknown until
/// then, and the synchronous mode has none.
#[test]
fn character_format() {
    use hacchi::usart::{CharacterFormat, Parity};

    for variant in VARIANTS {
        assert_eq!(None, I8251::new(variant).character_format());
        assert_eq!(None, program(variant, &[0x0C, 0x16, 0x16]).character_format());
        let formats = [
            // 7 data bits, even parity, 1 stop bit, as in INIT%1,&H7A of N-BASIC.
            (0x7A, 16, 7, Some(Parity::Even), 16),
            (0x4E, 16, 8, None, 16),
            // 5 data bits, odd parity, 1.5 stop bits, clock factor of 64.
            (0x93, 64, 5, Some(Parity::Odd), 96),
            // 6 data bits, 2 stop bits, clock factor of 1, where 1.5 stop bits last as long as 2.
            (0xC5, 1, 6, None, 2),
            (0x85, 1, 6, None, 2),
        ];
        for (mode, clock_factor, data_bits, parity, stop_clocks) in formats {
            let format = CharacterFormat { clock_factor, data_bits, parity, stop_clocks };
            assert_eq!(Some(format), program(variant, &[mode]).character_format(), "{mode:02X}");
        }
    }
}
