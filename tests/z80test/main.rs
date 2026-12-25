#![allow(clippy::zero_prefixed_literal, reason = "z80test numbers its tests with three digits")]

#[path = "../common/mod.rs"]
mod common;

use common::System;
use dez80::instruction::Operand;
use dez80::register::{RegisterPairType, SingleRegisterType};
use hacchi::cpu::Z80Variant;
use image::io::Reader as ImageReader;
use image::{GenericImage, GenericImageView, ImageBuffer, ImageFormat, Rgb, RgbImage};
use std::io::Cursor;
use test_case::test_case;

// The expected CRCs of the SCF (ST) and CCF (ST) tests in z80flags and z80full differ from version 1.2a.
// They were updated to match the corrected behavior of ST variants, pending an official release.
// See https://github.com/raxoft/z80test/pull/7.
const Z80DOCFLAGS: &[u8] = include_bytes!("z80docflags.tap"); // Standard tests, documented flags only
const Z80DOC: &[u8] = include_bytes!("z80doc.tap"); // Standard tests, documented flags and registers
const Z80FLAGS: &[u8] = include_bytes!("z80flags.tap"); // Standard tests, all flags
const Z80FULL: &[u8] = include_bytes!("z80full.tap"); // Standard tests, all flags and registers
const Z80CCF: &[u8] = include_bytes!("z80ccf.tap"); // Tests CCF behavior through flags after each instruction
const Z80CCFSCR: &[u8] = include_bytes!("z80ccfscr.tap"); // Visualizes CCF behavior through an on-screen test pattern
const Z80MEMPTR: &[u8] = include_bytes!("z80memptr.tap"); // Tests WZ through flags after each instruction

// Reference video output images for the z80ccfscr test suite
const Z80CCFSCR_REF_NEC: &[u8] = include_bytes!("img/z80ccfscr-nec.png");
const Z80CCFSCR_REF_ST_CMOS: &[u8] = include_bytes!("img/z80ccfscr-st-cmos.png");
const Z80CCFSCR_REF_ZILOG: &[u8] = include_bytes!("img/z80ccfscr-zilog.png");

/// Compare ZX Spectrum screen memory contents with a reference image and ensure they match.
fn compare_screen_memory(cpu: &System, reference_image: &[u8]) {
    const SCREEN_WIDTH: u32 = 256;
    const SCREEN_HEIGHT: u32 = 192;

    // Create an image buffer to hold the RGB values of the screen memory contents.
    // Initialize it with the non-bright white default colour.
    let mut screen_img: RgbImage =
        ImageBuffer::from_pixel(SCREEN_WIDTH, SCREEN_HEIGHT, Rgb([191, 191, 191]));

    for y in 0..SCREEN_HEIGHT {
        for x in 0..SCREEN_WIDTH {
            // Convert coordinates to ZX Spectrum screen memory bitmap and colour attribute addresses.
            let bitmap_addr = 0x4000
                | y << 2 & 0b00000000_11100000
                | y << 5 & 0b00011000_00000000
                | y << 8 & 0b00000111_00000000
                | x >> 3 & 0b00000000_00011111;
            let colour_attr_addr = 0x5800 + (y >> 3) * (SCREEN_WIDTH >> 3) + (x >> 3);
            let bitmap = cpu.bus.memory.read_byte(bitmap_addr as u16);
            let colour_attr = cpu.bus.memory.read_byte(colour_attr_addr as u16);

            // Decode the pixel properties to determine the RGB values.
            let pixel_on = bitmap & (0b1000_0000 >> (x % 8)) != 0;
            let paper = (colour_attr >> 3) & 0b0000_0111;
            let ink = colour_attr & 0b0000_0111;
            let colour = if pixel_on { ink } else { paper };
            let flash = colour_attr & 0b1000_0000 != 0;
            assert!(!flash, "flash not supported");
            let bright = colour_attr & 0b0100_0000 != 0;
            let intensity = 0b1011_1111 | (bright as u8) << 6;
            let (g, r, b) = (
                if colour & 0b100 != 0 { intensity } else { 0 },
                if colour & 0b010 != 0 { intensity } else { 0 },
                if colour & 0b001 != 0 { intensity } else { 0 },
            );

            // Write the pixel to the buffer.
            screen_img.put_pixel(x, y, image::Rgb([r, g, b]));
        }
    }

    const BORDER_HORIZONTAL: u32 = 48; // Reference image border (underscan) width
    const BORDER_VERTICAL: u32 = 24; // Reference image border (underscan) height
                                     // Decode the reference image.
    let mut reader = ImageReader::new(Cursor::new(reference_image));
    reader.set_format(ImageFormat::Png);
    let mut ref_img: RgbImage = reader.decode().unwrap().into();
    // Crop the reference image to the ZX Spectrum screen area for comparison.
    let ref_screen_view =
        ref_img.sub_image(BORDER_HORIZONTAL, BORDER_VERTICAL, SCREEN_WIDTH, SCREEN_HEIGHT);

    // Compare the screen memory contents with the reference image.
    for y in 0..SCREEN_HEIGHT {
        for x in 0..SCREEN_WIDTH {
            let screen_pixel = *screen_img.get_pixel(x, y);
            let ref_pixel = ref_screen_view.get_pixel(x, y);
            assert_eq!(
                ref_pixel, screen_pixel,
                "screen memory mismatch at {}x{} (expected {:?}, got {:?})",
                x, y, ref_pixel, screen_pixel
            );
        }
    }
}

