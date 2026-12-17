//! Reproduces the DMA mode waveforms of Intel's data sheet, edge by edge (MCS-85 User's Manual, September 1978,
//! p. 5-84 and 5-85). NEC shows the same sequences in a single diagram (1981 Microcomputer Catalog, p. 621).
//! The edge that each signal refers to is taken from the A.C. characteristics tables, p. 5-82 and 5-83.

use hacchi::dma::{Outputs, I8257};

const MODE_SET: u8 = 8;

// Mode set register bits, in addition to the enable bits for each channel.
const EXTENDED_WRITE: u8 = 1 << 5;

// Cycle types, in the upper bits of the terminal count register.
const VERIFY: u16 = 0x0000;
const WRITE: u16 = 0x4000;
const READ: u16 = 0x8000;

/// Programs the address and terminal count registers of a channel.
fn program(chip: &mut I8257, channel: u8, address: u16, terminal_count: u16) {
    for (register, value) in [(2 * channel, address), (2 * channel + 1, terminal_count)] {
        let [lower, upper] = value.to_le_bytes();
        chip.write(register, lower);
        chip.write(register, upper);
    }
}

/// Runs the chip through a sequence drawn as in the data sheet, and validates every output after each clock edge.
///
/// Each state takes 2 columns: one after the falling edge that starts it, and one after the rising edge in its middle.
/// They show the level that signals settle on after that edge, where `#` means active and `.` inactive or floating.
/// This means that the chip samples the inputs of the previous column on each edge, since they are not settled before.
///
/// Bytes of the address are drawn as the position of that address in `addresses`, starting from 1.
/// Signals that are not drawn are inactive.
fn check_waveforms(mut chip: I8257, addresses: &[u16], waveforms: &str) {
    let mut lines = waveforms.lines().map(str::trim).filter(|line| !line.is_empty());
    let states: Vec<&str> = lines.next().unwrap().split_whitespace().collect();
    let signals: Vec<(&str, Vec<u8>)> = lines
        .map(|line| {
            let (name, levels) = line.split_once(' ').unwrap();
            let levels: Vec<u8> = levels.bytes().filter(|level| *level != b' ').collect();
            assert_eq!(
                2 * states.len(),
                levels.len(),
                "{name} is not drawn over the whole sequence"
            );
            (name, levels)
        })
        .collect();

    let drawn = |name: &str, column: usize| {
        signals.iter().find(|(drawn, _)| *drawn == name).map_or(b'.', |(_, levels)| levels[column])
    };
    let level = |name: &str, column: usize| drawn(name, column) == b'#';
    let address = |name: &str, column: usize| match drawn(name, column) {
        b'.' => None,
        position => Some(addresses[usize::from(position - b'1')]),
    };

    for (index, state) in states.iter().enumerate() {
        for column in [2 * index, 2 * index + 1] {
            let input = |name: &str| column > 0 && level(name, column - 1);
            if column % 2 == 0 {
                let drq = ["drq0", "drq1", "drq2", "drq3"].map(input);
                chip.falling_edge(drq, input("hlda"));
            } else {
                chip.rising_edge(input("ready"));
            }

            let expected = Outputs {
                hrq: level("hrq", column),
                aen: level("aen", column),
                adstb: level("adstb", column),
                dack: ["dack0", "dack1", "dack2", "dack3"].map(|name| level(name, column)),
                memr: level("memr", column),
                memw: level("memw", column),
                ior: level("ior", column),
                iow: level("iow", column),
                tc: level("tc", column),
                mark: level("mark", column),
                address: address("a0-a7", column).map(|address| address as u8),
                data: address("d0-d7", column).map(|address| (address >> 8) as u8),
            };
            let edge = if column % 2 == 0 { "falling" } else { "rising" };
            assert_eq!(expected, *chip.outputs(), "{edge} edge of {state} (state {})", index + 1);
        }
    }
}

/// Figure 12, "Consecutive Cycles and Burst Mode Sequence".
///
/// Channels 0 and 1 are served in turn, with both types of commands. TC and MARK are active in both DMA cycles, as they
/// are in the figure, since each of these blocks has a single byte.
#[test]
fn consecutive_cycles() {
    let mut chip = I8257::default();
    program(&mut chip, 0, 0x1234, READ);
    program(&mut chip, 1, 0xABCD, WRITE);
    chip.write(MODE_SET, 0b0011);

    check_waveforms(
        chip,
        &[0x1234, 0xABCD],
        "
               SI SI S0 S1 S2 S3 S4 S1 S2 S3 S4 SI SI SI
        drq0   .# ## ## .. .. .. .. .. .. .. .. .. .. ..
        drq1   .. .. .. .. .. .# ## ## ## #. .. .. .. ..
        hrq    .. .# ## ## ## ## ## ## ## ## #. .. .. ..
        hlda   .. .. .# ## ## ## ## ## ## ## ## ## .. ..
        aen    .. .. .. ## ## ## ## ## ## ## ## #. .. ..
        a0-a7  .. .. .. .1 11 11 11 12 22 22 22 2. .. ..
        d0-d7  .. .. .. .1 1. .. .. .2 2. .. .. .. .. ..
        adstb  .. .. .. .# #. .. .. .# #. .. .. .. .. ..
        dack0  .. .. .. .. ## ## ## .. .. .. .. .. .. ..
        dack1  .. .. .. .. .. .. .. .. ## ## ## .. .. ..
        memr   .. .. .. .. .# ## ## .. .. .. .. .. .. ..
        iow    .. .. .. .. .. .# #. .. .. .. .. .. .. ..
        ior    .. .. .. .. .. .. .. .. .# ## ## .. .. ..
        memw   .. .. .. .. .. .. .. .. .. .# #. .. .. ..
        ready  .. .. .. .. .. #. .. .. .. #. .. .. .. ..
        tc     .. .. .. .. .. .# #. .. .. .# #. .. .. ..
        mark   .. .. .. .. .. .# #. .. .. .# #. .. .. ..
        ",
    );
}

