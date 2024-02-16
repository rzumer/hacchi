use dez80::register::{RegisterPairType, SingleRegisterType};
use hacchi::cpu::Z80;
use test_case::test_case;

const ZEXALL2: &[u8] = include_bytes!("zexall2.tap");

fn run_exerciser_test(input_bytes: &[u8], test_idx: usize) -> Result<(), ()> {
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
    cpu.registers[RegisterPairType::PC] = 0x9C4F; // Test start program location
    cpu.registers[RegisterPairType::SP] = 0xFFFE;
    cpu.registers[RegisterPairType::HL] = 0x8043 + 2 * test_idx as u16; // Test location lookup table entry

    let mut test_output = String::new();

    loop {
        cpu.step();

        match cpu.registers[RegisterPairType::PC] {
            0x00 => break, // Test execution has completed.
            0x10 => {
                // Emulate the ZX Spectrum ROM print A character routine.
                let character = cpu.registers[SingleRegisterType::A] as char;
                test_output.push(character);
            }
            0x1601 => {} // Ignore the ZX Spectrum ROM channel open routine.
            val => assert!(
                val > 0x8000,
                "infinite loop detected (jump before the program)"
            ),
        };
    }

    print!("{}", test_output);
    if test_output.contains("OK") {
        Ok(())
    } else {
        Err(())
    }
}

#[ignore]
#[test_case(0; "scf")]
#[test_case(1; "ccf")]
#[test_case(2; "scf+ccf")]
#[test_case(3; "ccf+scf")]
#[test_case(4; "bit n,a")]
#[test_case(5; "bit n,(hl)")]
#[test_case(6; "bit n,(<ix,iy>+1)")]
#[test_case(7; "bit n,<b,c,d,e,h,l,(hl),a>")]
#[test_case(8; "daa")]
#[test_case(9; "cpl")]
#[test_case(10; "<adc,sbc> hl,<bc,de,hl,sp>")]
#[test_case(11; "add hl,<bc,de,hl,sp>")]
#[test_case(12; "add ix,<bc,de,ix,sp>")]
#[test_case(13; "add iy,<bc,de,iy,sp>")]
#[test_case(14; "aluop a,nn")]
#[test_case(15; "aluop a,<b,c,d,e,h,l,(hl),a>")]
#[test_case(16; "aluop a,<ixh,ixl,iyh,iyl>")]
#[test_case(17; "aluop a,(<ix,iy>+1)")]
#[test_case(18; "cpd<r>")]
#[test_case(19; "cpi<r>")]
#[test_case(20; "<inc,dec> a")]
#[test_case(21; "<inc,dec> b")]
#[test_case(22; "<inc,dec> bc")]
#[test_case(23; "<inc,dec> c")]
#[test_case(24; "<inc,dec> d")]
#[test_case(25; "<inc,dec> de")]
#[test_case(26; "<inc,dec> e")]
#[test_case(27; "<inc,dec> h")]
#[test_case(28; "<inc,dec> hl")]
#[test_case(29; "<inc,dec> ix")]
#[test_case(30; "<inc,dec> iy")]
#[test_case(31; "<inc,dec> l")]
#[test_case(32; "<inc,dec> (hl)")]
#[test_case(33; "<inc,dec> sp")]
#[test_case(34; "<inc,dec> (<ix,iy>+1)")]
#[test_case(35; "<inc,dec> ixh")]
#[test_case(36; "<inc,dec> ixl")]
#[test_case(37; "<inc,dec> iyh")]
#[test_case(38; "<inc,dec> iyl")]
#[test_case(39; "ld <bc,de>,(nnnn)")]
#[test_case(40; "ld hl,(nnnn)")]
#[test_case(41; "ld sp,(nnnn)")]
#[test_case(42; "ld <ix,iy>,(nnnn)")]
#[test_case(43; "ld (nnnn),<bc,de>")]
#[test_case(44; "ld (nnnn),hl")]
#[test_case(45; "ld (nnnn),sp")]
#[test_case(46; "ld (nnnn),<ix,iy>")]
#[test_case(47; "ld <bc,de,hl,sp>,nnnn")]
#[test_case(48; "ld <ix,iy>,nnnn")]
#[test_case(49; "ld a,<(bc),(de)>")]
#[test_case(50; "ld <b,c,d,e,h,l,(hl),a>,nn")]
#[test_case(51; "ld (<ix,iy>+1),nn")]
#[test_case(52; "ld <b,c,d,e>,(<ix,iy>+1)")]
#[test_case(53; "ld <h,l>,(<ix,iy>+1)")]
#[test_case(54; "ld a,(<ix,iy>+1)")]
#[test_case(55; "ld <ixh,ixl,iyh,iyl>,nn")]
#[test_case(56; "ld <bcdehla>,<bcdehla>")]
#[test_case(57; "ld <bcdexya>,<bcdexya>")]
#[test_case(58; "ld a,(nnnn) / ld (nnnn),a")]
#[test_case(59; "ldd<r> (1)")]
#[test_case(60; "ldd<r> (2)")]
#[test_case(61; "ldi<r> (1)")]
#[test_case(62; "ldi<r> (2)")]
#[test_case(63; "neg")]
#[test_case(64; "<rrd,rld>")]
#[test_case(65; "<rlca,rrca,rla,rra>")]
#[test_case(66; "shf/rot (<ix,iy>+1)")]
#[test_case(67; "shf/rot <b,c,d,e,h,l,(hl),a>")]
#[test_case(68; "<set,res> n,<bcdehl(hl)a>")]
#[test_case(69; "<set,res> n,(<ix,iy>+1)")]
#[test_case(70; "ld (<ix,iy>+1),<b,c,d,e>")]
#[test_case(71; "ld (<ix,iy>+1),<h,l>")]
#[test_case(72; "ld (<ix,iy>+1),a")]
#[test_case(73; "ld (<bc,de>),a")]
fn run_zexall2_test(test_idx: usize) {
    // Truncate the start bytes, which contain the loader and TAP headers.
    if run_exerciser_test(&ZEXALL2[0x57..], test_idx).is_err() {
        panic!("error detected")
    }
}
