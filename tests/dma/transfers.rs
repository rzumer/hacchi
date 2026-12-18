//! Validates the sequence of DMA cycles according to Intel's MCS-85 User's Manual, September 1978, p. 5-70 to 5-77.

use hacchi::dma::{Outputs, I8257};
use test_case::test_case;

const MODE_SET: u8 = 8;
const STATUS: u8 = 8;

// Mode set register bits, in addition to the enable bits for each channel.
const ROTATING_PRIORITY: u8 = 1 << 4;
const TC_STOP: u8 = 1 << 6;
const AUTO_LOAD: u8 = 1 << 7;

// Status register bits, in addition to the terminal count bits for each channel.
const UPDATE: u8 = 1 << 4;

// Cycle types, in the upper bits of the terminal count register.
const WRITE: u16 = 0x4000;
const READ: u16 = 0x8000;

/// A DMA cycle, as seen by the memory and the peripheral at the end of the write command.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Cycle {
    channel: usize,
    address: u16,
    tc: bool,
    mark: bool,
}

/// Programs the address and terminal count registers of a channel.
fn program(chip: &mut I8257, channel: u8, address: u16, terminal_count: u16) {
    for (register, value) in [(2 * channel, address), (2 * channel + 1, terminal_count)] {
        let [lower, upper] = value.to_le_bytes();
        chip.write(register, lower);
        chip.write(register, upper);
    }
}

/// Reads the address and terminal count registers of a channel.
fn read_channel(chip: &mut I8257, channel: u8) -> (u16, u16) {
    let mut read = |register| {
        let lower = super::read(chip, register);
        u16::from_le_bytes([lower, super::read(chip, register)])
    };
    (read(2 * channel), read(2 * channel + 1))
}

/// Runs the chip until the end of the next transfer, or returns `None` if it remains idle.
/// The bus is always granted on request. The levels of the request lines are given as a function of the outputs.
fn run_cycle(chip: &mut I8257, drq: impl Fn(&Outputs) -> [bool; 4]) -> Option<Cycle> {
    // The upper byte of the address, which an external latch holds once the address strobe is over.
    let mut upper_address = 0;
    for _ in 0..8 {
        chip.falling_edge(drq(chip.outputs()), chip.outputs().hrq);
        let outputs = *chip.outputs();
        if outputs.adstb {
            upper_address = outputs.data?;
        }
        chip.rising_edge(true);

        // The write command ends one clock edge before the rest of the cycle.
        if outputs.iow && !chip.outputs().iow || outputs.memw && !chip.outputs().memw {
            let channel = outputs.dack.iter().position(|dack| *dack)?;
            let address = u16::from_be_bytes([upper_address, outputs.address?]);
            return Some(Cycle { channel, address, tc: outputs.tc, mark: outputs.mark });
        }
    }
    None
}

/// Requests a single DMA cycle for a channel, by withdrawing the request when it is acknowledged.
/// The chip releases the bus in between, such that its registers can be accessed.
fn run_single_cycle(chip: &mut I8257, channel: usize) -> Option<Cycle> {
    let cycle = run_cycle(chip, |outputs| {
        let mut drq = [false; 4];
        drq[channel] = !outputs.dack[channel];
        drq
    });
    // Leave the last state and release the bus.
    chip.falling_edge([false; 4], false);
    chip.rising_edge(true);
    assert!(!chip.outputs().aen);
    cycle
}

/// Requests a given number of DMA cycles in a row, and returns the channels that are served.
fn run_burst(chip: &mut I8257, drq: [bool; 4], length: usize) -> Vec<usize> {
    (0..length).map_while(|_| run_cycle(chip, |_| drq)).map(|cycle| cycle.channel).collect()
}