/// A request that is withdrawn right after it was sampled, which is before the bus is even requested. It results in a DMA
/// cycle regardless, since the chip waits for the bus in S0 from then on.
#[test]
fn withdrawn_request() {
    let mut chip = I8257::default();
    program(&mut chip, 0, 0x1234, READ);
    chip.write(MODE_SET, 0b0001);

    check_waveforms(
        chip,
        &[0x1234],
        "
               SI SI SI SI S0 S0 S1 S2 S3 S4 SI SI SI
        drq0   .. .. .# .. .. .. .. .. .. .. .. .. ..
        hrq    .. .. .. .# ## ## ## ## ## #. .. .. ..
        hlda   .. .. .. .. .. .# ## ## ## ## ## .. ..
        aen    .. .. .. .. .. .. ## ## ## ## #. .. ..
        a0-a7  .. .. .. .. .. .. .1 11 11 11 1. .. ..
        d0-d7  .. .. .. .. .. .. .1 1. .. .. .. .. ..
        adstb  .. .. .. .. .. .. .# #. .. .. .. .. ..
        dack0  .. .. .. .. .. .. .. ## ## ## .. .. ..
        memr   .. .. .. .. .. .. .. .# ## ## .. .. ..
        iow    .. .. .. .. .. .. .. .. .# #. .. .. ..
        ready  .. .. .. .. .. .. .. .. #. .. .. .. ..
        tc     .. .. .. .. .. .. .. .. .# #. .. .. ..
        mark   .. .. .. .. .. .. .. .. .# #. .. .. ..
        ",
    );
}

/// Figure 12, with the same channel requesting both DMA cycles, and write commands extended as in its dashed lines.
#[test]
fn burst_with_extended_write() {
    let mut chip = I8257::default();
    program(&mut chip, 0, 0x00FF, READ | 1);
    chip.write(MODE_SET, 0b0001 | EXTENDED_WRITE);

    check_waveforms(
        chip,
        &[0x00FF, 0x0100],
        "
               SI SI S0 S1 S2 S3 S4 S1 S2 S3 S4 SI SI SI
        drq0   .# ## ## ## ## ## ## ## ## #. .. .. .. ..
        hrq    .. .# ## ## ## ## ## ## ## ## #. .. .. ..
        hlda   .. .. .# ## ## ## ## ## ## ## ## ## .. ..
        aen    .. .. .. ## ## ## ## ## ## ## ## #. .. ..
        a0-a7  .. .. .. .1 11 11 11 12 22 22 22 2. .. ..
        d0-d7  .. .. .. .1 1. .. .. .2 2. .. .. .. .. ..
        adstb  .. .. .. .# #. .. .. .# #. .. .. .. .. ..
        dack0  .. .. .. .. ## ## ## .. ## ## ## .. .. ..
        memr   .. .. .. .. .# ## ## .. .# ## ## .. .. ..
        iow    .. .. .. .. .# ## #. .. .# ## #. .. .. ..
        ready  .. .. .. .. .. #. .. .. .. #. .. .. .. ..
        tc     .. .. .. .. .. .. .. .. .. .# #. .. .. ..
        mark   .. .. .. .. .. .. .. .. .. .# #. .. .. ..
        ",
    );
}

/// Figure 13, "Control Override Sequence", in which HLDA is withdrawn in the middle of a burst.
///
/// "If DRQ lines are still active the 8257 will raise the HRQ line in the third cycle and proceed normally" (p. 5-77).
/// The figure starts from the first S1, and HRQ and AEN are the only outputs shown there.
#[test]
fn control_override() {
    let mut chip = I8257::default();
    program(&mut chip, 0, 0x1234, WRITE | 2);
    chip.write(MODE_SET, 0b0001);

    check_waveforms(
        chip,
        &[0x1234, 0x1235],
        "
               SI SI S0 S1 S2 S3 S4 SI SI S0 S1 S2
        drq0   .# ## ## ## ## ## ## ## ## ## ## ##
        hrq    .. .# ## ## ## ## #. .. .# ## ## ##
        hlda   .. .. .# ## ## #. .. .. .. .# ## ##
        aen    .. .. .. ## ## ## ## #. .. .. ## ##
        a0-a7  .. .. .. .1 11 11 11 1. .. .. .2 22
        d0-d7  .. .. .. .1 1. .. .. .. .. .. .2 2.
        adstb  .. .. .. .# #. .. .. .. .. .. .# #.
        dack0  .. .. .. .. ## ## ## .. .. .. .. ##
        ior    .. .. .. .. .# ## ## .. .. .. .. .#
        memw   .. .. .. .. .. .# #. .. .. .. .. ..
        ready  ## ## ## ## ## ## ## ## ## ## ## ##
        ",
    );
}

