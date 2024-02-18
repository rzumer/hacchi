use core::panic;

use dez80::instruction::Operand;
use dez80::register::{RegisterPairType, SingleRegisterType};
use hacchi::cpu::Z80;

const Z80DOCFLAGS: &[u8] = include_bytes!("z80docflags.tap");
const Z80DOC: &[u8] = include_bytes!("z80doc.tap");
const Z80FLAGS: &[u8] = include_bytes!("z80flags.tap");
const Z80FULL: &[u8] = include_bytes!("z80full.tap");

fn run_z80test_suite(input_bytes: &[u8]) -> Result<(), &str> {
    let mut cpu = Z80::default();
    cpu.reset();

    // Load the program at 0x8000 (the origin set in the source code). All address references are relative to this value.
    cpu.memory.chips.get_mut("RAM").unwrap()[0x8000..input_bytes.len() + 0x8000]
        .copy_from_slice(input_bytes);
    // Set the RET opcode at ROM memory location called by the program so that it can resume.
    // 0x10 is the location of the print A character routine in the ZX Spectrum ROM, which we emulate.
    cpu.memory.write_byte(0x10, 0xC9);
    // 0x1601 is the location of the channel open routine in the ZX Spectrum ROM, which we ignore.
    cpu.memory.write_byte(0x1601, 0xC9);
    cpu.registers[RegisterPairType::PC] = 0x8000; // Program start location
    cpu.registers[RegisterPairType::SP] = 0xFFFE;

    let mut test_passed = false; // Whether any test has passed
    let mut test_failed = false; // Whether any test has failed

    let mut output_line = String::new(); // Output line buffer
    let mut tab_alignment = 0; // 16-bit alignment parameter sent after a TAB character
    let mut tab_alignment_bytes = 0; // Number of bytes remaining for the alignment parameter

    loop {
        cpu.step();

        if cpu.instruction.destination == Some(Operand::PortDirect(0xFE)) {
            // Emulate the ZX Spectrum's Uncommitted Logic Array I/O port (0xFE).
            // This port is active-low, so a reset bit corresponds to an active signal.
            //
            // Per the comp.sys.sinclair FAQ, when writing to port 0xFE, bits 3 and 4
            // activate the MIC and EAR outputs respectively, whereas when reading from
            // the same port, bit 6 is the EAR input bit. Depending on the voltage levels
            // on the pin that controls those lines, the EAR input may be activated with
            // its corresponding output bit 4 alone, or MIC may also need to be active.
            // To be safe, only enable the EAR input if both MIC and EAR outputs are active.
            //
            // Per the same source, bits 0-4 default to set and are reset based on keyboard
            // input, which we ignore, and bits 5-7 are always set, so we need to set every
            // bit, except the EAR input bit which is set based on the above logic.
            let ear_in = cpu.ports[0xFE] & 0b0001_1000 == 0; // true if the EAR input should activate
            cpu.ports[0xFE] = 0b1011_1111 | (!ear_in as u8) << 6; // invert the boolean since bits are active-low
        }

        match cpu.registers[RegisterPairType::PC] {
            0x00 => break, // Test execution has completed.
            0x10 => {
                // Emulate the ZX Spectrum ROM print A character routine.

                // If a TAB character was received earlier, the following two bytes act
                // as a 16-bit little-endian parameter for the alignment.
                if tab_alignment_bytes > 0 {
                    // Technically, only the least significant five bits are relevant to the
                    // final alignment value, but process the most significant byte anyway.
                    tab_alignment = u16::from_le_bytes([
                        (tab_alignment >> 8) as u8,
                        cpu.registers[SingleRegisterType::A],
                    ]);
                    // Decrement the counter.
                    tab_alignment_bytes -= 1;
                    // We have the full alignment value, so pad the output line by the appropriate amount.
                    if tab_alignment_bytes == 0 {
                        let alignment_column = (tab_alignment % 32) as usize;
                        let line_length = output_line.chars().count();
                        if alignment_column < line_length {
                            // Move to the next line if the current line is past the alignment column.
                            output_line
                                .push_str(format!("\n{: <1$}", "", alignment_column).as_str());
                        } else {
                            // Pad the current line up to the alignment column.
                            output_line.push_str(
                                format!("{: <1$}", "", alignment_column - line_length).as_str(),
                            );
                        }
                    }

                    continue;
                }

                // Process the received character.
                let character = cpu.registers[SingleRegisterType::A] as char;
                match character {
                    '\r' => {
                        // ZX Spectrum ENTER character; in standard ASCII, this is CR.
                        // Before flushing the line, check for pass/fail results.
                        if output_line.contains("FAILED") {
                            test_failed = true;
                        } else if output_line.contains("OK") {
                            test_passed = true;
                        }

                        println!("{}", output_line);
                        output_line.clear();
                    }
                    '\u{17}' => {
                        // ZX Spectrum TAB control character; in standard ASCII, this is ETB.
                        // Reset the alignment value and process the next two characters as the alignment parameter.
                        tab_alignment_bytes = 2;
                        tab_alignment = 0;
                    }
                    '\u{7F}' => output_line.push('©'), // ZX Spectrum © character; in standard ASCII, this is DEL.
                    _ => output_line.push(character),
                }
            }
            0x1601 => {} // Ignore the ZX Spectrum ROM channel open routine.
            val => {
                if val < 0x8000 {
                    println!("{:4X}", val);
                }
                assert!(
                    val > 0x8000,
                    "infinite loop detected (jump before the program)"
                );
            }
        };
    }

    if test_failed {
        Err("test(s) failed")
    } else if !test_passed {
        Err("unexpected output (no test passed)")
    } else {
        Ok(())
    }
}

#[ignore]
#[test]
fn run_z80test_suites() {
    if let Err(err) = run_z80test_suite(&Z80FULL[0x5B..]) {
        println!("{:-<32}", "");
        if let Err(err) = run_z80test_suite(&Z80FLAGS[0x5B..]) {
            println!("{:-<32}", "");
            if let Err(err) = run_z80test_suite(&Z80DOC[0x5B..]) {
                println!("{:-<32}", "");
                if let Err(err) = run_z80test_suite(&Z80DOCFLAGS[0x5B..]) {
                    panic!("z80docflags: {}", err);
                }
                panic!("z80doc: {}", err);
            }
            panic!("z80flags: {}", err);
        }
        panic!("z80full: {}", err);
    }
}