/// TC is activated after the programmed number of cycles plus one. MARK "always occurs at 128 (and all multiples
/// of 128) cycles from the end of the data block" (p. 5-73), which includes its last cycle.
#[test_case(0, &[1]; "1 byte")]
#[test_case(127, &[128]; "128 bytes")]
#[test_case(255, &[128, 256]; "256 bytes")]
#[test_case(299, &[44, 172, 300]; "300 bytes")]
fn terminal_count_and_mark(count: u16, expected_marks: &[u16]) {
    let mut chip = I8257::default();
    program(&mut chip, 3, 0xFFF0, WRITE | count);
    chip.write(MODE_SET, 0b1000);

    for byte in 1..=count + 1 {
        let expected = Cycle {
            channel: 3,
            address: 0xFFF0u16.wrapping_add(byte - 1),
            tc: byte == count + 1,
            mark: expected_marks.contains(&byte),
        };
        assert_eq!(0, super::read(&mut chip, STATUS));
        assert_eq!(Some(expected), run_single_cycle(&mut chip, 3));
    }
    assert_eq!(0b1000, super::read(&mut chip, STATUS));
}

/// Without the TC stop option, "the occurrence of the TC output has no effect on the channel enable bits" (p. 5-74).
/// The count then wraps around without affecting the cycle type.
#[test]
fn terminal_count_without_stop() {
    let mut chip = I8257::default();
    program(&mut chip, 0, 0x1000, READ);
    chip.write(MODE_SET, 0b0001);

    assert!(run_single_cycle(&mut chip, 0).unwrap().tc);
    assert_eq!((0x1001, READ | 0x3FFF), read_channel(&mut chip, 0));

    let expected = Cycle { channel: 0, address: 0x1001, tc: false, mark: false };
    assert_eq!(Some(expected), run_single_cycle(&mut chip, 0));
    assert_eq!((0x1002, READ | 0x3FFE), read_channel(&mut chip, 0));
}

#[test]
fn terminal_count_stop() {
    let mut chip = I8257::default();
    program(&mut chip, 0, 0x1000, READ | 1);
    program(&mut chip, 1, 0x2000, READ | 9);
    chip.write(MODE_SET, TC_STOP | 0b0011);

    // Channel 0 is disabled at the end of its block despite still requesting cycles. Channel 1 follows immediately.
    assert_eq!(vec![0, 0, 1, 1], run_burst(&mut chip, [true, true, false, false], 4));

    // The remaining cycle was already requested.
    assert_eq!(vec![1], run_burst(&mut chip, [true, false, false, false], 8));
    assert_eq!(0b0001, super::read(&mut chip, STATUS));

    // The channel must be enabled again to continue.
    chip.write(MODE_SET, TC_STOP | 0b0011);
    assert_eq!(Some(0x1002), run_single_cycle(&mut chip, 0).map(|cycle| cycle.address));
}

/// "Channels 2 and 3 can still be loaded with separate values if Channel 2 is loaded before loading Channel 3."
/// This follows the block chaining example in Figure 5, "Autoload Timing" (p. 5-75).
#[test]
fn auto_load_block_chaining() {
    let mut chip = I8257::default();
    let cycle = |address, tc| Some(Cycle { channel: 2, address, tc, mark: tc });

    // TC stop has no effect on channel 2 in this mode.
    chip.write(MODE_SET, AUTO_LOAD | TC_STOP | 0b0100);
    program(&mut chip, 2, 0x1000, READ | 1);
    program(&mut chip, 3, 0x2000, WRITE | 2);
    assert_eq!(cycle(0x1000, false), run_single_cycle(&mut chip, 2));
    assert_eq!(0, super::read(&mut chip, STATUS));

    // The update flag is set along with the TC output, but channel 2 is only loaded by its next cycle.
    assert_eq!(cycle(0x1001, true), run_single_cycle(&mut chip, 2));
    assert_eq!(UPDATE | 0b0100, super::read(&mut chip, STATUS));
    assert_eq!((0x1002, READ | 0x3FFF), read_channel(&mut chip, 2));

    // The next cycle is the first one of the new block, and clears the update flag.
    assert_eq!(cycle(0x2000, false), run_single_cycle(&mut chip, 2));
    assert_eq!(0, super::read(&mut chip, STATUS));
    assert_eq!((0x2001, WRITE | 1), read_channel(&mut chip, 2));

    // Channel 3 is not modified, and can now be loaded with the parameters of another block.
    assert_eq!((0x2000, WRITE | 2), read_channel(&mut chip, 3));
    program(&mut chip, 3, 0x3000, READ | 5);
    assert_eq!(cycle(0x2001, false), run_single_cycle(&mut chip, 2));
    assert_eq!(cycle(0x2002, true), run_single_cycle(&mut chip, 2));
    assert_eq!(cycle(0x3000, false), run_single_cycle(&mut chip, 2));
}