/// Figure 14, "Not Ready Sequence", in which 2 wait states are inserted. The figure starts from S0.
#[test]
fn not_ready() {
    let mut chip = I8257::default();
    program(&mut chip, 0, 0x1234, READ);
    chip.write(MODE_SET, 0b0001);

    check_waveforms(
        chip,
        &[0x1234],
        "
               SI SI S0 S1 S2 S3 SW SW S4 SI SI SI
        drq0   .# ## ## ## ## #. .. .. .. .. .. ..
        hrq    .. .# ## ## ## ## ## ## #. .. .. ..
        hlda   .. .. .# ## ## ## ## ## ## ## .. ..
        aen    .. .. .. ## ## ## ## ## ## #. .. ..
        a0-a7  .. .. .. .1 11 11 11 11 11 1. .. ..
        d0-d7  .. .. .. .1 1. .. .. .. .. .. .. ..
        adstb  .. .. .. .# #. .. .. .. .. .. .. ..
        dack0  .. .. .. .. ## ## ## ## ## .. .. ..
        memr   .. .. .. .. .# ## ## ## ## .. .. ..
        iow    .. .. .. .. .. .# ## ## #. .. .. ..
        ready  ## ## ## ## ## .. .. ## .. .. .. ..
        tc     .. .. .. .. .. .# ## ## #. .. .. ..
        mark   .. .. .. .. .. .# ## ## #. .. .. ..
        ",
    );
}

/// Verify cycles are not shown in the figures, but take the same steps as others, "except that no memory or I/O
/// read/write control signals will be generated" (p. 5-70). They also ignore READY according to the state diagram
/// (p. 5-77).
#[test]
fn verify() {
    let mut chip = I8257::default();
    program(&mut chip, 0, 0x1234, VERIFY);
    chip.write(MODE_SET, 0b0001 | EXTENDED_WRITE);

    check_waveforms(
        chip,
        &[0x1234],
        "
               SI SI S0 S1 S2 S3 S4 SI SI SI
        drq0   .# ## ## ## ## #. .. .. .. ..
        hrq    .. .# ## ## ## ## #. .. .. ..
        hlda   .. .. .# ## ## ## ## ## .. ..
        aen    .. .. .. ## ## ## ## #. .. ..
        a0-a7  .. .. .. .1 11 11 11 1. .. ..
        d0-d7  .. .. .. .1 1. .. .. .. .. ..
        adstb  .. .. .. .# #. .. .. .. .. ..
        dack0  .. .. .. .. ## ## ## .. .. ..
        ready  .. .. .. .. .. .. .. .. .. ..
        tc     .. .. .. .. .. .# #. .. .. ..
        mark   .. .. .. .. .. .# #. .. .. ..
        ",
    );
}

/// A request only needs to be held until HLDA is active (T_QH is at least 0 ns, p. 5-82), however long that takes.
/// The chip waits for the CPU in S0 in the meantime.
#[test]
fn request_withdrawn_on_acknowledge() {
    let mut chip = I8257::default();
    program(&mut chip, 1, 0x1234, READ);
    chip.write(MODE_SET, 0b0010);

    check_waveforms(
        chip,
        &[0x1234],
        "
               SI SI SI S0 S0 S0 S1 S2 S3 S4 SI SI
        drq1   .. .# ## ## ## #. .. .. .. .. .. ..
        hrq    .. .. .# ## ## ## ## ## ## #. .. ..
        hlda   .. .. .. .. .. .# ## ## ## ## .. ..
        aen    .. .. .. .. .. .. ## ## ## ## #. ..
        a0-a7  .. .. .. .. .. .. .1 11 11 11 1. ..
        d0-d7  .. .. .. .. .. .. .1 1. .. .. .. ..
        adstb  .. .. .. .. .. .. .# #. .. .. .. ..
        dack1  .. .. .. .. .. .. .. ## ## ## .. ..
        memr   .. .. .. .. .. .. .. .# ## ## .. ..
        iow    .. .. .. .. .. .. .. .. .# #. .. ..
        ready  ## ## ## ## ## ## ## ## ## ## ## ##
        tc     .. .. .. .. .. .. .. .. .# #. .. ..
        mark   .. .. .. .. .. .. .. .. .# #. .. ..
        ",
    );
}
