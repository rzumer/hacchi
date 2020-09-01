use dez80::instruction::InstructionDecoder;
use dez80::register::{RegisterPairType, SingleRegisterType};
use hacchi::cpu::Z80;
use test_case::test_case;

const ZEXDOC: &[u8] = include_bytes!("zexdoc.com");
const ZEXALL: &[u8] = include_bytes!("zexall.com");

/// Emulates CP/M BDOS calls needed by the Z80 instruction exerciser.
/// Reference: [rz80](https://docs.rs/crate/rz80/0.1.1/source/tests/test_zex.rs)
fn bdos_syscall(cpu: &mut Z80) -> String {
    let mut string = String::new();

    match cpu.registers[SingleRegisterType::C] {
        2 => {
            // output a character
            let character = cpu.registers[SingleRegisterType::E] as char;
            string.push(character);
        }
        9 => {
            // output a string
            let mut addr = cpu.registers[RegisterPairType::DE];
            let mut mem = cpu.memory.read_byte(addr);

            while mem as char != '$' {
                // add a character to the string
                string.push(mem as char);
                // move to the next character
                addr += 1;
                mem = cpu.memory.read_byte(addr);
            }
        }
        _ => {
            panic!(
                "unknown CP/M BDOS system call: 0x{:02X}",
                cpu.registers[SingleRegisterType::C]
            );
        }
    }

    print!("{}", string);
    string
}

fn run_exerciser_test(input_bytes: &[u8], test_idx: usize) -> Result<(), ()> {
    let mut cpu = Z80::default();
    cpu.reset();

    cpu.memory.chips.get_mut("RAM").unwrap()[0x100..input_bytes.len() + 0x100]
        .copy_from_slice(input_bytes);
    cpu.memory.write_byte(5, 0xC9); // set the RET opcode at the system call memory location so the program can resume
    cpu.registers[RegisterPairType::PC] = 0x1AE2;
    cpu.registers[RegisterPairType::SP] = 0xFFFE;
    cpu.registers[RegisterPairType::HL] = 0x013A + 2 * test_idx as u16;

    let mut decoder = InstructionDecoder::new();

    loop {
        let mut instruction = None;
        for i in 0..std::u16::MAX {
            instruction = decoder.decode_byte(
                cpu.memory
                    .read_byte(cpu.registers[RegisterPairType::PC].wrapping_add(i)),
            );

            if instruction.is_some() {
                break;
            }
        }

        cpu.work_queue
            .push_back(instruction.expect("instruction decoding failed"));
        cpu.flush();

        match cpu.registers[RegisterPairType::PC] {
            5 => {
                if bdos_syscall(&mut cpu).trim().is_empty() {
                    // A whitespace-only string is output after printing
                    // checksums following an error. We could detect
                    // strings that contain "ERROR" as well, but this
                    // would not allow the rest of the line, including
                    // checksums, to be displayed.
                    return Err(());
                }
            }
            0 => break, // Test execution has completed.
            val => assert!(
                val > 0x100,
                "infinite loop detected (jump before the program)"
            ),
        };
    }

    Ok(())
}

