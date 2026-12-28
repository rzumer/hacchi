//! Tests of the AY-3-8910 through its pins. Page numbers refer to its data manual (General Instrument, February 1979),
//! which writes the numbers of the registers in octal.

use hacchi::psg::{Ay38910, Function};

const TONE_PERIOD: u8 = 0x00;
const NOISE_PERIOD: u8 = 0x06;
const MIXER: u8 = 0x07;
const VOLUME_A: u8 = 0x08;
const ENVELOPE_PERIOD: u8 = 0x0B;
const ENVELOPE_SHAPE: u8 = 0x0D;
const PORT_A: u8 = 0x0E;

/// The value of the mixer that turns every tone and noise off, so that the outputs are at the level of their volume.
const CONSTANT: u8 = 0x3F;

/// The voltages of volumes 0 to 15, relative to a silent output, as Couriersud measured them (`ay8910.cpp` of MAME).
const VOLUMES: [f32; 16] = [
    0.0000, 0.0106, 0.0150, 0.0222, 0.0320, 0.0466, 0.0665, 0.1039, 0.1237, 0.1986, 0.2803, 0.3548,
    0.4702, 0.6030, 0.7530, 0.9250,
];

/// Gives the chip an access, which lasts for one period of the clock like the pause after it.
fn access(chip: &mut Ay38910, function: Function, data: u8) {
    chip.set_bus(function, data);
    run(chip, 1);
    chip.set_bus(Function::Inactive, 0);
    run(chip, 1);
}

fn write(chip: &mut Ay38910, register: u8, data: u8) {
    access(chip, Function::LatchAddress, register);
    access(chip, Function::Write, data);
}

fn write_all(chip: &mut Ay38910, registers: &[(u8, u8)]) {
    for &(register, data) in registers {
        write(chip, register, data);
    }
}

/// Selects a register and reads it, while the circuit around the chip pulls some of the pins of the ports low.
fn read(chip: &mut Ay38910, register: u8, inputs: [u8; 2]) -> Option<u8> {
    access(chip, Function::LatchAddress, register);
    chip.set_bus(Function::Read, 0);
    chip.read(inputs)
}

fn run(chip: &mut Ay38910, periods: u64) {
    let mut remaining = periods;
    while remaining > 0 {
        remaining -= chip.run(remaining);
    }
}

/// Returns the volumes of channel A from its next change on, for steps of the given duration within which no channel
/// changes.
fn steps(chip: &mut Ay38910, duration: u64, count: usize) -> Vec<usize> {
    chip.run(1 << 20);
    let mut next_step = || {
        let voltage = chip.analog_outputs()[0];
        assert_eq!(duration, chip.run(duration));
        VOLUMES.iter().position(|&volume| volume == voltage).unwrap()
    };
    (0..count).map(|_| next_step()).collect()
}

/// The frequency of a tone is that of the clock divided by 16 * TP (p. 19). It is high for half of the time, and a TP
/// of 0 is the same as 1 in the circuit.
#[test_case::test_case(0, 1; "TP 0")]
#[test_case::test_case(1, 1; "TP 1")]
#[test_case::test_case(0x123, 0x123; "TP 123")]
#[test_case::test_case(0xFFF, 0xFFF; "TP FFF")]
fn tone(tp: u16, period: u64) {
    let mut chip = Ay38910::default();
    let [lower, upper] = tp.to_le_bytes();
    let registers = [(TONE_PERIOD, lower), (TONE_PERIOD + 1, upper), (MIXER, 0x3E), (VOLUME_A, 15)];
    write_all(&mut chip, &registers);
    steps(&mut chip, 1, 1);
    let steps = steps(&mut chip, 8 * period, 5);
    assert!(steps == [0, 15, 0, 15, 0] || steps == [15, 0, 15, 0, 15]);
}

/// The frequency of the noise is that of the clock divided by 16 * NP (p. 20), and an NP of 0 is the same as 1 in the
/// circuit. It repeats after 131,071 steps, each of which depends on two earlier ones.
#[test_case::test_case(0, 1; "NP 0")]
#[test_case::test_case(1, 1; "NP 1")]
#[test_case::test_case(31, 31; "NP 31")]
fn noise(np: u8, period: u64) {
    let mut chip = Ay38910::default();
    write_all(&mut chip, &[(NOISE_PERIOD, np), (MIXER, 0x37), (VOLUME_A, 15)]);
    let count = if period == 1 { 131_071 + 17 } else { 1000 };
    let steps = steps(&mut chip, 16 * period, count);
    let bits: Vec<_> = steps.into_iter().map(|volume| volume == 0).collect();
    assert!(bits.contains(&true));
    assert!(bits.windows(18).all(|bits| bits[17] == bits[0] ^ bits[3]));
    if period == 1 {
        assert_eq!(bits[..17], bits[131_071..]);
    }
}