/// Repeats a block that was programmed once, in a single burst.
#[test]
fn auto_load_block_repeat() {
    let mut chip = I8257::default();
    chip.write(MODE_SET, AUTO_LOAD | 0b0100);
    program(&mut chip, 2, 0x1000, READ | 2);

    for byte in 0..9 {
        let cycle = run_cycle(&mut chip, |_| [false, false, true, false]).unwrap();
        assert_eq!((0x1000 + byte % 3, byte % 3 == 2), (cycle.address, cycle.tc));
    }
}

/// A cycle that both starts and ends a block leaves the update flag set, as it requires another update.
/// This is inferred from the description of the flag, since this case is not documented.
#[test]
fn auto_load_single_byte_block() {
    let mut chip = I8257::default();
    chip.write(MODE_SET, AUTO_LOAD | 0b0100);
    program(&mut chip, 2, 0x1000, READ);

    for _ in 0..3 {
        let expected = Cycle { channel: 2, address: 0x1000, tc: true, mark: true };
        assert_eq!(Some(expected), run_single_cycle(&mut chip, 2));
        assert_eq!(UPDATE | 0b0100, super::read(&mut chip, STATUS));
    }
}

/// Channel 3 "is still available to the user if the Channel 3 enable bit is set, but use of this channel will change
/// the values to be auto loaded into Channel 2" (p. 5-75).
#[test]
fn auto_load_with_channel_3_enabled() {
    let mut chip = I8257::default();
    chip.write(MODE_SET, AUTO_LOAD | 0b1100);
    program(&mut chip, 2, 0x1000, READ);
    program(&mut chip, 3, 0x2000, READ | 7);

    run_single_cycle(&mut chip, 2);
    run_single_cycle(&mut chip, 3);
    assert_eq!(Some(0x2001), run_single_cycle(&mut chip, 2).map(|cycle| cycle.address));
}

/// Leaving auto load mode clears the update flag, so it also cancels the update that it stands for.
/// This is inferred from the description of the flag as well.
#[test]
fn auto_load_cancelled() {
    let mut chip = I8257::default();
    chip.write(MODE_SET, AUTO_LOAD | 0b0100);
    program(&mut chip, 2, 0x1000, READ);
    run_single_cycle(&mut chip, 2);

    chip.write(MODE_SET, 0b0100);
    assert_eq!(Some(0x1001), run_single_cycle(&mut chip, 2).map(|cycle| cycle.address));
}

#[test]
fn disabled_channels() {
    let mut chip = I8257::default();
    (0..4).for_each(|channel| program(&mut chip, channel, 0, READ | 9));
    assert_eq!(None, run_cycle(&mut chip, |_| [true; 4]));

    chip.write(MODE_SET, 0b0100);
    assert_eq!(None, run_cycle(&mut chip, |_| [true, true, false, true]));
    assert_eq!(vec![2, 2, 2], run_burst(&mut chip, [true; 4], 3));
}

/// "Channel 0 has the highest priority and Channel 3 has the lowest priority" (p. 5-74).
#[test]
fn fixed_priority() {
    let mut chip = I8257::default();
    (0..4).for_each(|channel| program(&mut chip, channel, 0, READ | 9));
    chip.write(MODE_SET, 0b1111);
    assert_eq!(vec![0, 0, 0], run_burst(&mut chip, [true; 4], 3));

    // "A burst mode transfer in a lower priority channel will be overridden by a higher priority request. Once the high
    // priority transfer has completed control will return to the lower priority channel if its DRQ is still active."
    // (p. 5-77). Requests take effect from the following cycle, as they are sampled at the end of the current one.
    assert_eq!(vec![0, 3], run_burst(&mut chip, [false, false, false, true], 2));
    assert_eq!(vec![3, 1], run_burst(&mut chip, [false, true, false, true], 2));
    assert_eq!(vec![1, 3], run_burst(&mut chip, [false, false, false, true], 2));
}

/// Priorities are resolved in S0, so a request that is made after HRQ is active can still be served first.
#[test]
fn priority_while_waiting_for_acknowledge() {
    let mut chip = I8257::default();
    (0..4).for_each(|channel| program(&mut chip, channel, 0, READ | 9));
    chip.write(MODE_SET, 0b1111);

    let cycle = run_cycle(&mut chip, |outputs| [false, outputs.hrq, false, true]);
    assert_eq!(Some(1), cycle.map(|cycle| cycle.channel));
}