#[ignore]
#[test_case(0; "<adc,sbc> hl,<bc,de,hl,sp>")]
#[test_case(1; "add hl,<bc,de,hl,sp>")]
#[test_case(2; "add ix,<bc,de,ix,sp>")]
#[test_case(3; "add iy,<bc,de,iy,sp>")]
#[test_case(4; "aluop a,nn")]
#[test_case(5; "aluop a,<b,c,d,e,h,l,(hl),a>")]
#[test_case(6; "aluop a,<ixh,ixl,iyh,iyl>")]
#[test_case(7; "aluop a,(<ix,iy>+1)")]
#[test_case(8; "bit n,(<ix,iy>+1)")]
#[test_case(9; "bit n,<b,c,d,e,h,l,(hl),a>")]
#[test_case(10; "cpd<r>")]
#[test_case(11; "cpi<r>")]
#[test_case(12; "<daa,cpl,scf,ccf>")]
#[test_case(13; "<inc,dec> a")]
#[test_case(14; "<inc,dec> b")]
#[test_case(15; "<inc,dec> bc")]
#[test_case(16; "<inc,dec> c")]
#[test_case(17; "<inc,dec> d")]
#[test_case(18; "<inc,dec> de")]
#[test_case(19; "<inc,dec> e")]
#[test_case(20; "<inc,dec> h")]
#[test_case(21; "<inc,dec> hl")]
#[test_case(22; "<inc,dec> ix")]
#[test_case(23; "<inc,dec> iy")]
#[test_case(24; "<inc,dec> l")]
#[test_case(25; "<inc,dec> (hl)")]
#[test_case(26; "<inc,dec> sp")]
#[test_case(27; "<inc,dec> (<ix,iy>+1)")]
#[test_case(28; "<inc,dec> ixh")]
#[test_case(29; "<inc,dec> ixl")]
#[test_case(30; "<inc,dec> iyh")]
#[test_case(31; "<inc,dec> iyl")]
#[test_case(32; "ld <bc,de>,(nnnn)")]
#[test_case(33; "ld hl,(nnnn)")]
#[test_case(34; "ld sp,(nnnn)")]
#[test_case(35; "ld <ix,iy>,(nnnn)")]
#[test_case(36; "ld (nnnn),<bc,de>")]
#[test_case(37; "ld (nnnn),hl")]
#[test_case(38; "ld (nnnn),sp")]
#[test_case(39; "ld (nnnn),<ix,iy>")]
#[test_case(40; "ld <bc,de,hl,sp>,nnnn")]
#[test_case(41; "ld <ix,iy>,nnnn")]
#[test_case(42; "ld a,<(bc),(de)>")]
#[test_case(43; "ld <b,c,d,e,h,l,(hl),a>,nn")]
#[test_case(44; "ld (<ix,iy>+1),nn")]
#[test_case(45; "ld <b,c,d,e>,(<ix,iy>+1)")]
#[test_case(46; "ld <h,l>,(<ix,iy>+1)")]
#[test_case(47; "ld a,(<ix,iy>+1)")]
#[test_case(48; "ld <ixh,ixl,iyh,iyl>,nn")]
#[test_case(49; "ld <bcdehla>,<bcdehla>")]
#[test_case(50; "ld <bcdexya>,<bcdexya>")]
#[test_case(51; "ld a,(nnnn) / ld (nnnn),a")]
#[test_case(52; "ldd<r> (1)")]
#[test_case(53; "ldd<r> (2)")]
#[test_case(54; "ldi<r> (1)")]
#[test_case(55; "ldi<r> (2)")]
#[test_case(56; "neg")]
#[test_case(57; "<rrd,rld>")]
#[test_case(58; "<rlca,rrca,rla,rra>")]
#[test_case(59; "shf/rot (<ix,iy>+1)")]
#[test_case(60; "shf/rot <b,c,d,e,h,l,(hl),a>")]
#[test_case(61; "<set,res> n,<bcdehl(hl)a>")]
#[test_case(62; "<set,res> n,(<ix,iy>+1)")]
#[test_case(63; "ld (<ix,iy>+1),<b,c,d,e>")]
#[test_case(64; "ld (<ix,iy>+1),<h,l>")]
#[test_case(65; "ld (<ix,iy>+1),a")]
#[test_case(66; "ld (<bc,de>),a")]
fn run_zex_test(test_idx: usize) {
    if run_exerciser_test(ZEXALL, test_idx).is_err() {
        // If ZEXALL fails, try ZEXDOC to narrow the error down.
        if run_exerciser_test(ZEXDOC, test_idx).is_err() {
            panic!("error detected in documented flags and registers");
        }

        panic!("error detected in undocumented flags")
    }
}