/// A channel is only high while both its tone and its noise are, unless they are off (p. 21).
#[test]
fn mixer() {
    let mut chip = Ay38910::default();
    // The three tones have the same phase as long as their period does not change. Channel A has the tone and the
    // noise, channel B only the tone, and channel C only the noise.
    write_all(&mut chip, &[(MIXER, 0x14), (VOLUME_A, 15), (VOLUME_A + 1, 15), (VOLUME_A + 2, 15)]);
    let mut combinations = 0u8;
    for _ in 0..1000 {
        let [both, tone, noise] = chip.analog_outputs().map(|voltage| voltage > 0.0);
        assert_eq!(tone && noise, both);
        combinations |= 1 << (2 * u8::from(tone) + u8::from(noise));
        chip.run(1 << 20);
    }
    assert_eq!(0b1111, combinations);
}

#[test]
fn volumes() {
    let mut chip = Ay38910::default();
    write(&mut chip, MIXER, CONSTANT);
    for (volume, voltage) in (0..).zip(VOLUMES) {
        for channel in 0..3 {
            write(&mut chip, VOLUME_A + channel, volume);
        }
        assert_eq!([voltage; 3], chip.analog_outputs());
    }
}

/// The envelope repeats at the frequency of the clock divided by 256 * EP (p. 24), and has 16 levels (p. 27). An EP of
/// 0 is the same as 1 in the circuit.
#[test_case::test_case(0, 1; "EP 0")]
#[test_case::test_case(1, 1; "EP 1")]
#[test_case::test_case(0x123, 0x123; "EP 123")]
fn envelope_period(ep: u16, period: u64) {
    let mut chip = Ay38910::default();
    let [lower, upper] = ep.to_le_bytes();
    let period_registers = [(ENVELOPE_PERIOD, lower), (ENVELOPE_PERIOD + 1, upper)];
    write_all(&mut chip, &[(MIXER, CONSTANT), (VOLUME_A, 0x10)]);
    write_all(&mut chip, &period_registers);
    write(&mut chip, ENVELOPE_SHAPE, 0x0C);
    let levels = steps(&mut chip, 256 * period / 16, 48);
    let start = levels.iter().position(|&level| level == 0).unwrap();
    assert!(levels[start..].iter().copied().eq((0..16).cycle().take(48 - start)));
}

/// The shapes of the envelope (figure 7, p. 26), as the levels at the beginning and at the end of each of the first
/// four ramps. A write restarts the envelope, even if it does not change the shape.
#[test_case::test_case(0..4, [(15, 0), (0, 0), (0, 0), (0, 0)]; "falling once")]
#[test_case::test_case(4..8, [(0, 15), (0, 0), (0, 0), (0, 0)]; "rising once")]
#[test_case::test_case(8..9, [(15, 0); 4]; "falling")]
#[test_case::test_case(9..10, [(15, 0), (0, 0), (0, 0), (0, 0)]; "falling and low")]
#[test_case::test_case(10..11, [(15, 0), (0, 15), (15, 0), (0, 15)]; "falling and rising")]
#[test_case::test_case(11..12, [(15, 0), (15, 15), (15, 15), (15, 15)]; "falling and high")]
#[test_case::test_case(12..13, [(0, 15); 4]; "rising")]
#[test_case::test_case(13..14, [(0, 15), (15, 15), (15, 15), (15, 15)]; "rising and high")]
#[test_case::test_case(14..15, [(0, 15), (15, 0), (0, 15), (15, 0)]; "rising and falling")]
#[test_case::test_case(15..16, [(0, 15), (0, 0), (0, 0), (0, 0)]; "rising and low")]
fn envelope_shapes(shapes: std::ops::Range<u8>, ramps: [(usize, usize); 4]) {
    /// The duration of a step, with an EP of 32.
    const STEP: u64 = 16 * 32;
    let mut chip = Ay38910::default();
    write_all(&mut chip, &[(MIXER, CONSTANT), (VOLUME_A, 0x10), (ENVELOPE_PERIOD, 32)]);
    for shape in shapes.clone().chain(shapes) {
        write(&mut chip, ENVELOPE_SHAPE, shape);
        // The first step begins with the next count.
        run(&mut chip, 8);
        for (first, last) in ramps {
            assert_eq!(VOLUMES[first], chip.analog_outputs()[0]);
            run(&mut chip, 15 * STEP);
            assert_eq!(VOLUMES[last], chip.analog_outputs()[0]);
            run(&mut chip, STEP);
        }
    }
}