/// "The channel which has just been serviced moves to the lowest priority assignment" (p. 5-74).
#[test]
fn rotating_priority() {
    let mut chip = I8257::default();
    (0..4).for_each(|channel| program(&mut chip, channel, 0, READ | 99));
    chip.write(MODE_SET, ROTATING_PRIORITY | 0b1111);

    assert_eq!(vec![0, 1, 2, 3, 0, 1], run_burst(&mut chip, [true; 4], 6));
    // The next cycle was already requested along with the others.
    assert_eq!(vec![2, 3, 0, 3, 0], run_burst(&mut chip, [true, false, false, true], 5));
    assert_eq!(vec![3, 1, 2, 1, 2], run_burst(&mut chip, [false, true, true, false], 5));
}

/// "All DMA operations began with Channel 0 initially assigned to the highest priority" (p. 5-74).
/// We assume that this applies whenever the rotation starts, although the statement could be read in other ways.
#[test_case(ROTATING_PRIORITY | 0b1111, 2; "rotating priority")]
#[test_case(0b1111, 0; "fixed priority")]
fn rotating_priority_after_mode_set(mode: u8, expected: usize) {
    let mut chip = I8257::default();
    (0..4).for_each(|channel| program(&mut chip, channel, 0, READ | 9));
    chip.write(MODE_SET, ROTATING_PRIORITY | 0b1111);
    run_single_cycle(&mut chip, 1);

    chip.write(MODE_SET, mode);
    chip.write(MODE_SET, ROTATING_PRIORITY | 0b1111);
    assert_eq!(vec![expected], run_burst(&mut chip, [true; 4], 1));
}

/// Validates each column of the rotating priority table (p. 5-74).
#[test_case(0, [1, 2, 3, 0])]
#[test_case(1, [2, 3, 0, 1])]
#[test_case(2, [3, 0, 1, 2])]
#[test_case(3, [0, 1, 2, 3])]
fn rotating_priority_assignments(served: usize, expected: [usize; 4]) {
    for lowest in 1..=4 {
        let mut chip = I8257::default();
        (0..4).for_each(|channel| program(&mut chip, channel, 0, READ | 9));
        chip.write(MODE_SET, ROTATING_PRIORITY | 0b1111);
        run_single_cycle(&mut chip, served);

        // Only request cycles for the channels of lowest priority.
        let mut drq = [false; 4];
        expected[4 - lowest..].iter().for_each(|channel| drq[*channel] = true);
        assert_eq!(vec![expected[4 - lowest]], run_burst(&mut chip, drq, 1));
    }
}

/// "No overhead is incurred by switching from one channel to another" (p. 5-77), which takes 4 clock cycles per byte.
#[test]
fn consecutive_cycle_duration() {
    let mut chip = I8257::default();
    (0..4).for_each(|channel| program(&mut chip, channel, 0, READ | 99));
    chip.write(MODE_SET, ROTATING_PRIORITY | 0b1111);
    run_cycle(&mut chip, |_| [true; 4]);

    let mut strobes = 0;
    for _ in 0..4 * 10 {
        chip.falling_edge([true; 4], true);
        strobes += usize::from(chip.outputs().iow);
        chip.rising_edge(true);
        assert!(chip.outputs().hrq);
    }
    assert_eq!(10, strobes);
}

/// Intel does not state what channels do when both bits of the cycle type are set, other than it being illegal.
/// This documents what this implementation does, rather than the actual chip.
#[test]
fn illegal_cycle_type() {
    let mut chip = I8257::default();
    program(&mut chip, 0, 0x1000, READ | WRITE);
    chip.write(MODE_SET, 0b0001);

    let mut commands = [false; 4];
    for _ in 0..8 {
        chip.falling_edge([true, false, false, false], chip.outputs().hrq);
        chip.rising_edge(true);
        let Outputs { memr, memw, ior, iow, .. } = *chip.outputs();
        commands = [commands[0] | memr, commands[1] | memw, commands[2] | ior, commands[3] | iow];
    }
    assert_eq!([true; 4], commands);
}