fn run_exerciser_test(
    input_bytes: &[u8],
    pc_start: u16,
    mut cpu_init: impl FnMut(&mut System),
) -> Result<(), &str> {
    let mut cpu = System::default();
    cpu.power_on();

    // Load the program at 0x8000 (the origin set in the source code). All address references are relative to this
    // value.
    cpu.bus.memory[0x8000..input_bytes.len() + 0x8000].copy_from_slice(input_bytes);
    // Set the RET opcode at ROM memory locations called by the program so that it can resume.
    // 0x10 is the location of the print A character routine in the ZX Spectrum ROM, which we emulate.
    cpu.bus.memory.write_byte(0x10, 0xC9);
    // 0x1601 is the location of the channel open routine in the ZX Spectrum ROM, which we ignore.
    cpu.bus.memory.write_byte(0x1601, 0xC9);
    cpu.registers[RegisterPairType::PC] = pc_start; // Test start program location
    cpu.registers[RegisterPairType::SP] = 0xFFFE;
    cpu_init(&mut cpu);

    let mut output_line = String::new(); // Output line buffer
    let mut tab_alignment = 0; // 16-bit alignment parameter sent after a TAB character
    let mut tab_alignment_bytes = 0; // Number of bytes remaining for the alignment parameter

    loop {
        cpu.step();

        if cpu.instruction.destination == Some(Operand::PortDirect(0xFE)) {
            // Intercept writes to the ZX Spectrum's Uncommitted Logic Array I/O port.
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
            let ear_in = cpu.bus.ports[0xFE] & 0b0001_1000 == 0; // true if the EAR input should activate
            cpu.bus.ports[0xFE] = 0b1011_1111 | (!ear_in as u8) << 6; // invert the boolean since bits are active-low
        }

        match cpu.registers[RegisterPairType::PC] {
            0x00 => break, // Program execution has completed.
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

                // Process the received character, stopping execution when the line ends.
                let character = cpu.registers[SingleRegisterType::A] as char;
                match character {
                    '\r' => {
                        // ZX Spectrum ENTER character; in standard ASCII, this is CR.
                        println!("{}", output_line);

                        // If the line indicates a test failure, keep going to print the failure cause.
                        // Otherwise, stop execution.
                        if output_line.contains("FAILED") {
                            output_line.clear();
                            continue;
                        } else {
                            break;
                        }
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
            val => assert!(val > 0x8000, "infinite loop detected (jump before the program)"),
        };
    }

    if output_line.contains("OK") {
        Ok(())
    } else if output_line.contains("CRC") {
        Err("CRC mismatch")
    } else if output_line.contains("IN FE") {
        Err("IN FE mismatch")
    } else {
        Err("unexpected output")
    }
}

#[ignore]
#[test_case(000; "SELF TEST")]
#[test_case(001; "SCF")]
#[test_case(002; "CCF")]
#[test_case(003; "SCF (NEC)")]
#[test_case(004; "CCF (NEC)")]
#[test_case(005; "SCF (ST)")]
#[test_case(006; "CCF (ST)")]
#[test_case(007; "SCF+CCF")]
#[test_case(008; "CCF+SCF")]
#[test_case(009; "DAA")]
#[test_case(010; "CPL")]
#[test_case(011; "NEG")]
#[test_case(012; "NEG'")]
#[test_case(013; "ADD A,N")]
#[test_case(014; "ADC A,N")]
#[test_case(015; "SUB A,N")]
#[test_case(016; "SBC A,N")]
#[test_case(017; "AND N")]
#[test_case(018; "XOR N")]
#[test_case(019; "OR N")]
#[test_case(020; "CP N")]
#[test_case(021; "ALO A,A")]
#[test_case(022; "ALO A,[B,C]")]
#[test_case(023; "ALO A,[D,E]")]
#[test_case(024; "ALO A,[H,L]")]
#[test_case(025; "ALO A,(HL)")]
#[test_case(026; "ALO A,[HX,LX]")]
#[test_case(027; "ALO A,[HY,LY]")]
#[test_case(028; "ALO A,(XY)")]
#[test_case(029; "RLCA")]
#[test_case(030; "RRCA")]
#[test_case(031; "RLA")]
#[test_case(032; "RRA")]
#[test_case(033; "RLD")]
#[test_case(034; "RRD")]
#[test_case(035; "RLC A")]
#[test_case(036; "RRC A")]
#[test_case(037; "RL A")]
#[test_case(038; "RR A")]
#[test_case(039; "SLA A")]
#[test_case(040; "SRA A")]
#[test_case(041; "SLIA A")]
#[test_case(042; "SRL A")]
#[test_case(043; "RLC [R,(HL)]")]
#[test_case(044; "RRC [R,(HL)]")]
#[test_case(045; "RL [R,(HL)]")]
#[test_case(046; "RR [R,(HL)]")]
#[test_case(047; "SLA [R,(HL)]")]
#[test_case(048; "SRA [R,(HL)]")]
#[test_case(049; "SLIA [R,(HL)]")]
#[test_case(050; "SRL [R,(HL)]")]
#[test_case(051; "SRO (XY)")]
#[test_case(052; "SRO (XY),R")]
#[test_case(053; "INC A")]
#[test_case(054; "DEC A")]
#[test_case(055; "INC [R,(HL)]")]
#[test_case(056; "DEC [R,(HL)]")]
#[test_case(057; "INC X")]
#[test_case(058; "DEC X")]
#[test_case(059; "INC (XY)")]
#[test_case(060; "DEC (XY)")]
#[test_case(061; "INC RR")]
#[test_case(062; "DEC RR")]
#[test_case(063; "INC XY")]
#[test_case(064; "DEC XY")]
#[test_case(065; "ADD HL,RR")]
#[test_case(066; "ADD IX,RR")]
#[test_case(067; "ADD IY,RR")]
#[test_case(068; "ADC HL,RR")]
#[test_case(069; "SBC HL,RR")]
#[test_case(070; "BIT N,A")]
#[test_case(071; "BIT N,(HL)")]
#[test_case(072; "BIT N,[R,(HL)]")]
#[test_case(073; "BIT N,(XY)")]
#[test_case(074; "BIT N,(XY),R")]
#[test_case(075; "SET N,A")]
#[test_case(076; "SET N,(HL)")]
#[test_case(077; "SET N,[R,(HL)]")]
#[test_case(078; "SET N,(XY)")]
#[test_case(079; "SET N,(XY),R")]
#[test_case(080; "RES N,A")]
#[test_case(081; "RES N,(HL)")]
#[test_case(082; "RES N,[R,(HL)]")]
#[test_case(083; "RES N,(XY)")]
#[test_case(084; "RES N,(XY),R")]
#[test_case(085; "LDI")]
#[test_case(086; "LDD")]
#[test_case(087; "LDIR")]
#[test_case(088; "LDDR")]
#[test_case(089; "LDIR->NOP'")]
#[test_case(090; "LDDR->NOP'")]
#[test_case(091; "CPI")]
#[test_case(092; "CPD")]
#[test_case(093; "CPIR")]
#[test_case(094; "CPDR")]
#[test_case(095; "IN A,(N)")]
#[test_case(096; "IN R,(C)")]
#[test_case(097; "IN (C)")]
#[test_case(098; "INI")]
#[test_case(099; "IND")]
#[test_case(100; "INIR")]
#[test_case(101; "INDR")]
#[test_case(102; "INIR->NOP'")]
#[test_case(103; "INDR->NOP'")]
#[test_case(104; "OUT (N),A")]
#[test_case(105; "OUT (C),R")]
#[test_case(106; "OUT (C),0")]
#[test_case(107; "OUTI")]
#[test_case(108; "OUTD")]
#[test_case(109; "OTIR")]
#[test_case(110; "OTDR")]
#[test_case(111; "JP NN")]
#[test_case(112; "JP CC,NN")]
#[test_case(113; "JP (HL)")]
#[test_case(114; "JP (XY)")]
#[test_case(115; "JR N")]
#[test_case(116; "JR CC,N")]
#[test_case(117; "DJNZ N")]
#[test_case(118; "CALL NN")]
#[test_case(119; "CALL CC,NN")]
#[test_case(120; "RET")]
#[test_case(121; "RET CC")]
#[test_case(122; "RETN")]
#[test_case(123; "RETI")]
#[test_case(124; "RETI/RETN")]
#[test_case(125; "PUSH+POP RR")]
#[test_case(126; "POP+PUSH AF")]
#[test_case(127; "PUSH+POP XY")]
#[test_case(128; "EX DE,HL")]
#[test_case(129; "EX AF,AF'")]
#[test_case(130; "EXX")]
#[test_case(131; "EX (SP),HL")]
#[test_case(132; "EX (SP),XY")]
#[test_case(133; "LD [R,(HL)],[R,(HL)]")]
#[test_case(134; "LD [X,(XY)],[X,(XY)]")]
#[test_case(135; "LD R,(XY)")]
#[test_case(136; "LD (XY),R")]
#[test_case(137; "LD [R,(HL)],N")]
#[test_case(138; "LD X,N")]
#[test_case(139; "LD (XY),N")]
#[test_case(140; "LD A,([BC,DE])")]
#[test_case(141; "LD ([BC,DE]),A")]
#[test_case(142; "LD A,(NN)")]
#[test_case(143; "LD (NN),A")]
#[test_case(144; "LD RR,NN")]
#[test_case(145; "LD XY,NN")]
#[test_case(146; "LD HL,(NN)")]
#[test_case(147; "LD XY,(NN)")]
#[test_case(148; "LD RR,(NN)")]
#[test_case(149; "LD (NN),HL")]
#[test_case(150; "LD (NN),XY")]
#[test_case(151; "LD (NN),RR")]
#[test_case(152; "LD SP,HL")]
#[test_case(153; "LD SP,XY")]
#[test_case(154; "LD I,A")]
#[test_case(155; "LD R,A")]
#[test_case(156; "LD A,I")]
#[test_case(157; "LD A,R")]
#[test_case(158; "EI+DI")]
#[test_case(159; "IM N")]
fn z80test_standard(test_idx: usize) {
    const TAP_OFFSET: usize = 0x5B; // Length of the loader and TAP headers to truncate from the input
    let cpu_variant = match test_idx {
        003 | 004 => Z80Variant::NEC, // Tests for SCF/CCF behavior specific to NEC variants
        005 | 006 => Z80Variant::ST, // Tests for SCF/CCF behavior specific to STMicroelectronics variants
        _ => Z80Variant::NMOS,
    };
    let init = |cpu: &mut System| {
        cpu.variant = cpu_variant;
        cpu.registers[RegisterPairType::HL] = 0x887A + 2 * test_idx as u16; // Test location lookup table entry
        cpu.registers[SingleRegisterType::C] = test_idx as u8; // Test case number (zero-indexed)
        cpu.registers[SingleRegisterType::B] = match cpu.variant {
            // Non-default tests are skipped unless the error counter (B register) is non-zero,
            // because the first test cases are expected to fail on variants.
            Z80Variant::NEC | Z80Variant::ST => 1,
            Z80Variant::NMOS => 0,
            _ => unreachable!(),
        };
        // The 0xFE port is set during each test case, but it is validated beforehand for IN tests.
        // The order of operations doesn't matter when all tests run sequentially, but since we
        // jump to test cases directly, we need to initialize it here.
        cpu.bus.ports[0xFE] = 0b1011_1111;
    };

    if let Err(err) = run_exerciser_test(&Z80FULL[TAP_OFFSET..], 0x803D, init) {
        println!("{:-^32}", "z80flags");
        if let Err(err) = run_exerciser_test(&Z80FLAGS[TAP_OFFSET..], 0x803E, init) {
            println!("{:-^32}", "z80doc");
            if let Err(err) = run_exerciser_test(&Z80DOC[TAP_OFFSET..], 0x803C, init) {
                println!("{:-^32}", "z80docflags");
                if let Err(err) = run_exerciser_test(&Z80DOCFLAGS[TAP_OFFSET..], 0x8042, init) {
                    panic!("z80docflags: {}", err);
                }
                panic!("z80doc: {}", err);
            }
            panic!("z80flags: {}", err);
        }
        panic!("z80full: {}", err);
    }
}

#[ignore]
#[test_case(000; "SELF TEST")]
#[test_case(001; "SCF")]
#[test_case(002; "CCF")]
#[test_case(003; "SCF (NEC)")]
#[test_case(004; "CCF (NEC)")]
#[test_case(005; "SCF (ST)")]
#[test_case(006; "CCF (ST)")]
#[test_case(007; "SCF+CCF")]
#[test_case(008; "CCF+SCF")]
#[test_case(009; "DAA")]
#[test_case(010; "CPL")]
#[test_case(011; "NEG")]
#[test_case(012; "NEG'")]
#[test_case(013; "ADD A,N")]
#[test_case(014; "ADC A,N")]
#[test_case(015; "SUB A,N")]
#[test_case(016; "SBC A,N")]
#[test_case(017; "AND N")]
#[test_case(018; "XOR N")]
#[test_case(019; "OR N")]
#[test_case(020; "CP N")]
#[test_case(021; "ALO A,A")]
#[test_case(022; "ALO A,[B,C]")]
#[test_case(023; "ALO A,[D,E]")]
#[test_case(024; "ALO A,[H,L]")]
#[test_case(025; "ALO A,(HL)")]
#[test_case(026; "ALO A,[HX,LX]")]
#[test_case(027; "ALO A,[HY,LY]")]
#[test_case(028; "ALO A,(XY)")]
#[test_case(029; "RLCA")]
#[test_case(030; "RRCA")]
#[test_case(031; "RLA")]
#[test_case(032; "RRA")]
#[test_case(033; "RLD")]
#[test_case(034; "RRD")]
#[test_case(035; "RLC A")]
#[test_case(036; "RRC A")]
#[test_case(037; "RL A")]
#[test_case(038; "RR A")]
#[test_case(039; "SLA A")]
#[test_case(040; "SRA A")]
#[test_case(041; "SLIA A")]
#[test_case(042; "SRL A")]
#[test_case(043; "RLC [R,(HL)]")]
#[test_case(044; "RRC [R,(HL)]")]
#[test_case(045; "RL [R,(HL)]")]
#[test_case(046; "RR [R,(HL)]")]
#[test_case(047; "SLA [R,(HL)]")]
#[test_case(048; "SRA [R,(HL)]")]
#[test_case(049; "SLIA [R,(HL)]")]
#[test_case(050; "SRL [R,(HL)]")]
#[test_case(051; "SRO (XY)")]
#[test_case(052; "SRO (XY),R")]
#[test_case(053; "INC A")]
#[test_case(054; "DEC A")]
#[test_case(055; "INC [R,(HL)]")]
#[test_case(056; "DEC [R,(HL)]")]
#[test_case(057; "INC X")]
#[test_case(058; "DEC X")]
#[test_case(059; "INC (XY)")]
#[test_case(060; "DEC (XY)")]
#[test_case(061; "INC RR")]
#[test_case(062; "DEC RR")]
#[test_case(063; "INC XY")]
#[test_case(064; "DEC XY")]
#[test_case(065; "ADD HL,RR")]
#[test_case(066; "ADD IX,RR")]
#[test_case(067; "ADD IY,RR")]
#[test_case(068; "ADC HL,RR")]
#[test_case(069; "SBC HL,RR")]
#[test_case(070; "BIT N,A")]
#[test_case(071; "BIT N,(HL)")]
#[test_case(072; "BIT N,[R,(HL)]")]
#[test_case(073; "BIT N,(XY)")]
#[test_case(074; "BIT N,(XY),R")]
#[test_case(075; "SET N,A")]
#[test_case(076; "SET N,(HL)")]
#[test_case(077; "SET N,[R,(HL)]")]
#[test_case(078; "SET N,(XY)")]
#[test_case(079; "SET N,(XY),R")]
#[test_case(080; "RES N,A")]
#[test_case(081; "RES N,(HL)")]
#[test_case(082; "RES N,[R,(HL)]")]
#[test_case(083; "RES N,(XY)")]
#[test_case(084; "RES N,(XY),R")]
#[test_case(085; "LDI")]
#[test_case(086; "LDD")]
#[test_case(087; "LDIR")]
#[test_case(088; "LDDR")]
#[test_case(089; "LDIR->NOP'")]
#[test_case(090; "LDDR->NOP'")]
#[test_case(091; "CPI")]
#[test_case(092; "CPD")]
#[test_case(093; "CPIR")]
#[test_case(094; "CPDR")]
#[test_case(095; "IN A,(N)")]
#[test_case(096; "IN R,(C)")]
#[test_case(097; "IN (C)")]
#[test_case(098; "INI")]
#[test_case(099; "IND")]
#[test_case(100; "INIR")]
#[test_case(101; "INDR")]
#[test_case(102; "INIR->NOP'")]
#[test_case(103; "INDR->NOP'")]
#[test_case(104; "OUT (N),A")]
#[test_case(105; "OUT (C),R")]
#[test_case(106; "OUT (C),0")]
#[test_case(107; "OUTI")]
#[test_case(108; "OUTD")]
#[test_case(109; "OTIR")]
#[test_case(110; "OTDR")]
#[test_case(111; "JP NN")]
#[test_case(112; "JP CC,NN")]
#[test_case(113; "JP (HL)")]
#[test_case(114; "JP (XY)")]
#[test_case(115; "JR N")]
#[test_case(116; "JR CC,N")]
#[test_case(117; "DJNZ N")]
#[test_case(118; "CALL NN")]
#[test_case(119; "CALL CC,NN")]
#[test_case(120; "RET")]
#[test_case(121; "RET CC")]
#[test_case(122; "RETN")]
#[test_case(123; "RETI")]
#[test_case(124; "RETI/RETN")]
#[test_case(125; "PUSH+POP RR")]
#[test_case(126; "POP+PUSH AF")]
#[test_case(127; "PUSH+POP XY")]
#[test_case(128; "EX DE,HL")]
#[test_case(129; "EX AF,AF'")]
#[test_case(130; "EXX")]
#[test_case(131; "EX (SP),HL")]
#[test_case(132; "EX (SP),XY")]
#[test_case(133; "LD [R,(HL)],[R,(HL)]")]
#[test_case(134; "LD [X,(XY)],[X,(XY)]")]
#[test_case(135; "LD R,(XY)")]
#[test_case(136; "LD (XY),R")]
#[test_case(137; "LD [R,(HL)],N")]
#[test_case(138; "LD X,N")]
#[test_case(139; "LD (XY),N")]
#[test_case(140; "LD A,([BC,DE])")]
#[test_case(141; "LD ([BC,DE]),A")]
#[test_case(142; "LD A,(NN)")]
#[test_case(143; "LD (NN),A")]
#[test_case(144; "LD RR,NN")]
#[test_case(145; "LD XY,NN")]
#[test_case(146; "LD HL,(NN)")]
#[test_case(147; "LD XY,(NN)")]
#[test_case(148; "LD RR,(NN)")]
#[test_case(149; "LD (NN),HL")]
#[test_case(150; "LD (NN),XY")]
#[test_case(151; "LD (NN),RR")]
#[test_case(152; "LD SP,HL")]
#[test_case(153; "LD SP,XY")]
#[test_case(154; "LD I,A")]
#[test_case(155; "LD R,A")]
#[test_case(156; "LD A,I")]
#[test_case(157; "LD A,R")]
#[test_case(158; "EI+DI")]
#[test_case(159; "IM N")]
fn z80test_ccf(test_idx: usize) {
    const TAP_OFFSET: usize = 0x5B; // Length of the loader and TAP headers to truncate from the input
    let cpu_variant = match test_idx {
        003 | 004 => Z80Variant::NEC, // Tests for SCF/CCF behavior specific to NEC variants
        005 | 006 => Z80Variant::ST, // Tests for SCF/CCF behavior specific to STMicroelectronics variants
        _ => Z80Variant::NMOS,
    };
    let init = |cpu: &mut System| {
        cpu.variant = cpu_variant;
        cpu.registers[RegisterPairType::HL] = 0x887F + 2 * test_idx as u16; // Test location lookup table entry
        cpu.registers[SingleRegisterType::C] = test_idx as u8; // Test case number (zero-indexed)
        cpu.registers[SingleRegisterType::B] = match cpu.variant {
            // Non-default tests are skipped unless the error counter (B register) is non-zero,
            // because the first test cases are expected to fail on variants.
            Z80Variant::NEC | Z80Variant::ST => 1,
            Z80Variant::NMOS => 0,
            _ => unreachable!(),
        };
        // The 0xFE port is set during each test case, but it is validated beforehand for IN tests.
        // The order of operations doesn't matter when all tests run sequentially, but since we
        // jump to test cases directly, we need to initialize it here.
        cpu.bus.ports[0xFE] = 0b1011_1111;
    };

    if let Err(err) = run_exerciser_test(&Z80CCF[TAP_OFFSET..], 0x803C, init) {
        panic!("z80ccf: {}", err);
    }
}

#[ignore]
#[test_case(Z80Variant::NMOS; "Zilog NMOS")]
#[test_case(Z80Variant::CMOS; "Zilog CMOS")]
#[test_case(Z80Variant::NEC; "NEC NMOS")]
#[test_case(Z80Variant::ST; "ST CMOS")]
fn z80test_ccfscr(variant: Z80Variant) {
    const TAP_OFFSET: usize = 0x5B; // Length of the loader and TAP headers to truncate from the input

    let mut cpu = System::default();
    cpu.variant = variant;
    cpu.power_on();

    // Truncate the start bytes, which contain the loader and TAP headers.
    let input_bytes = &Z80CCFSCR[TAP_OFFSET..];
    // Load the program at 0x8000 (the origin set in the source code). All address references are relative to this
    // value.
    cpu.bus.memory[0x8000..input_bytes.len() + 0x8000].copy_from_slice(input_bytes);
    // Set the default colour attribute for the screen.
    cpu.bus.memory[0x5800..0x5B00].fill(0b00111000);
    cpu.registers[RegisterPairType::PC] = 0x8000; // Program start location
    cpu.registers[RegisterPairType::SP] = 0xFFFE;

    // It takes fewer than 60,000 instruction cycles to complete the test pattern,
    // and it remains static afterwards. Run for 100,000 cycles just to make sure
    // the screen memory is stable.
    for _ in 0..100_000 {
        cpu.step();
    }
    let reference_image = match cpu.variant {
        Z80Variant::NMOS | Z80Variant::CMOS => Z80CCFSCR_REF_ZILOG,
        Z80Variant::NEC => Z80CCFSCR_REF_NEC,
        Z80Variant::ST => Z80CCFSCR_REF_ST_CMOS,
    };
    compare_screen_memory(&cpu, reference_image);
}

#[ignore]
#[test_case(000; "SELF TEST")]
#[test_case(001; "SCF")]
#[test_case(002; "CCF")]
#[test_case(003; "SCF (NEC)")]
#[test_case(004; "CCF (NEC)")]
#[test_case(005; "SCF (ST)")]
#[test_case(006; "CCF (ST)")]
#[test_case(007; "SCF+CCF")]
#[test_case(008; "CCF+SCF")]
#[test_case(009; "DAA")]
#[test_case(010; "CPL")]
#[test_case(011; "NEG")]
#[test_case(012; "NEG'")]
#[test_case(013; "ADD A,N")]
#[test_case(014; "ADC A,N")]
#[test_case(015; "SUB A,N")]
#[test_case(016; "SBC A,N")]
#[test_case(017; "AND N")]
#[test_case(018; "XOR N")]
#[test_case(019; "OR N")]
#[test_case(020; "CP N")]
#[test_case(021; "ALO A,A")]
#[test_case(022; "ALO A,[B,C]")]
#[test_case(023; "ALO A,[D,E]")]
#[test_case(024; "ALO A,[H,L]")]
#[test_case(025; "ALO A,(HL)")]
#[test_case(026; "ALO A,[HX,LX]")]
#[test_case(027; "ALO A,[HY,LY]")]
#[test_case(028; "ALO A,(XY)")]
#[test_case(029; "RLCA")]
#[test_case(030; "RRCA")]
#[test_case(031; "RLA")]
#[test_case(032; "RRA")]
#[test_case(033; "RLD")]
#[test_case(034; "RRD")]
#[test_case(035; "RLC A")]
#[test_case(036; "RRC A")]
#[test_case(037; "RL A")]
#[test_case(038; "RR A")]
#[test_case(039; "SLA A")]
#[test_case(040; "SRA A")]
#[test_case(041; "SLIA A")]
#[test_case(042; "SRL A")]
#[test_case(043; "RLC [R,(HL)]")]
#[test_case(044; "RRC [R,(HL)]")]
#[test_case(045; "RL [R,(HL)]")]
#[test_case(046; "RR [R,(HL)]")]
#[test_case(047; "SLA [R,(HL)]")]
#[test_case(048; "SRA [R,(HL)]")]
#[test_case(049; "SLIA [R,(HL)]")]
#[test_case(050; "SRL [R,(HL)]")]
#[test_case(051; "SRO (XY)")]
#[test_case(052; "SRO (XY),R")]
#[test_case(053; "INC A")]
#[test_case(054; "DEC A")]
#[test_case(055; "INC [R,(HL)]")]
#[test_case(056; "DEC [R,(HL)]")]
#[test_case(057; "INC X")]
#[test_case(058; "DEC X")]
#[test_case(059; "INC (XY)")]
#[test_case(060; "DEC (XY)")]
#[test_case(061; "INC RR")]
#[test_case(062; "DEC RR")]
#[test_case(063; "INC XY")]
#[test_case(064; "DEC XY")]
#[test_case(065; "ADD HL,RR")]
#[test_case(066; "ADD IX,RR")]
#[test_case(067; "ADD IY,RR")]
#[test_case(068; "ADC HL,RR")]
#[test_case(069; "SBC HL,RR")]
#[test_case(070; "BIT N,A")]
#[test_case(071; "BIT N,(HL)")]
#[test_case(072; "BIT N,[R,(HL)]")]
#[test_case(073; "BIT N,(XY)")]
#[test_case(074; "BIT N,(XY),R")]
#[test_case(075; "SET N,A")]
#[test_case(076; "SET N,(HL)")]
#[test_case(077; "SET N,[R,(HL)]")]
#[test_case(078; "SET N,(XY)")]
#[test_case(079; "SET N,(XY),R")]
#[test_case(080; "RES N,A")]
#[test_case(081; "RES N,(HL)")]
#[test_case(082; "RES N,[R,(HL)]")]
#[test_case(083; "RES N,(XY)")]
#[test_case(084; "RES N,(XY),R")]
#[test_case(085; "LDI")]
#[test_case(086; "LDD")]
#[test_case(087; "LDIR")]
#[test_case(088; "LDDR")]
#[test_case(089; "LDIR->NOP'")]
#[test_case(090; "LDDR->NOP'")]
#[test_case(091; "CPI")]
#[test_case(092; "CPD")]
#[test_case(093; "CPIR")]
#[test_case(094; "CPDR")]
#[test_case(095; "IN A,(N)")]
#[test_case(096; "IN R,(C)")]
#[test_case(097; "IN (C)")]
#[test_case(098; "INI")]
#[test_case(099; "IND")]
#[test_case(100; "INIR")]
#[test_case(101; "INDR")]
#[test_case(102; "INIR->NOP'")]
#[test_case(103; "INDR->NOP'")]
#[test_case(104; "OUT (N),A")]
#[test_case(105; "OUT (C),R")]
#[test_case(106; "OUT (C),0")]
#[test_case(107; "OUTI")]
#[test_case(108; "OUTD")]
#[test_case(109; "OTIR")]
#[test_case(110; "OTDR")]
#[test_case(111; "JP NN")]
#[test_case(112; "JP CC,NN")]
#[test_case(113; "JP (HL)")]
#[test_case(114; "JP (XY)")]
#[test_case(115; "JR N")]
#[test_case(116; "JR CC,N")]
#[test_case(117; "DJNZ N")]
#[test_case(118; "CALL NN")]
#[test_case(119; "CALL CC,NN")]
#[test_case(120; "RET")]
#[test_case(121; "RET CC")]
#[test_case(122; "RETN")]
#[test_case(123; "RETI")]
#[test_case(124; "RETI/RETN")]
#[test_case(125; "PUSH+POP RR")]
#[test_case(126; "POP+PUSH AF")]
#[test_case(127; "PUSH+POP XY")]
#[test_case(128; "EX DE,HL")]
#[test_case(129; "EX AF,AF'")]
#[test_case(130; "EXX")]
#[test_case(131; "EX (SP),HL")]
#[test_case(132; "EX (SP),XY")]
#[test_case(133; "LD [R,(HL)],[R,(HL)]")]
#[test_case(134; "LD [X,(XY)],[X,(XY)]")]
#[test_case(135; "LD R,(XY)")]
#[test_case(136; "LD (XY),R")]
#[test_case(137; "LD [R,(HL)],N")]
#[test_case(138; "LD X,N")]
#[test_case(139; "LD (XY),N")]
#[test_case(140; "LD A,([BC,DE])")]
#[test_case(141; "LD ([BC,DE]),A")]
#[test_case(142; "LD A,(NN)")]
#[test_case(143; "LD (NN),A")]
#[test_case(144; "LD RR,NN")]
#[test_case(145; "LD XY,NN")]
#[test_case(146; "LD HL,(NN)")]
#[test_case(147; "LD XY,(NN)")]
#[test_case(148; "LD RR,(NN)")]
#[test_case(149; "LD (NN),HL")]
#[test_case(150; "LD (NN),XY")]
#[test_case(151; "LD (NN),RR")]
#[test_case(152; "LD SP,HL")]
#[test_case(153; "LD SP,XY")]
#[test_case(154; "LD I,A")]
#[test_case(155; "LD R,A")]
#[test_case(156; "LD A,I")]
#[test_case(157; "LD A,R")]
#[test_case(158; "EI+DI")]
#[test_case(159; "IM N")]
fn z80test_memptr(test_idx: usize) {
    const TAP_OFFSET: usize = 0x5B; // Length of the loader and TAP headers to truncate from the input
    let cpu_variant = match test_idx {
        003 | 004 => Z80Variant::NEC, // Tests for SCF/CCF behavior specific to NEC variants
        005 | 006 => Z80Variant::ST, // Tests for SCF/CCF behavior specific to STMicroelectronics variants
        _ => Z80Variant::NMOS,
    };
    let init = |cpu: &mut System| {
        cpu.variant = cpu_variant;
        cpu.registers[RegisterPairType::HL] = 0x887A + 2 * test_idx as u16; // Test location lookup table entry
        cpu.registers[SingleRegisterType::C] = test_idx as u8; // Test case number (zero-indexed)
        cpu.registers[SingleRegisterType::B] = match cpu.variant {
            // Non-default tests are skipped unless the error counter (B register) is non-zero,
            // because the first test cases are expected to fail on variants.
            Z80Variant::NEC | Z80Variant::ST => 1,
            Z80Variant::NMOS => 0,
            _ => unreachable!(),
        };
        // The 0xFE port is set during each test case, but it is validated beforehand for IN tests.
        // The order of operations doesn't matter when all tests run sequentially, but since we
        // jump to test cases directly, we need to initialize it here.
        cpu.bus.ports[0xFE] = 0b1011_1111;
    };

    if let Err(err) = run_exerciser_test(&Z80MEMPTR[TAP_OFFSET..], 0x803F, init) {
        panic!("z80memptr: {}", err);
    }
}