/// Registers keep what is written to them, except for the bits that they do not have, which are read as 0. Addresses
/// above 0F select none (p. 13), and a register is only written while it is selected.
#[test]
fn registers() {
    let mut chip = Ay38910::default();
    write(&mut chip, 0x10, 0xFF);
    for (register, bits) in (0..)
        .zip([0xFF, 0x0F, 0xFF, 0x0F, 0xFF, 0x0F, 0x1F, 0xFF, 0x1F, 0x1F, 0x1F, 0xFF, 0xFF, 0x0F])
    {
        assert_eq!(Some(0), read(&mut chip, register, [0xFF; 2]));
        write(&mut chip, register, 0xFF);
        assert_eq!(Some(bits), read(&mut chip, register, [0xFF; 2]));
        chip.set_bus(Function::Inactive, 0);
        assert_eq!(None, chip.read([0xFF; 2]));
    }
    assert_eq!(None, read(&mut chip, 0x10, [0xFF; 2]));
}

/// The ports are inputs until bits 6 and 7 of register 7 are set (p. 21).
#[test]
fn ports() {
    let mut chip = Ay38910::default();
    write_all(&mut chip, &[(PORT_A, 0x5A), (PORT_A + 1, 0xC3)]);
    let inputs = [0x3C, 0xF0];
    for (mixer, expected) in
        [(0x00, inputs), (0x40, [0x18, 0xF0]), (0x80, [0x3C, 0xC0]), (0xC0, [0x18, 0xC0])]
    {
        write(&mut chip, MIXER, mixer);
        assert_eq!(expected.map(Some), [0, 1].map(|port| read(&mut chip, PORT_A + port, inputs)));
    }
}

/// A reset clears every register (p. 13), and the chip ignores writes for as long as it lasts.
#[test]
fn reset() {
    let mut chip = Ay38910::default();
    for register in 0..16 {
        write(&mut chip, register, 0xFF);
    }
    chip.set_reset(true);
    write(&mut chip, MIXER, 0xFF);
    assert_eq!([0.0; 3], chip.analog_outputs());
    chip.set_reset(false);
    for register in 0..16 {
        let expected = if register < PORT_A { 0 } else { 0xFF };
        assert_eq!(Some(expected), read(&mut chip, register, [0xFF; 2]));
    }
}

/// The chip latches an address that is still on the bus when a reset ends.
#[test]
fn address_after_reset() {
    let mut chip = Ay38910::default();
    chip.set_reset(true);
    chip.set_bus(Function::LatchAddress, VOLUME_A);
    chip.set_reset(false);
    access(&mut chip, Function::Write, 0x5A);
    assert_eq!(Some(0x1A), read(&mut chip, VOLUME_A, [0xFF; 2]));
}

/// The levels are the same as those of lvd's model of the die at the end of every period of the clock, while the same
/// random accesses and resets begin and end at any time. This is the checksum of the output of that model.
#[test]
fn die() {
    let mut random = 1u32;
    let mut next = |limit: u32| {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (random >> 16) % limit
    };
    let mut chip = Ay38910::default();
    let mut checksum = 0xCBF2_9CE4_8422_2325u64;
    // The numbers of periods until the next reset and until the end of the current one.
    let (mut time_to_reset, mut reset_time) = (0, 0);
    for _ in 0..3000 {
        let register = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 13][next(15) as usize];
        let data = match register {
            7 | 13 => next(0x100),
            8..=10 if next(2) == 0 => 0x10,
            8..=10 => next(0x10),
            1 | 3 | 5 | 12 => 0x10 * next(0x10) + next(8) / 7,
            _ => next(8),
        } as u8;
        for (function, data, duration) in [
            (Function::LatchAddress, register, 1 + next(12)),
            (Function::Inactive, 0, 1 + next(12)),
            (Function::Write, data, 1 + next(12)),
            (Function::Inactive, 0, 1 + next(300)),
        ] {
            chip.set_bus(function, data);
            for _ in 0..duration {
                if time_to_reset == 0 {
                    (time_to_reset, reset_time) = (10_000 + next(20_000), 10 + next(20));
                    chip.set_reset(true);
                } else if reset_time == 1 {
                    chip.set_reset(false);
                }
                time_to_reset -= 1;
                reset_time = reset_time.saturating_sub(1);
                chip.run(1);
                for voltage in chip.analog_outputs() {
                    let volume = VOLUMES.iter().position(|&volume| volume == voltage).unwrap();
                    checksum = (checksum ^ volume as u64).wrapping_mul(0x100_0000_01B3);
                }
            }
        }
    }
    assert_eq!(0xA3E3_2D25_2A6C_7F81, checksum);
}
