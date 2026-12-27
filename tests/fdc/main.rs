#[path = "../common/track.rs"]
mod track;

use hacchi::disk::{Density, Disk, Drive, Id, Pulse, Sector, Track, TrackByte};
use hacchi::disk_unit::Separator;
use hacchi::fdc::{DriveSet, Upd765a};
use track::read_byte;

/// The frequency of the clock of the controller and of the drives.
const CLOCK: u64 = 4_000_000;

/// The bits of the main status register (1984 catalog, p. 6-4).
const RQM: u8 = 0x80;
const DIO: u8 = 0x40;
const EXM: u8 = 0x20;
const CB: u8 = 0x10;

/// Two drives, as on the PC-8031-2W, with a switch for their READY signals and a data separator. Units 2 and 3 are
/// empty.
struct TestDrives([Drive; 2], bool, Separator);

impl TestDrives {
    fn drive(&self, unit: u8) -> Option<&Drive> {
        self.0.get(usize::from(unit))
    }
}

impl DriveSet for TestDrives {
    fn is_ready(&self, unit: u8) -> bool {
        self.1 && self.drive(unit).is_some_and(Drive::is_ready)
    }
    fn index(&self, unit: u8) -> bool {
        self.drive(unit).is_some_and(Drive::index)
    }
    fn is_track_0(&self, unit: u8) -> bool {
        self.drive(unit).is_some_and(Drive::is_track_0)
    }
    fn is_write_protected(&self, unit: u8) -> bool {
        self.drive(unit).is_some_and(Drive::is_write_protected)
    }
    fn is_two_sided(&self, unit: u8) -> bool {
        self.drive(unit).is_some()
    }
    fn step(&mut self, unit: u8, is_inward: bool) {
        if let Some(drive) = self.0.get_mut(usize::from(unit)) {
            drive.step(is_inward);
        }
    }
    fn read(&mut self, unit: u8, head: u8, density: Density) -> Option<bool> {
        let pulses = self.drive(unit).map_or([false; 2], |drive| drive.pulses(head));
        self.2.follow(density, pulses)
    }
    fn write(&mut self, unit: u8, head: u8, density: Density, byte: TrackByte) {
        if let Some(drive) = self.0.get_mut(usize::from(unit)) {
            drive.write(head, density, byte);
        }
    }
}

/// Returns the data of a sector.
fn data(cylinder: u8, head: u8, r: u8) -> Vec<u8> {
    (0..256).map(|index| (index as u8).wrapping_mul(r) ^ cylinder ^ head << 7).collect()
}

/// Returns a disk of the PC-8031-2W: 40 cylinders, 2 sides, 16 sectors of 256 bytes.
fn disk() -> Disk {
    let mut disk = Disk::unformatted(84);
    for cylinder in 0..40u8 {
        for head in 0..2u8 {
            let sectors: Vec<Sector> = (1..=16)
                .map(|r| Sector {
                    id: Id { c: cylinder, h: head, r, n: 1 },
                    density: Density::Mfm,
                    is_deleted: r == 9,
                    has_id_error: false,
                    data: Some((data(cylinder, head, r), r == 13)),
                })
                .collect();
            disk.tracks[usize::from(cylinder) * 2 + usize::from(head)] =
                Some(Track::new(Density::Mfm, &sectors));
        }
    }
    disk
}

/// Returns a sector of the first track, all of whose bytes are its number.
fn sector(r: u8, n: u8) -> Sector {
    Sector {
        id: Id { c: 0, h: 0, r, n },
        density: Density::Mfm,
        is_deleted: false,
        has_id_error: false,
        data: Some((vec![r; 128 << n], false)),
    }
}

struct System {
    fdc: Upd765a,
    drives: TestDrives,
    /// The number of clock periods since the beginning of the test.
    clocks: u64,
}

impl System {
    /// Returns a controller with a disk in the first drive, whose motor is on, and the values of Specify of the
    /// PC-8031-2W: a step rate of 3, a head unload time of 10, a head load time of 12, without DMA.
    fn new() -> Self {
        let mut separator = Separator::default();
        separator.set_window(8);
        let mut drives = TestDrives([Drive::new(CLOCK, 2), Drive::new(CLOCK, 2)], true, separator);
        drives.0[0].insert(disk());
        drives.0[0].set_motor(true);
        let mut system = System { fdc: Upd765a::default(), drives, clocks: 0 };
        system.command(&[0x03, 0x3A, 0x19]);
        system
    }

    /// Returns a controller whose drive is ready, with the given sectors on the first track of its disk.
    fn with_track(sectors: &[Sector]) -> Self {
        let track = Track::new(sectors[0].density, sectors);
        Self::with_cells(&track.cells())
    }

    /// Returns the same with the given cells on the track.
    fn with_cells(cells: &[bool]) -> Self {
        let mut disk = Disk::unformatted(84);
        disk.tracks[0] = Some(Track::from_cells(cells));
        let mut system = Self::new();
        system.drives.0[0].insert(disk);
        system.ready();
        system
    }

    /// Returns the number of cells since the index hole. The first drive has turned from the beginning.
    fn position(&self) -> usize {
        self.clocks as usize % 800_000 / 8
    }

    fn tick(&mut self) {
        self.fdc.tick(&mut self.drives);
        for drive in &mut self.drives.0 {
            drive.tick();
        }
        self.clocks += 1;
    }

    /// Runs until the given condition holds, for at most the given number of seconds.
    fn run_until(&mut self, seconds: f64, mut condition: impl FnMut(&Self) -> bool) {
        let limit = self.clocks + (seconds * CLOCK as f64) as u64;
        while !condition(self) {
            assert!(self.clocks < limit, "timeout");
            self.tick();
        }
    }

    /// Writes the bytes of a command, each once the controller asks for it.
    fn command(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.run_until(0.01, |system| system.fdc.status() & (RQM | DIO) == RQM);
            self.fdc.write_data(byte);
            self.tick();
        }
    }

    /// Reads the bytes of a result, each once the controller has it.
    fn result(&mut self) -> Vec<u8> {
        let mut bytes = Vec::new();
        self.run_until(1.0, |system| system.fdc.status() & (RQM | DIO | EXM) == RQM | DIO);
        while self.fdc.status() & CB != 0 {
            self.run_until(0.01, |system| system.fdc.status() & (RQM | DIO) == RQM | DIO);
            bytes.push(self.fdc.read_data());
            self.tick();
        }
        bytes
    }

    /// Reads the bytes of an execution phase until it ends, and stops with TC after the given number of bytes.
    fn read_execution(&mut self, tc_after: Option<usize>) -> Vec<u8> {
        let mut bytes = Vec::new();
        // The execution phase begins once the head is loaded, unless the command is refused.
        self.run_until(1.0, |system| system.fdc.status() & (DIO | EXM) != 0);
        loop {
            self.run_until(1.0, |system| {
                let status = system.fdc.status();
                status & (RQM | DIO | EXM) == RQM | DIO | EXM || status & EXM == 0
            });
            if self.fdc.status() & EXM == 0 {
                return bytes;
            }
            bytes.push(self.fdc.read_data());
            if Some(bytes.len()) == tc_after {
                self.fdc.terminal_count();
            }
            self.tick();
        }
    }

    /// Writes bytes in an execution phase, each once the controller asks for it, then stops with TC.
    fn write_execution(&mut self, bytes: &[u8], with_tc: bool) {
        for &byte in bytes {
            self.run_until(1.0, |system| system.fdc.status() & (RQM | DIO | EXM) == RQM | EXM);
            self.fdc.write_data(byte);
            self.tick();
        }
        if with_tc {
            self.fdc.terminal_count();
        }
    }

    /// Runs a scan, for which the processor only gives the given byte, and returns its result.
    fn scan(&mut self, command: &[u8], byte: u8) -> Vec<u8> {
        self.command(command);
        self.run_until(1.0, |system| system.fdc.status() & EXM != 0);
        while self.fdc.status() & EXM != 0 {
            if self.fdc.status() & (RQM | DIO | EXM) == RQM | EXM {
                self.fdc.write_data(byte);
            }
            self.tick();
        }
        self.result()
    }

    /// Waits for an interrupt and returns the result of Sense Interrupt Status.
    fn sense_interrupt(&mut self) -> Vec<u8> {
        self.run_until(2.0, |system| system.fdc.int() && system.fdc.status() & CB == 0);
        self.command(&[0x08]);
        self.result()
    }

    /// Waits for the drive to be ready and reads the interrupt of the change.
    fn ready(&mut self) {
        assert_eq!(vec![0xC0, 0], self.sense_interrupt());
    }

    /// Returns the values that the main status register goes through until the next interrupt.
    fn states_until_interrupt(&mut self) -> Vec<u8> {
        let mut states = vec![self.fdc.status()];
        while !self.fdc.int() {
            self.tick();
            if states.last() != Some(&self.fdc.status()) {
                states.push(self.fdc.status());
            }
        }
        states
    }

    /// Returns the time in milliseconds from the last byte of a Read ID to its execution phase, and ends the command.
    fn head_load_time(&mut self) -> f64 {
        self.command(&[0x4A, 0x00]);
        let start = self.clocks;
        self.run_until(1.0, |system| system.fdc.status() & EXM != 0);
        let clocks = self.clocks - start;
        self.result();
        clocks as f64 / 4000.0
    }
}

/// A reset clears the cylinder numbers, and keeps the values of Specify and the ID register. The drives are polled a
/// cycle later (microcode).
#[test]
fn reset() {
    let mut system = System::new();
    system.ready();
    system.command(&[0x0F, 0x00, 5]);
    assert_eq!(vec![0x20, 5], system.sense_interrupt());
    system.fdc.reset();
    let start = system.clocks;
    system.run_until(0.01, |system| system.fdc.int());
    assert_eq!(8192, system.clocks - start);
    assert_eq!(vec![0xC0, 0], system.sense_interrupt());
    // The seek has left its cylinder in C, and the bit of its unit in R.
    system.drives.1 = false;
    system.command(&[0x4A, 0x00]);
    assert_eq!(vec![0x48, 0x00, 0x00, 5, 0, 1, 0], system.result());
    system.drives.1 = true;

    // A step rate of 3 takes 13 cycles per step.
    system.command(&[0x0F, 0x00, 1]);
    system.run_until(0.01, |system| system.drives.0[0].cylinder() == 6);
    let start = system.clocks;
    assert_eq!(vec![0x20, 1], system.sense_interrupt());
    assert!((13 * 8192..14 * 8192).contains(&(system.clocks - start)));
}

/// After a reset, a drive that is ready interrupts once, and Sense Drive Status reports its signals.
#[test]
fn drive_status() {
    let mut system = System::new();
    system.ready();
    system.command(&[0x04, 0x00]);
    // Ready, track 0 and two sides, as a PC-8801mkII reports them (PC-Techknow 8801mkII, p. 197).
    assert_eq!(vec![0x38], system.result());
    // Nothing else to report.
    system.command(&[0x08]);
    assert_eq!(vec![0x80], system.result());
}

/// Between commands, the unit select outputs poll the units in turn: 120 clock periods for each of the units 0 to 2,
/// and the rest of a cycle of 8192 for unit 3 (NEC, Application Note 10, fig. 12).
#[test]
fn polling() {
    let mut system = System::new();
    system.ready();
    // A cycle begins when unit 3 gives way to unit 0.
    system.run_until(0.01, |system| system.fdc.unit_select() == 3);
    system.run_until(0.01, |system| system.fdc.unit_select() == 0);
    let mut windows: Vec<(u8, u32)> = Vec::new();
    for _ in 0..8192 {
        let unit = system.fdc.unit_select();
        match windows.last_mut() {
            Some((last, clocks)) if *last == unit => *clocks += 1,
            _ => windows.push((unit, 1)),
        }
        system.tick();
    }
    assert_eq!(vec![(0, 120), (1, 120), (2, 120), (3, 7832)], windows);
}

/// The main status register goes through the states that roudoudou logged on a CPC after each byte of a command, with a
/// sample every 11 µs until the controller is ready (episodes 1 to 3).
#[test]
fn status_register() {
    fn log(system: &mut System, byte: u8) -> Vec<u8> {
        system.run_until(0.01, |system| system.fdc.status() & RQM != 0);
        system.fdc.write_data(byte);
        let mut samples = Vec::new();
        loop {
            (0..44).for_each(|_| system.tick());
            samples.push(system.fdc.status());
            if system.fdc.status() & RQM != 0 {
                return samples;
            }
        }
    }

    let mut system = System::new();
    system.ready();
    // Specify.
    assert_eq!(vec![0x10, 0x90], log(&mut system, 0x03));
    assert_eq!(vec![0x90], log(&mut system, 0x3A));
    assert_eq!(vec![0x80], log(&mut system, 0x19));
    // Sense Drive Status.
    assert_eq!(vec![0x10, 0x10, 0x10, 0x90], log(&mut system, 0x04));
    assert_eq!(vec![0x10, 0x10, 0x10, 0x10, 0x50, 0xD0], log(&mut system, 0x00));
    system.result();
    // Recalibrate, which still shows CB at the end. The bit of the drive only follows after 20 µs (microcode), so that
    // the last value is 90 in the log. This is left out.
    assert_eq!(vec![0x10, 0x10, 0x10, 0x90], log(&mut system, 0x07));
    assert_eq!(vec![0x10, 0x10, 0x91], log(&mut system, 0x00));
    system.run_until(0.0001, |system| system.fdc.status() == 0x81);
    assert_eq!(vec![0x20, 0], system.sense_interrupt());

    // Sense Interrupt Status and an invalid command, during a seek.
    system.command(&[0x0F, 0x00, 1]);
    assert_eq!(vec![0x11, 0x11, 0x11, 0x11, 0x11, 0x51, 0xD1], log(&mut system, 0x08));
    system.result();
    assert_eq!([&[0x11; 10][..], &[0x51, 0xD1]].concat(), log(&mut system, 0x00));
    system.result();
    // The controller takes the first byte of a command after the polling, which began 74 clock periods earlier here.
    system.run_until(0.01, |system| system.fdc.unit_select() == 3);
    system.run_until(0.01, |system| system.fdc.unit_select() == 0);
    (0..74).for_each(|_| system.tick());
    let polling = [&[0x01; 6][..], &[0x11; 5], &[0x51, 0xD1]].concat();
    assert_eq!(polling, log(&mut system, 0x08));
    system.result();
    // The bit of the drive falls once the processor reads the status register 0 of the end of the seek.
    system.run_until(0.1, |system| system.fdc.int() && system.fdc.unit_select() == 3);
    assert_eq!(vec![0x11, 0x11, 0x11, 0x11, 0x11, 0x51, 0xD1], log(&mut system, 0x08));
    assert_eq!(0x20, system.fdc.read_data());
    (0..44).for_each(|_| system.tick());
    assert_eq!(0xD0, system.fdc.status());
    system.result();

    // Read ID, first while the head loads, then with a loaded head, which takes 90 to 100 µs.
    for is_loaded in [false, true] {
        assert_eq!([&[0x10; 9][..], &[0x90]].concat(), log(&mut system, 0x4A));
        system.fdc.write_data(0x00);
        let start = system.clocks;
        system.run_until(0.1, |system| system.fdc.status() & EXM != 0);
        assert_eq!(is_loaded, (360..400).contains(&(system.clocks - start)));
        assert_eq!([0x30, 0x70, 0x10, 0x50, 0xD0], *system.states_until_interrupt());
        system.result();
    }
}

/// The controller does not count cycles while it receives a command, so that the first step pulse of a seek whose bytes
/// take long to write comes late, but not the second one (1984, p. 6-12).
#[test]
fn slow_seek_command() {
    let mut system = System::new();
    system.ready();
    system.run_until(0.01, |system| system.fdc.unit_select() == 0);
    // A cycle and a half goes by between the bytes, so that a cycle is due when the command starts.
    system.command(&[0x0F, 0x00]);
    (0..12288).for_each(|_| system.tick());
    system.command(&[2]);
    let mut step = |cylinder| {
        let start = system.clocks;
        system.run_until(0.1, |system| system.drives.0[0].cylinder() == cylinder);
        (system.clocks - start) as f64 / 8192.0
    };
    // The seek begins 44 µs after RQM.
    assert!(step(1) < 0.03);
    let interval = step(2);
    assert!((12.4..12.5).contains(&interval), "{interval} cycles");
}

/// A head load time of 4 ms takes 2 to 4 ms after a command, and a head unload time of 32 ms takes 28.7 to 30.7 ms
/// after its result, depending on when a cycle of the timer begins (roudoudou, episode 3).
#[test]
fn head_load_and_unload_times() {
    let mut system = System::new();
    system.ready();
    system.command(&[0x03, 0x31, 0x03]);
    let milliseconds = |system: &System, start| (system.clocks - start) as f64 / 4000.0;
    let (mut load_times, mut unload_times) = (Vec::new(), Vec::new());
    // The commands are spread over a cycle, and so are their ends, at the second index pulse.
    for clock in (0..8192).step_by(256) {
        system.run_until(0.01, |system| system.clocks % 8192 == clock);
        system.command(&[0x46, 0x00, 0, 0, 17, 1, 17, 0x20, 0xFF]);
        let start = system.clocks;
        system.run_until(0.01, |system| system.fdc.status() & EXM != 0);
        load_times.push(milliseconds(&system, start));
        // A cycle has begun during the command, which counts at the beginning of the result.
        system.result();
        let start = system.clocks;
        system.run_until(0.1, |system| !system.fdc.head_load());
        unload_times.push(milliseconds(&system, start));
    }
    // A head load time of 0 stands for 128 units of 4 ms (microcode).
    system.command(&[0x03, 0x31, 0x01]);
    assert!((522.0..525.0).contains(&system.head_load_time()));
    for (times, shortest, longest) in [(load_times, 1.98, 4.1), (unload_times, 28.6, 30.8)] {
        assert!(times.iter().all(|time| (shortest..longest).contains(time)), "{times:?}");
        assert!(times.iter().any(|&time| time < shortest + 0.3), "{times:?}");
        assert!(times.iter().any(|&time| time > longest - 0.3), "{times:?}");
    }
}

/// The head is still loaded for the next command, unless a seek, a command with another unit in its second byte or an
/// invalid one comes before it (microcode).
#[test]
fn loaded_head() {
    let mut system = System::new();
    system.drives.0[1].insert(disk());
    system.drives.0[1].set_motor(true);
    system.ready();
    // The head load time is 24 cycles of 2 ms, of which one can have begun before the command.
    let is_loading = |milliseconds: f64| milliseconds > 44.0;
    for (commands, is_unloaded) in [
        (&[][..], false),
        (&[0x08], false),
        (&[0x03, 0x3A, 0x19], false),
        (&[0x04, 0x00], false),
        (&[0x0F, 0x00, 0], false),
        (&[0x04, 0x01], true),
        (&[0x4A, 0x01], true),
        (&[0x00], true),
        (&[0x07, 0x00], true),
    ] {
        system.head_load_time();
        assert!(!is_loading(system.head_load_time()));
        system.command(commands);
        // The commands without a result end with RQM alone.
        system
            .run_until(1.0, |system| matches!(system.fdc.status() & (RQM | DIO | CB), 0x80 | 0xD0));
        if system.fdc.status() & CB != 0 {
            system.result();
        }
        assert_eq!(is_unloaded, is_loading(system.head_load_time()), "{commands:02X?}");
    }
}

/// A command on a drive that is not ready unloads the head, even a seek without steps, and the polling goes on at once
/// (microcode).
#[test]
fn head_unload_without_ready() {
    for command in [&[0x4A, 0x00][..], &[0x0F, 0x00, 0]] {
        let mut system = System::new();
        system.ready();
        system.head_load_time();
        assert!(system.fdc.head_load());
        system.drives.1 = false;
        system.command(command);
        system.run_until(0.001, |system| !system.fdc.head_load());
        if command[0] == 0x4A {
            system.result();
        }
        system.run_until(0.005, |system| system.fdc.unit_select() == 3);
    }
}

/// The head unload time also runs while the result of a command waits for the processor. If it is over before, the
/// controller counts 256 more cycles until it polls the drives again (microcode).
#[test]
fn head_unload_during_result() {
    let mut system = System::new();
    system.ready();
    // A head unload time of 16 cycles.
    system.command(&[0x03, 0x31, 0x03, 0x4A, 0x00]);
    system.run_until(1.0, |system| system.fdc.int());
    (0..14 * 8192).for_each(|_| system.tick());
    assert!(system.fdc.head_load());
    (0..2 * 8192).for_each(|_| system.tick());
    assert!(!system.fdc.head_load());
    assert_eq!(7, system.result().len());
    system.drives.0[0].set_motor(false);
    let start = system.clocks;
    assert_eq!(vec![0xC8, 0], system.sense_interrupt());
    assert!((253 * 8192..257 * 8192).contains(&(system.clocks - start)));
}

/// With a head unload time of 0, the head stays loaded for 256 cycles if a cycle has begun during the command.
/// Otherwise the controller polls the drives at once, and the next command waits for the head load time although the
/// head stays loaded, as another unit is selected (microcode).
#[test]
fn head_unload_time_of_zero() {
    let mut system = System::new();
    system.ready();
    system.command(&[0x03, 0x30, 0x03]);
    // The first sector takes 4 cycles.
    system.command(&[0x46, 0x00, 0, 0, 1, 1, 1, 0x20, 0xFF]);
    system.read_execution(None);
    let start = system.clocks;
    system.run_until(0.001, |system| system.fdc.int());
    (0..8).for_each(|_| system.tick());
    system.result();
    system.run_until(1.0, |system| !system.fdc.head_load());
    assert!((254 * 8192..256 * 8192).contains(&(system.clocks - start)));

    assert!(system.head_load_time() > 1.9);
    let start = system.clocks;
    system.drives.0[0].set_motor(false);
    assert_eq!(vec![0xC8, 0], system.sense_interrupt());
    assert!(system.clocks - start < 2 * 8192);
    assert!(system.fdc.head_load());
    system.drives.0[0].set_motor(true);
    system.ready();
    assert!(system.head_load_time() > 1.9);
}

/// A drive that stops being ready while the controller waits for a byte of a command, or for the processor to read its
/// result, is not reported afterwards (Kevin Thacker, `fdc_gen`, rc_command and rc_result).
#[test]
fn ready_change_during_command() {
    let mut system = System::new();
    system.ready();
    // The head would unload after 32 ms.
    system.command(&[0x03, 0x31, 0x03, 0x4A, 0x00]);
    system.run_until(1.0, |system| system.fdc.int());
    assert_eq!(0x00, system.fdc.read_data());
    system.drives.0[0].set_motor(false);
    (0..CLOCK / 10).for_each(|_| system.tick());
    assert_eq!(6, system.result().len());
    system.command(&[0x08]);
    assert_eq!(vec![0x80], system.result());

    let mut system = System::new();
    system.ready();
    system.command(&[0x46]);
    system.drives.0[0].set_motor(false);
    (0..CLOCK / 10).for_each(|_| system.tick());
    system.command(&[0x00, 0, 0, 1, 1, 1, 0x20, 0xFF]);
    assert_eq!(vec![0x48, 0x00, 0x00, 0, 0, 1, 1], system.result());
    system.command(&[0x08]);
    assert_eq!(vec![0x80], system.result());
}

/// The effects that roudoudou found of the reads and writes of the data register that go against DIO (episode 1).
#[test]
fn data_register() {
    let mut system = System::new();
    system.ready();
    // A read while the controller waits for a byte gives it the last value of the register. The cylinder of this seek
    // is also the command Sense Interrupt Status.
    system.command(&[0x0F, 0x00, 0x08]);
    system.run_until(1.0, |system| system.fdc.int());
    assert_eq!(0x08, system.fdc.read_data());
    assert_eq!(vec![0x20, 0x08], system.result());

    // A write while the controller holds a byte of a result only drops this byte.
    system.command(&[0x08]);
    system.run_until(0.01, |system| system.fdc.status() & (RQM | DIO) == RQM | DIO);
    system.fdc.write_data(0x03);
    system.run_until(0.01, |system| system.fdc.status() == RQM);
    assert_eq!(0x80, system.fdc.read_data());
    assert_eq!(vec![0x80], system.result());
}

#[test]
fn invalid_command() {
    let mut system = System::new();
    system.ready();
    system.run_until(0.01, |system| system.fdc.unit_select() == 3);
    // The last ones are Specify, Sense Drive Status, Recalibrate, Sense Interrupt Status and Seek with an option bit of
    // the commands that read or write.
    for command in [0x1F, 0x23, 0x44, 0x87, 0x28, 0x4F] {
        system.command(&[command]);
        assert_eq!(vec![0x80], system.result(), "{command:02X}");
    }
    // The lower 5 bits of the last code, 0F, delay the next polling by as many cycles (microcode).
    let start = system.clocks;
    system.run_until(0.1, |system| system.fdc.unit_select() == 0);
    assert!((14 * 8192..17 * 8192).contains(&(system.clocks - start)));
}

/// A seek of 10 cylinders with a step rate of 3 takes 13 cycles of the timer per step, of 2.048 ms at 4 MHz. The first
/// step comes in the next cycle, and the seek ends a step period after the last one.
#[test]
fn seek() {
    let mut system = System::new();
    system.ready();
    let start = system.clocks;
    system.command(&[0x0F, 0x00, 10]);
    system.run_until(0.01, |system| system.fdc.status() & CB == 0);
    // The drive is busy until its interrupt is read.
    assert_eq!(0x01, system.fdc.status() & 0x0F);
    assert_eq!(vec![0x20, 10], system.sense_interrupt());
    assert_eq!(10, system.drives.0[0].cylinder());
    let milliseconds = (system.clocks - start) as f64 / 4000.0;
    let step = 13.0 * 2.048;
    assert!((10.0 * step..10.0 * step + 2.2).contains(&milliseconds), "{milliseconds} ms");

    system.command(&[0x07, 0x00]);
    assert_eq!(vec![0x20, 0], system.sense_interrupt());
    assert_eq!(0, system.drives.0[0].cylinder());
}

/// Sense Interrupt Status reports the drives one at a time. INT comes back after it if the end of a seek is left, in
/// the next polling (microcode), but not for a change of READY (トランジスタ技術 SPECIAL No.11, 1988, p. 54).
#[test]
fn pending_interrupts() {
    let mut system = System::new();
    system.drives.0[1].insert(disk());
    system.drives.0[1].set_motor(true);
    system.ready();
    assert!(!system.fdc.int());
    system.command(&[0x08]);
    assert_eq!(vec![0xC1, 0], system.result());

    // Both seeks end in the same polling.
    system.command(&[0x0F, 0x00, 5, 0x0F, 0x01, 5]);
    assert_eq!(vec![0x20, 5], system.sense_interrupt());
    assert!(!system.fdc.int());
    // A polling comes every 8192 clock periods.
    system.run_until(0.0025, |system| system.fdc.int());
    assert_eq!(vec![0x21, 5], system.sense_interrupt());
    (0..2 * 8192).for_each(|_| {
        system.tick();
        assert!(!system.fdc.int());
    });
}

/// The end of a seek is still reported if READY falls after it, and the change of READY afterwards (Kevin Thacker,
/// `fdc_seek`, seek_rc_after).
#[test]
fn ready_lost_after_seek() {
    let mut system = System::new();
    system.ready();
    system.command(&[0x0F, 0x00, 5]);
    system.run_until(1.0, |system| system.fdc.int());
    system.drives.0[0].set_motor(false);
    (0..2 * 8192).for_each(|_| system.tick());
    assert_eq!(vec![0x20, 5], system.sense_interrupt());
    assert_eq!(vec![0xC8, 5], system.sense_interrupt());
}

/// A command that reads or writes clears a pending interrupt of its drive (Kevin Thacker, `fdc_gen`, ready_change).
/// That of a seek comes back later, since the bit of the drive in the main status register is still set (microcode).
#[test]
fn interrupt_before_read() {
    let mut system = System::new();
    system.run_until(1.0, |system| system.fdc.int());
    system.command(&[0x4A, 0x00]);
    assert_eq!(0x00, system.result()[0]);
    system.command(&[0x08]);
    assert_eq!(vec![0x80], system.result());

    system.command(&[0x0F, 0x00, 1]);
    system.run_until(1.0, |system| system.fdc.int());
    system.command(&[0x4A, 0x00]);
    assert_eq!(0x00, system.result()[0]);
    system.command(&[0x08]);
    assert_eq!(vec![0x80], system.result());
    assert_eq!(0x01, system.fdc.status() & 0x0F);
    assert_eq!(vec![0x20, 1], system.sense_interrupt());
}

/// A seek of 20 cylinders lasts as long at each step rate as Kevin Thacker measured on a CPC, in interrupts that come
/// every 3.328 ms (`fdc_seek`, specify_srt), to one interrupt and to the cycle of 2.048 ms in which the first step
/// comes.
#[test]
fn step_rates() {
    #[rustfmt::skip]
    let interrupts = [
        0xC5, 0xB8, 0xAC, 0xA0, 0x94, 0x87, 0x7B, 0x6E, 0x62, 0x56, 0x4A, 0x3E, 0x31, 0x25, 0x18, 0x0C,
    ];
    for (step_rate, interrupts) in (0..).zip(interrupts) {
        let mut system = System::new();
        system.ready();
        system.command(&[0x03, step_rate << 4 | 0x0A, 0x19]);
        let start = system.clocks;
        system.command(&[0x0F, 0x00, 20]);
        assert_eq!(vec![0x20, 20], system.sense_interrupt());
        let milliseconds = (system.clocks - start) as f64 / 4000.0;
        let difference = milliseconds - f64::from(interrupts) * 3.328;
        assert!(
            difference.abs() < 3.328 + 2.048,
            "{milliseconds} ms with a step rate of {step_rate:X}"
        );
    }
}

/// Recalibrate ends in the next cycle at track 0. If the drive does not reach it, the command gives up after 77 step
/// pulses, with Equipment Check (NEC, 1984, p. 6-12).
#[test]
fn recalibrate() {
    let mut system = System::new();
    system.ready();
    // A step rate of F.
    system.command(&[0x03, 0xFA, 0x19]);
    let start = system.clocks;
    system.command(&[0x07, 0x00]);
    assert_eq!(vec![0x20, 0], system.sense_interrupt());
    assert!(system.clocks - start < 2 * 8192);

    // The head is put back on cylinder 2 after each pulse.
    system.command(&[0x0F, 0x00, 2]);
    assert_eq!(vec![0x20, 2], system.sense_interrupt());
    system.command(&[0x07, 0x00]);
    let mut pulses = 0;
    while !system.fdc.int() {
        system.tick();
        if system.drives.0[0].cylinder() == 1 {
            system.drives.0[0].step(true);
            pulses += 1;
        }
    }
    assert_eq!(77, pulses);
    assert_eq!(vec![0x70, 0], system.sense_interrupt());
    // The count of the pulses, which unit 0 has in C, went on from 0 to FF (microcode).
    system.drives.1 = false;
    system.command(&[0x4A, 0x00]);
    assert_eq!(vec![0x48, 0x00, 0x00, 0xFF, 0, 1, 0], system.result());
}

/// A drive that is not ready ends its seek at once, and one that stops being ready does so at the next step, with
/// Equipment Check for Recalibrate (Kevin Thacker, `fdc_seek`, seek_nr, seek_rc and recal_rc).
#[test]
fn seek_not_ready() {
    let mut system = System::new();
    system.ready();
    system.command(&[0x0F, 0x01, 10]);
    assert_eq!(vec![0x69, 0], system.sense_interrupt());

    system.command(&[0x0F, 0x00, 39]);
    system.run_until(0.1, |system| system.drives.0[0].cylinder() == 2);
    system.drives.0[0].set_motor(false);
    assert_eq!(vec![0x68, 2], system.sense_interrupt());

    // The change of READY is only reported once the drive is ready again.
    system.drives.0[0].set_motor(true);
    assert_eq!(vec![0xC0, 2], system.sense_interrupt());
    system.command(&[0x07, 0x00]);
    system.run_until(0.1, |system| system.drives.0[0].cylinder() == 1);
    system.drives.0[0].set_motor(false);
    assert_eq!(vec![0x78, 0], system.sense_interrupt());

    // If a command clears the interrupt, the seek goes on once the drive is ready, but still ends with NR (microcode).
    let mut system = System::new();
    system.ready();
    system.drives.1 = false;
    system.command(&[0x0F, 0x00, 5, 0x46, 0x00, 5, 0, 1, 1, 1, 0x20, 0xFF]);
    assert_eq!([0x48, 0x00, 0x00], system.result()[..3]);
    system.drives.1 = true;
    assert_eq!(vec![0x68, 5], system.sense_interrupt());
    assert_eq!(5, system.drives.0[0].cylinder());
}

/// A drive that stops being ready ends a command with NR while the controller looks for a sector, but not within the
/// last one (Kevin Thacker, `fdc_read`, d_rc, d_1st_rc and d_data_rc; `fdc_write`, d_rc), nor while a format waits for
/// the index hole after its sectors (microcode).
#[test]
fn ready_lost_during_command() {
    for (command, count, result) in [
        (&[0x46, 0x00, 0, 0, 1, 1, 9, 0x20, 0xFF][..], 0, [0x48, 0x00, 0x00, 0, 0, 1, 1]),
        (&[0x46, 0x00, 0, 0, 1, 1, 9, 0x20, 0xFF], 512, [0x48, 0x00, 0x00, 0, 0, 3, 1]),
        (&[0x46, 0x00, 0, 0, 1, 1, 2, 0x20, 0xFF], 512, [0x40, 0x80, 0x00, 0, 0, 2, 1]),
        (&[0x45, 0x00, 0, 0, 1, 1, 9, 0x20, 0xFF], 512, [0x48, 0x00, 0x00, 0, 0, 3, 1]),
        (&[0x4A, 0x00], 0, [0x48, 0x00, 0x00, 0, 0, 0, 0]),
        (&[0x4D, 0x00, 1, 2, 0x33, 0xE5], 8, [0x00, 0x00, 0x00, 0, 2, 2, 1]),
    ] {
        let mut system = System::new();
        system.ready();
        system.command(command);
        system.run_until(1.0, |system| system.fdc.status() & EXM != 0);
        // A format takes the IDs of its two sectors.
        for byte in [0, 0, 1, 1, 0, 0, 2, 1].into_iter().cycle().take(count) {
            system.run_until(1.0, |system| system.fdc.status() & (RQM | EXM) == RQM | EXM);
            if system.fdc.status() & DIO != 0 {
                system.fdc.read_data();
            } else {
                system.fdc.write_data(byte);
            }
            system.tick();
        }
        system.drives.1 = false;
        assert_eq!(result, *system.result(), "{command:02X?}");
        // The polling only reports the change if the command did not.
        system.run_until(1.0, |system| system.fdc.unit_select() == 3);
        system.command(&[0x08]);
        let is_reported = result[0] & 0x08 != 0;
        assert_eq!(if is_reported { vec![0x80] } else { vec![0xC8, 0] }, system.result());
    }
}

/// While it waits for the index hole or reads an ID field, the controller does not look at READY (microcode).
#[test]
fn ready_not_sampled() {
    let mut system = System::with_track(&[sector(1, 1)]);
    system.command(&[0x42, 0x00, 0, 0, 1, 1, 1, 0x20, 0xFF]);
    system.run_until(1.0, |system| system.fdc.status() & EXM != 0);
    system.drives.1 = false;
    (0..1000).for_each(|_| system.tick());
    system.drives.1 = true;
    assert_eq!([1; 256], *system.read_execution(None));
    system.result();

    system.command(&[0x4A, 0x00]);
    // The ID field ends after 168 bytes.
    system.run_until(1.0, |system| system.position() == 165 * 16);
    system.drives.1 = false;
    assert_eq!(vec![0x00, 0x00, 0x00, 0, 0, 1, 1], system.result());
}

/// Read Data without TC ends after the last sector with EN, and the ID register stays on it.
#[test]
fn read_data() {
    let mut system = System::new();
    system.ready();
    system.command(&[0x46, 0x00, 0, 0, 2, 1, 3, 0x20, 0xFF]);
    let bytes = system.read_execution(None);
    assert_eq!([data(0, 0, 2), data(0, 0, 3)].concat(), bytes);
    assert_eq!(vec![0x40, 0x80, 0x00, 0, 0, 3, 1], system.result());
}

/// With TC, the ID register points to the next sector.
#[test]
fn read_data_with_tc() {
    let mut system = System::new();
    system.ready();
    system.command(&[0x46, 0x00, 0, 0, 2, 1, 16, 0x20, 0xFF]);
    let bytes = system.read_execution(Some(512));
    assert_eq!([data(0, 0, 2), data(0, 0, 3)].concat(), bytes);
    assert_eq!(vec![0x00, 0x00, 0x00, 0, 0, 4, 1], system.result());

    // At the end of the track, the next cylinder.
    system.command(&[0x46, 0x00, 0, 0, 16, 1, 16, 0x20, 0xFF]);
    system.read_execution(Some(256));
    assert_eq!(vec![0x00, 0x00, 0x00, 1, 0, 1, 1], system.result());
}

/// The controller gives a byte once it has passed under the head, and TC still counts until it checks the sector, a
/// byte after the CRC (microcode).
#[test]
fn read_times() {
    let mut system = System::new();
    system.ready();
    // TC comes 8 clock periods before the check, and as many after it, when it ends the command with the second sector.
    for (delay, result) in [
        (3 * 128 - 8, [0x00, 0x00, 0x00, 0, 0, 2, 1]),
        (3 * 128 + 8, [0x00, 0x00, 0x00, 1, 0, 1, 1]),
    ] {
        system.command(&[0x46, 0x00, 0, 0, 1, 1, 2, 0x20, 0xFF]);
        // The data of the first sector follows 206 bytes.
        for end in 206 + 1..=206 + 256 {
            system.run_until(1.0, |system| system.fdc.status() & (RQM | EXM) == RQM | EXM);
            assert_eq!(end * 16, system.position());
            system.fdc.read_data();
            system.tick();
        }
        (0..delay).for_each(|_| system.tick());
        system.fdc.terminal_count();
        assert_eq!(result, *system.result());
    }

    // A scan asks for its first byte once it has checked the ID field, which ends after 168 bytes.
    system.command(&[0x51, 0x00, 0, 0, 1, 1, 1, 0x20, 1]);
    system.run_until(1.0, |system| system.fdc.status() & (RQM | EXM) == RQM | EXM);
    assert_eq!((168 + 1) * 16, system.position());
}

/// A write asks for each byte 4 instructions of the microprogram after the beginning of the one two places before it,
/// or 7 for the first of each further 128 bytes. A data field begins 9 cells later than after a format (microcode).
#[test]
fn write_times() {
    let mut system = System::new();
    system.ready();
    let assert_request = |system: &mut System, byte: usize, cells| {
        system.run_until(1.0, |system| system.fdc.status() & (RQM | EXM) == RQM | EXM);
        assert_eq!((byte - 2) * 16 + cells, system.position());
        system.fdc.write_data(0);
        system.tick();
    };
    // The data of the first sector follows 206 bytes, and its ID 162 bytes.
    system.command(&[0x45, 0x00, 0, 0, 1, 1, 1, 0x20, 0xFF]);
    for index in 0..256 {
        assert_request(&mut system, 206 + index, 9 + if index == 128 { 7 } else { 4 });
    }
    system.result();
    system.command(&[0x4D, 0x00, 1, 1, 0x33, 0xE5]);
    for index in 0..4 {
        assert_request(&mut system, 162 + index, 4);
    }
}

/// The interrupt at the end of a read comes about 90 µs after the CRC in MFM (Kevin Thacker, `fdc_time`,
/// rd_after_sector_timing; okuyam2y, pull request 228), of which the controller waits for two bytes. These take 64 µs
/// longer in FM (microcode).
#[test]
fn result_times() {
    for (density, command, time) in [(Density::Mfm, 0x46, 90), (Density::Fm, 0x06, 154)] {
        let mut system = System::with_track(&[Sector { density, ..sector(1, 1) }]);
        system.command(&[command, 0x00, 0, 0, 1, 1, 1, 0x20, 0xFF]);
        for _ in 0..256 {
            system.run_until(1.0, |system| system.fdc.status() & (RQM | EXM) == RQM | EXM);
            system.fdc.read_data();
        }
        // The last byte is followed by the two of the CRC.
        let start = system.clocks + 2 * 8 * density.byte_cells() as u64;
        system.run_until(0.001, |system| system.fdc.int());
        assert_eq!(time, (system.clocks - start) / 4, "{density:?}");
    }
}

/// With MT, the read goes on with the other side.
#[test]
fn read_multitrack() {
    let mut system = System::new();
    system.ready();
    system.command(&[0xC6, 0x00, 0, 0, 16, 1, 16, 0x20, 0xFF]);
    let bytes = system.read_execution(Some(512));
    assert_eq!([data(0, 0, 16), data(0, 1, 1)].concat(), bytes);
    assert_eq!(vec![0x04, 0x00, 0x00, 0, 1, 2, 1], system.result());
}

/// The side that MT goes on with depends on H, not on the head. A track read has MT too, and a scan that came to an
/// even EOT begins side 1 with STP (microcode).
#[test]
fn multitrack_sides() {
    let mut system =
        System::with_track(&[Sector { id: Id { c: 0, h: 1, r: 1, n: 1 }, ..sector(1, 1) }]);
    system.command(&[0xC6, 0x00, 0, 1, 1, 1, 1, 0x20, 0xFF]);
    assert_eq!([1; 256], *system.read_execution(None));
    assert_eq!(vec![0x40, 0x80, 0x00, 0, 1, 1, 1], system.result());
    system.command(&[0xC6, 0x00, 0, 1, 1, 1, 1, 0x20, 0xFF]);
    system.read_execution(Some(256));
    assert_eq!(vec![0x00, 0x00, 0x00, 1, 0, 1, 1], system.result());

    let mut system = System::new();
    system.ready();
    system.command(&[0xC2, 0x00, 0, 0, 1, 1, 1, 0x20, 0xFF]);
    // A track read does not wait for the index hole again, and so goes on with the second sector of side 1.
    assert_eq!([data(0, 0, 1), data(0, 1, 2)].concat(), system.read_execution(None));
    assert_eq!(vec![0x44, 0x84, 0x00, 0, 1, 1, 1], system.result());

    for eot in [3, 4] {
        let command = [0xD1, 0x00, 0, 0, eot - 2, 1, eot, 0x20, 2];
        assert_eq!(vec![0x04, 0x00, 0x04, 0, 1, eot, 1], system.scan(&command, 1));
    }
}

/// A sector that is not on the track ends the command after the second index pulse.
#[test]
fn sector_not_found() {
    let mut system = System::new();
    system.ready();
    let start = system.clocks;
    system.command(&[0x46, 0x00, 0, 0, 17, 1, 17, 0x20, 0xFF]);
    assert_eq!(vec![0x40, 0x04, 0x00, 0, 0, 17, 1], system.result());
    let milliseconds = (system.clocks - start) as f64 / 4000.0;
    assert!(milliseconds > 200.0 && milliseconds < 450.0, "{milliseconds} ms");
}

/// The sectors of another cylinder than the one that is looked for set WC, or BC if they give cylinder FF (Kevin
/// Thacker, `fdc_write`, d_wc and d_bc), whatever their numbers are (1982 catalog, p. 476).
#[test]
fn wrong_cylinder() {
    for (cylinder, st2) in [(0, 0x00), (3, 0x10), (0xFF, 0x02)] {
        let mut sector = sector(1, 1);
        sector.id.c = cylinder;
        let mut system = System::with_track(&[sector]);
        for r in [1, 2] {
            // The head does not match either.
            system.command(&[0x46, 0x00, 0, 1, r, 1, r, 0x20, 0xFF]);
            assert_eq!(vec![0x40, 0x04, st2, 0, 1, r, 1], system.result());
        }
    }
}

/// Read A Track reads the sectors in the order in which they come after the index hole, and counts them in R from 1,
/// over several turns if EOT asks for it. ND is set unless their numbers are the same (Kevin Thacker, `fdctest3`,
/// read_track_eot).
#[test]
fn read_track() {
    // The sectors of a CPC, some of which are deleted.
    let sectors: Vec<Sector> = [0xC1, 0xC6, 0xC2, 0xC7, 0xC3, 0xC8, 0xC4, 0xC9, 0xC5]
        .map(|r| Sector { is_deleted: r > 0xC5, ..sector(r, 2) })
        .to_vec();
    let mut system = System::with_track(&sectors);
    for eot in [1, 2, 20] {
        system.command(&[0x42, 0x00, 0, 0, 0xC1, 2, eot, 0x2A, 0xFF]);
        let expected: Vec<u8> =
            sectors.iter().cycle().take(eot.into()).flat_map(|sector| [sector.id.r; 512]).collect();
        assert_eq!(expected, system.read_execution(None));
        // The second sector is deleted.
        let st2 = if eot == 1 { 0x00 } else { 0x40 };
        assert_eq!(vec![0x40, 0x84, st2, 0, 0, eot, 2], system.result());
    }
    // The sectors that SK skips count too (read_track_sk).
    system.command(&[0x62, 0x00, 0, 0, 0xC1, 2, 9, 0x2A, 0xFF]);
    assert_eq!(5 * 512, system.read_execution(None).len());
    assert_eq!(vec![0x40, 0x84, 0x40, 0, 0, 9, 2], system.result());
    // TC ends the command after its sector.
    system.command(&[0x42, 0x00, 0, 0, 0xC1, 2, 9, 0x2A, 0xFF]);
    assert_eq!([0xC1; 512], *system.read_execution(Some(512)));
    assert_eq!([0x00, 0x04, 0x00], system.result()[..3]);

    // The numbers of these sectors match, and a CRC error does not end the command (1984, p. 6-10).
    let sectors = [1, 2, 3].map(|r| Sector { data: Some((vec![r; 256], r == 2)), ..sector(r, 1) });
    let mut system = System::with_track(&sectors);
    system.command(&[0x42, 0x00, 0, 0, 9, 1, 3, 0x20, 0xFF]);
    assert_eq!([[1; 256], [2; 256], [3; 256]].concat(), system.read_execution(None));
    assert_eq!(vec![0x40, 0xA0, 0x20, 0, 0, 3, 1], system.result());
}

/// A sector with the other data address mark sets CM. It ends Read Data and Read Deleted Data after it, or is skipped
/// with SK (Intel, 82077 data sheet, 1988, tables 5-4 and 5-5).
#[test]
fn deleted_data() {
    let mut system = System::new();
    system.ready();
    let sector = |r| data(0, 0, r);
    for (command, r, bytes, result) in [
        (0x46, 9, sector(9), [0x00, 0x00, 0x40, 0, 0, 9, 1]),
        (0x4C, 8, sector(8), [0x00, 0x00, 0x40, 0, 0, 8, 1]),
        (0x66, 8, [sector(8), sector(10)].concat(), [0x40, 0x80, 0x40, 0, 0, 10, 1]),
        (0x6C, 8, sector(9), [0x40, 0x80, 0x40, 0, 0, 10, 1]),
    ] {
        system.command(&[command, 0x00, 0, 0, r, 1, 10, 0x20, 0xFF]);
        assert_eq!(bytes, system.read_execution(None));
        assert_eq!(result, *system.result());
    }

    // An overrun keeps CM (Kevin Thacker, `fdc_read`, d_ov_dd).
    system.command(&[0x46, 0x00, 0, 0, 9, 1, 9, 0x20, 0xFF]);
    assert_eq!(vec![0x40, 0x10, 0x40, 0, 0, 9, 1], system.result());
}

/// A sector that SK skips still passes by, here with 1024 bytes that go up to the fourth ID field (microcode).
#[test]
fn skipped_sector() {
    let sectors = [1, 2, 3, 4, 5].map(|r| Sector { is_deleted: r == 1, ..sector(r, 1) });
    let mut system = System::with_track(&sectors);
    system.command(&[0x62, 0x00, 0, 0, 1, 3, 2, 0x20, 0xFF]);
    assert_eq!([4; 256], system.read_execution(None)[..256]);
}

/// A CRC error in the ID field of a sector sets DE (1984 catalog, p. 6-9). A missing data field sets MA and MD (1982
/// catalog, p. 476) if another ID field follows. If the index hole comes first, the controller looks for the sector
/// again, and ends with ND (microcode).
#[test]
fn damaged_sectors() {
    let mut system = System::with_track(&[
        Sector { data: None, ..sector(1, 1) },
        Sector { has_id_error: true, ..sector(2, 1) },
        Sector { data: None, ..sector(3, 1) },
    ]);
    for (r, st1, st2) in [(1, 0x01, 0x01), (2, 0x20, 0x00), (3, 0x04, 0x00)] {
        system.command(&[0x46, 0x00, 0, 0, r, 1, r, 0x20, 0xFF]);
        assert_eq!(vec![0x40, st1, st2, 0, 0, r, 1], system.result());
    }
}

/// Read ID reports ND and the last ID field if all of them have a CRC error (microcode). MA means that a command has
/// found no ID address mark at all, so that one that goes on with an unformatted side 1 ends with ND (microcode).
#[test]
fn id_fields_not_found() {
    let sectors = [3, 4].map(|r| Sector { has_id_error: true, ..sector(r, 1) });
    let mut system = System::with_track(&sectors);
    system.command(&[0x4A, 0x00]);
    assert_eq!(vec![0x40, 0x04, 0x00, 0, 0, 4, 1], system.result());
    system.command(&[0x4A, 0x04]);
    assert_eq!([0x44, 0x01, 0x00], system.result()[..3]);

    let mut system = System::with_track(&[sector(1, 1)]);
    system.command(&[0xC6, 0x00, 0, 0, 1, 1, 1, 0x20, 0xFF]);
    assert_eq!([1; 256], *system.read_execution(None));
    assert_eq!(vec![0x44, 0x04, 0x00, 0, 1, 1, 1], system.result());
}

/// A data address mark has to come at least 29 bytes after the ID field in MFM, and 15 in FM. There is no other limit
/// to the gap, but the mark has to come within a cycle of the timer after the first zeros (microcode), 1 ms at a clock
/// of 8 MHz (PC-9800シリーズ テクニカルデータブック BIOS編, 1992, p. 232). This is 64 bytes in MFM and 32 in FM.
#[test]
fn data_mark_window() {
    // The standard gap has 22 bytes and 12 zeros in MFM, and 11 bytes and 6 zeros in FM. The first ID field ends after
    // 168 and 86 bytes.
    for (density, gap, zeros, st1, st2) in [
        (Density::Mfm, 22, 12, 0x80, 0x00),
        (Density::Mfm, 17, 12, 0x80, 0x00),
        (Density::Mfm, 16, 12, 0x04, 0x00),
        (Density::Mfm, 300, 63, 0x80, 0x00),
        (Density::Mfm, 300, 65, 0x01, 0x01),
        (Density::Fm, 11, 6, 0x80, 0x00),
        (Density::Fm, 9, 6, 0x80, 0x00),
        (Density::Fm, 8, 6, 0x04, 0x00),
        (Density::Fm, 300, 31, 0x80, 0x00),
        (Density::Fm, 300, 33, 0x01, 0x01),
    ] {
        let sector = Sector { density, data: Some((vec![0x5A; 256], false)), ..sector(1, 1) };
        let mut cells: Vec<bool> = Track::new(density, &[sector]).cells();
        let (start, zeros_start, end, command) = match density {
            Density::Mfm => (168, 168 + 22, 168 + 34, 0x46),
            Density::Fm => (86, 86 + 11, 86 + 17, 0x06),
        };
        let size = density.byte_cells();
        // The second byte of each part, since the clock bits of the first one depend on the byte before it.
        let byte = |index: usize| &cells[index * size..(index + 1) * size];
        let field_gap = [byte(start + 1).repeat(gap - 1), byte(zeros_start + 1).repeat(zeros)];
        let length = cells.len();
        cells.splice((start + 1) * size..end * size, field_gap.concat());
        cells.truncate(length);
        let mut system = System::with_cells(&cells);
        system.command(&[command, 0x00, 0, 0, 1, 1, 1, 0x20, 0xFF]);
        assert_eq!(st1 == 0x80, system.read_execution(None) == [0x5A; 256]);
        let start = system.clocks;
        let result = system.result();
        assert_eq!(vec![0x40, st1, st2, 0, 0, 1, 1], result, "{density:?} {gap} {zeros}");
        if st2 == 0x01 {
            // The cycle in which the mark did not come is not one of the 160 of the head unload time.
            system.run_until(1.0, |system| !system.fdc.head_load());
            assert!((159 * 8192..160 * 8192).contains(&(system.clocks - start)));
        }
    }
}

/// The controller does not find an address mark in the first 35 bytes or so after the index hole in MFM, or 20 in FM,
/// nor one without zeros before it (microcode).
#[test]
fn address_mark_search() {
    // The first address mark comes after 158 bytes in MFM and 79 in FM.
    for (density, command, mark, start, is_found) in [
        (Density::Mfm, 0x42, 158, 37, true),
        (Density::Mfm, 0x42, 158, 34, false),
        (Density::Fm, 0x02, 79, 21, true),
        (Density::Fm, 0x02, 79, 18, false),
    ] {
        let mut cells: Vec<bool> =
            Track::new(density, &[Sector { density, ..sector(1, 1) }]).cells();
        cells.rotate_left((mark - start) * density.byte_cells());
        let mut system = System::with_cells(&cells);
        system.command(&[command, 0x00, 0, 0, 1, 1, 1, 0x20, 0xFF]);
        assert_eq!(is_found, system.read_execution(None) == [1; 256]);
        let st1 = if is_found { 0x80 } else { 0x01 };
        assert_eq!(vec![0x40, st1, 0x00, 0, 0, 1, 1], system.result());
    }

    let mut cells: Vec<bool> = disk().track(0, 0).unwrap().cells();
    // The zeros of the second ID field follow 146 bytes, the first sector and a gap of 51 bytes.
    let zeros = (146 + 318 + 51) * 16;
    cells.copy_within(zeros - 13 * 16..zeros - 16, zeros);
    let mut system = System::with_cells(&cells);
    for (r, st1) in [(1, 0x80), (2, 0x04)] {
        system.command(&[0x46, 0x00, 0, 0, r, 1, r, 0x20, 0xFF]);
        system.read_execution(None);
        assert_eq!(vec![0x40, st1, 0x00, 0, 0, r, 1], system.result());
    }
}

/// An ID address mark can begin up to 16 cells of 2 µs after the zeros in MFM, and 4 in FM (microcode).
#[test]
fn id_mark_after_zeros() {
    // The first address mark comes after 158 bytes in MFM and 79 in FM.
    for (density, command, mark, count, st1) in [
        (Density::Mfm, 0x46, 158 * 16, 16, 0x80),
        (Density::Mfm, 0x46, 158 * 16, 20, 0x01),
        (Density::Fm, 0x06, 79 * 32, 4, 0x80),
        (Density::Fm, 0x06, 79 * 32, 8, 0x01),
    ] {
        let track = Track::new(density, &[Sector { density, ..sector(1, 1) }]);
        let mut cells: Vec<bool> = track.cells();
        // Bits 1 and 0 in turn in MFM, and bits 1 in FM.
        let bits = [false, true, false, density == Density::Fm].into_iter().cycle();
        cells.splice(mark..mark, bits.take(count));
        let mut system = System::with_cells(&cells);
        system.command(&[command, 0x00, 0, 0, 1, 1, 1, 0x20, 0xFF]);
        system.read_execution(None);
        let result = system.result();
        assert_eq!(vec![0x40, st1, 0x00, 0, 0, 1, 1], result, "{density:?} {count}");
    }
}

/// An address mark needs a whole byte of zeros before it (microcode). On a recorded disk of the PC-8801, the data
/// fields of some sectors in FM follow bytes 01.
#[test]
fn sync_bytes() {
    let track = Track::new(Density::Fm, &[Sector { density: Density::Fm, ..sector(1, 1) }]);
    // The zeros of the data field follow 97 bytes. The first cell of a data bit is that of its clock bit.
    let zeros = 97 * 32;
    for (ones, st1) in [(&[][..], 0x80), (&[5], 0x80), (&[0, 1, 2, 3, 4, 5], 0x04)] {
        let mut cells: Vec<bool> = track.cells();
        for byte in ones {
            cells[zeros + byte * 32 + 31] = true;
        }
        let mut system = System::with_cells(&cells);
        system.command(&[0x06, 0x00, 0, 0, 1, 1, 1, 0x20, 0xFF]);
        system.read_execution(None);
        assert_eq!(vec![0x40, st1, 0x00, 0, 0, 1, 1], system.result());
    }
}

/// The timer restarts at the data field of a sector that is read (microcode), so that the head unloads at the same
/// place of the track each time.
#[test]
fn timer_restart() {
    let mut system = System::new();
    system.ready();
    let positions = [(); 3].map(|()| {
        system.command(&[0x46, 0x00, 0, 0, 2, 1, 2, 0x20, 0xFF]);
        system.read_execution(None);
        system.result();
        system.run_until(1.0, |system| !system.fdc.head_load());
        system.position()
    });
    assert_eq!([positions[0]; 3], positions);
}

#[test]
fn data_crc_error() {
    let mut system = System::new();
    system.ready();
    system.command(&[0x46, 0x00, 0, 0, 13, 1, 13, 0x20, 0xFF]);
    assert_eq!(data(0, 0, 13), system.read_execution(None));
    assert_eq!(vec![0x40, 0x20, 0x20, 0, 0, 13, 1], system.result());
}

/// A processor that only takes the given number of bytes overruns the transfer, unless only the last byte of the sector
/// is missing. A CRC error at the end of the sector takes the place of the overrun (Kevin Thacker, `fdc_read`, d_ov_d,
/// d_data_rc and d_ov_de).
#[test]
fn overrun() {
    for (r, count, result) in [
        (1, 0, [0x40, 0x10, 0x00]),
        (1, 254, [0x40, 0x10, 0x00]),
        (1, 255, [0x40, 0x80, 0x00]),
        (13, 3, [0x40, 0x20, 0x20]),
    ] {
        let mut system = System::new();
        system.ready();
        system.command(&[0x46, 0x00, 0, 0, r, 1, r, 0x20, 0xFF]);
        for _ in 0..count {
            system.run_until(1.0, |system| {
                system.fdc.status() & (RQM | DIO | EXM) == RQM | DIO | EXM
            });
            system.fdc.read_data();
            system.tick();
        }
        assert_eq!([&result[..], &[0, 0, r, 1]].concat(), system.result(), "{count} bytes of {r}");
    }
}

/// After an overrun, the last byte fills the rest of the sector, whose CRC is valid (Kevin Thacker, `fdc_write`,
/// dd_ov_fill). If only the last byte is missing, it is no overrun (d_data_rc).
#[test]
fn write_overrun() {
    let mut system = System::new();
    system.ready();
    for (count, st1) in [(100, 0x10), (254, 0x10), (255, 0x80)] {
        system.command(&[0x45, 0x00, 0, 0, 5, 1, 5, 0x20, 0xFF]);
        system.write_execution(&vec![count as u8; count], false);
        assert_eq!(vec![0x40, st1, 0x00, 0, 0, 5, 1], system.result());

        system.command(&[0x46, 0x00, 0, 0, 5, 1, 5, 0x20, 0xFF]);
        assert_eq!([count as u8; 256], *system.read_execution(None));
        assert_eq!(vec![0x40, 0x80, 0x00, 0, 0, 5, 1], system.result());
    }

    // The register still takes a value after that, here 10 bytes later, which then fills the rest of the sector
    // (dd_ov_hammer).
    system.command(&[0x45, 0x00, 0, 0, 5, 1, 5, 0x20, 0xFF]);
    system.write_execution(&[1; 100], false);
    (0..10 * 128).for_each(|_| system.tick());
    system.fdc.write_data(2);
    assert_eq!([0x40, 0x10, 0x00], system.result()[..3]);
    system.command(&[0x46, 0x00, 0, 0, 5, 1, 5, 0x20, 0xFF]);
    let bytes = system.read_execution(None);
    assert_eq!([[1; 100], [2; 100]].concat(), [&bytes[..100], &bytes[156..]].concat());
}

/// A track read goes on after a CRC error, and also reports an overrun of the same sector (microcode).
#[test]
fn track_read_overrun() {
    let sectors = [1, 2].map(|r| Sector { data: Some((vec![r; 256], true)), ..sector(r, 1) });
    let mut system = System::with_track(&sectors);
    system.command(&[0x42, 0x00, 0, 0, 1, 1, 2, 0x20, 0xFF]);
    assert_eq!(vec![0x40, 0x30, 0x20, 0, 0, 1, 1], system.result());
}

/// The slowest loop that serves the controller in time on a CPC polls RQM every 7 µs, transfers the byte 25 µs after it
/// is set, and polls again 5 µs later. One that takes a microsecond longer fails (roudoudou, episode 2). This holds for
/// a read. A write leaves only 26 µs from a request to the next one once in every 128 bytes (microcode), the time that
/// roudoudou and NEC give, and thus 19 µs to this loop.
#[test]
fn transfer_time() {
    let has_overrun = |command: u8, microseconds: u64, phase: u64| {
        let mut system = System::new();
        system.ready();
        system.command(&[command, 0x00, 0, 0, 1, 1, 1, 0x20, 0xFF]);
        system.run_until(1.0, |system| system.fdc.status() & EXM != 0);
        let mut wait = phase;
        loop {
            (0..wait).for_each(|_| system.tick());
            wait = 7 * 4;
            if system.fdc.status() & (RQM | EXM) == RQM | EXM {
                (0..microseconds * 4).for_each(|_| system.tick());
                // The direction does not matter.
                system.fdc.read_data();
                wait = 5 * 4;
            } else if system.fdc.status() & EXM == 0 {
                return system.result()[1] == 0x10;
            }
        }
    };
    for (command, microseconds) in [(0x46, 25), (0x45, 19)] {
        assert!((0..7 * 4).all(|phase| !has_overrun(command, microseconds, phase)));
        assert!((0..7 * 4).any(|phase| has_overrun(command, microseconds + 1, phase)));
    }
}

/// The results of Scan Equal, Scan Low or Equal and Scan High or Equal for a byte of the disk and one of the processor
/// (Kevin Thacker, `fdctest3`, scan_equal_eq to scan_hequal_cpu_ff).
#[test]
fn scan_conditions() {
    let mut system = System::with_track(&[sector(0x80, 1), sector(0xFF, 1)]);
    for (r, byte, results) in [
        (0x80, 0x80, [0x08, 0x08, 0x08]),
        (0x80, 0x7F, [0x04, 0x04, 0x00]),
        (0x80, 0x81, [0x04, 0x00, 0x04]),
        (0x80, 0xFF, [0x08, 0x08, 0x08]),
        (0xFF, 0x80, [0x04, 0x04, 0x00]),
    ] {
        for (command, st2) in [0x51, 0x59, 0x5D].into_iter().zip(results) {
            let result = system.scan(&[command, 0x00, 0, 0, r, 1, r, 0x20, 1], byte);
            assert_eq!(
                vec![0x00, 0x00, st2, 0, 0, r, 1],
                result,
                "{command:02X} {r:02X} {byte:02X}"
            );
        }
    }
}

/// The first byte that differs decides whether the data of the disk is lower or higher. The first three cases are the
/// examples of トランジスタ技術 SPECIAL No.11, 1988, p. 50, table 10.
#[test]
fn scan_order() {
    let mut sector = sector(0, 1);
    let Some((data, _)) = &mut sector.data else { unreachable!() };
    data[..6].copy_from_slice(&[0x01, 0x41, 0x50, 0x65, 0x73, 0x21]);
    let mut system = System::with_track(&[sector]);
    let equal = [0x01, 0x41, 0xFF, 0x65, 0x73, 0x21];
    let higher = [0x01, 0x41, 0x56, 0x41, 0x73, 0x00];
    let lower = [0x01, 0x41, 0x50, 0x47, 0x90, 0xFF];
    for (command, start, st2) in [
        (0x51, equal, 0x08),
        (0x59, higher, 0x00),
        (0x5D, lower, 0x00),
        (0x59, lower, 0x04),
        (0x5D, higher, 0x04),
    ] {
        system.command(&[command, 0x00, 0, 0, 0, 1, 0, 0x20, 1]);
        system.write_execution(&[&start[..], &[0; 251]].concat(), false);
        assert_eq!(vec![0x00, 0x00, st2, 0, 0, 0, 1], system.result(), "{command:02X}");
    }
}

/// A scan goes on by STP until a sector meets its condition or until EOT, and fails if it steps over EOT (1982 catalog,
/// p. 473).
#[test]
fn scan() {
    let sectors = [1, 2, 3, 4].map(|r| Sector { is_deleted: r == 4, ..sector(r, 1) });
    let mut system = System::with_track(&sectors);
    for (command, r, eot, stp, byte, result) in [
        (0x51, 1, 3, 1, 2, [0x00, 0x00, 0x08, 0, 0, 2, 1]),
        (0x59, 1, 3, 1, 2, [0x00, 0x00, 0x00, 0, 0, 1, 1]),
        (0x5D, 1, 3, 1, 2, [0x00, 0x00, 0x08, 0, 0, 2, 1]),
        (0x5D, 1, 3, 2, 2, [0x00, 0x00, 0x00, 0, 0, 3, 1]),
        (0x51, 1, 3, 2, 2, [0x00, 0x00, 0x04, 0, 0, 3, 1]),
        (0x51, 1, 2, 2, 2, [0x40, 0x04, 0x00, 0, 0, 5, 1]),
        // A deleted sector is the last one, unless SK skips it.
        (0x51, 3, 9, 1, 4, [0x00, 0x00, 0x48, 0, 0, 4, 1]),
        (0x51, 3, 9, 1, 5, [0x00, 0x00, 0x44, 0, 0, 4, 1]),
        (0x71, 3, 4, 1, 4, [0x00, 0x00, 0x44, 0, 0, 4, 1]),
    ] {
        let command = [command, 0x00, 0, 0, r, 1, eot, 0x20, stp];
        assert_eq!(result, *system.scan(&command, byte), "{command:02X?}");
    }

    // The byte that the scan asks for before a sector that SK skips stays for the next one (microcode).
    let mut data = vec![7; 256];
    data[0] = 9;
    let mut skipping = System::with_track(&[
        sector(1, 1),
        Sector { is_deleted: true, ..sector(2, 1) },
        Sector { data: Some((data, false)), ..sector(3, 1) },
    ]);
    skipping.command(&[0x71, 0x00, 0, 0, 1, 1, 3, 0x20, 1]);
    skipping.write_execution(&[&[0; 257][..], &[9], &[7; 256]].concat(), false);
    assert_eq!(vec![0x00, 0x00, 0x48, 0, 0, 3, 1], skipping.result());

    // An STP of 0 scans the same sector again and again, and each time asks for a byte more than it has (Kevin Thacker,
    // `fdctest3`, scan_equal_stp).
    system.command(&[0x51, 0x00, 0, 0, 1, 1, 3, 0x20, 0]);
    system.write_execution(&[[2; 257], [3; 257], [1; 257]].concat(), false);
    assert_eq!(vec![0x00, 0x00, 0x08, 0, 0, 1, 1], system.result());
}

/// After TC, a scan compares the rest of its sector as if the processor gave FF, which matches any byte, and then goes
/// on if the sector does not meet the condition. An overrun also ends the command after the CRC of its sector
/// (microcode).
#[test]
fn scan_with_tc() {
    let mut system = System::with_track(&[sector(1, 1), sector(2, 1)]);
    for (r, bytes, with_tc, result) in [
        (1, [1, 1, 1], true, [0x00, 0x00, 0x08, 0, 0, 1, 1]),
        (2, [2, 2, 1], true, [0x00, 0x00, 0x04, 0, 0, 2, 1]),
        (1, [1, 1, 1], false, [0x40, 0x10, 0x00, 0, 0, 1, 1]),
    ] {
        system.command(&[0x51, 0x00, 0, 0, r, 1, 2, 0x20, 1]);
        system.write_execution(&bytes, with_tc);
        let start = system.clocks;
        assert_eq!(result, *system.result());
        // The rest of the sector, whose bytes take 32 µs each, and the CRC.
        let bytes = (system.clocks - start) / 128;
        assert!((250..262).contains(&bytes), "{bytes}");
    }

    system.command(&[0x51, 0x00, 0, 0, 1, 1, 2, 0x20, 1]);
    system.write_execution(&[2, 2, 2], true);
    system.write_execution(&[2; 256], false);
    assert_eq!(vec![0x00, 0x00, 0x08, 0, 0, 2, 1], system.result());
}

/// A scan compares whole sectors even with N = 0, as its last parameter is STP, not DTL (1982 catalog, p. 466).
#[test]
fn scan_fm() {
    let mut bytes = vec![1; 128];
    bytes[127] = 2;
    let sector = Sector { density: Density::Fm, data: Some((bytes, false)), ..sector(1, 0) };
    let mut system = System::with_track(&[sector]);
    let command = [0x11, 0x00, 0, 0, 1, 0, 1, 0x20, 1];
    assert_eq!(vec![0x00, 0x00, 0x04, 0, 0, 1, 0], system.scan(&command, 1));
}

/// The requests of a transfer with DMA go unanswered, so that it overruns (Kevin Thacker, `fdc_read`, d_dma). The main
/// status register does not show the execution phase, neither with EXM (d_dma_exec) nor with DIO (microcode).
#[test]
fn dma() {
    let mut system = System::new();
    system.ready();
    system.command(&[0x03, 0x3A, 0x18]);
    for (command, result) in [
        (&[0x46, 0x00, 0, 0, 1, 1, 1, 0x20, 0xFF][..], [0x40, 0x10]),
        (&[0x4A, 0x00], [0x00, 0x00]),
    ] {
        system.command(command);
        assert_eq!([0x10, 0x50, 0xD0], *system.states_until_interrupt());
        assert_eq!(result, system.result()[..2]);
    }
}

/// The number of a sector is a byte, which goes on with 0 after FF.
#[test]
fn sector_number_overflow() {
    let mut system = System::with_track(&[sector(0xFF, 1), sector(0, 1)]);
    let read = [0x46, 0x00, 0, 0, 0xFF, 1, 0, 0x20, 0xFF];
    system.command(&read);
    assert_eq!([[0xFF; 256], [0; 256]].concat(), system.read_execution(None));
    assert_eq!(vec![0x40, 0x80, 0x00, 0, 0, 0, 1], system.result());
    system.command(&read);
    system.read_execution(Some(256));
    assert_eq!(vec![0x00, 0x00, 0x00, 0, 0, 0, 1], system.result());
}

/// A sector written with Write Data reads back.
#[test]
fn write_data() {
    let mut system = System::new();
    system.ready();
    let bytes: Vec<u8> = (0..=255).rev().collect();
    system.command(&[0x45, 0x00, 0, 0, 5, 1, 16, 0x20, 0xFF]);
    system.write_execution(&bytes, true);
    assert_eq!(vec![0x00, 0x00, 0x00, 0, 0, 6, 1], system.result());
    assert!(system.drives.0[0].is_modified());

    system.command(&[0x46, 0x00, 0, 0, 4, 1, 6, 0x20, 0xFF]);
    let read = system.read_execution(None);
    assert_eq!([data(0, 0, 4), bytes, data(0, 0, 6)].concat(), read);
}

/// Write Deleted Data records the other data address mark, which Read Data notes with CM (Kevin Thacker, `fdc_write`,
/// write_dm).
#[test]
fn write_deleted_data() {
    let mut system = System::new();
    system.ready();
    system.command(&[0x49, 0x00, 0, 0, 5, 1, 5, 0x20, 0xFF]);
    system.write_execution(&[0x5A; 256], false);
    assert_eq!(vec![0x40, 0x80, 0x00, 0, 0, 5, 1], system.result());

    system.command(&[0x46, 0x00, 0, 0, 5, 1, 5, 0x20, 0xFF]);
    assert_eq!([0x5A; 256], *system.read_execution(None));
    assert_eq!(vec![0x00, 0x00, 0x40, 0, 0, 5, 1], system.result());
}

/// With N = 0, DTL gives the number of bytes to transfer. The rest of the sector is only read for its CRC (1984
/// catalog, p. 6-9), or written as zeros (Intel, 82077 data sheet, 1988, p. 7-51).
#[test]
fn data_length() {
    let fm_sector = |r| Sector { density: Density::Fm, ..sector(r, 0) };
    let mut system = System::with_track(&[fm_sector(1), fm_sector(2)]);
    system.command(&[0x06, 0x00, 0, 0, 1, 0, 2, 0x07, 16]);
    assert_eq!([[1; 16], [2; 16]].concat(), system.read_execution(None));
    assert_eq!(vec![0x40, 0x80, 0x00, 0, 0, 2, 0], system.result());

    system.command(&[0x05, 0x00, 0, 0, 1, 0, 2, 0x07, 16]);
    system.write_execution(&[[3; 16], [4; 16]].concat(), false);
    assert_eq!(vec![0x40, 0x80, 0x00, 0, 0, 2, 0], system.result());
    system.command(&[0x06, 0x00, 0, 0, 1, 0, 2, 0x07, 128]);
    let expected = [[3; 16].as_slice(), &[0; 112], &[4; 16], &[0; 112]].concat();
    assert_eq!(expected, system.read_execution(None));
    assert_eq!(vec![0x40, 0x80, 0x00, 0, 0, 2, 0], system.result());
}

/// A read with N = 0 in MFM gives 80 bytes whatever DTL is, although NEC does not allow it (Kevin Thacker, `fdctest3`,
/// read_track_dtl). It still reads 128 bytes with their CRC, and a write takes DTL bytes as in FM (microcode).
#[test]
fn data_length_mfm() {
    let mut system = System::with_track(&[sector(0xC1, 2)]);
    for dtl in [0, 1, 0xFF] {
        system.command(&[0x42, 0x00, 0, 0, 0xC1, 0, 1, 0x2A, dtl]);
        assert_eq!([0xC1; 80], *system.read_execution(None));
        assert_eq!(vec![0x40, 0xA4, 0x20, 0, 0, 1, 0], system.result());
    }

    let mut system = System::with_track(&[sector(1, 0)]);
    system.command(&[0x46, 0x00, 0, 0, 1, 0, 1, 0x20, 0xFF]);
    assert_eq!([1; 80], *system.read_execution(None));
    assert_eq!(vec![0x40, 0x80, 0x00, 0, 0, 1, 0], system.result());
    system.command(&[0x45, 0x00, 0, 0, 1, 0, 1, 0x20, 100]);
    system.write_execution(&[2; 100], false);
    assert_eq!(vec![0x40, 0x80, 0x00, 0, 0, 1, 0], system.result());
    let data = [[2; 100].as_slice(), &[0; 28]].concat();
    assert_eq!(Some((data, false)), system.drives.0[0].track(0).unwrap().sectors()[0].data);
}

/// The sectors of a track that a faster or a slower drive recorded, which is shorter or longer, are read and written
/// like others.
#[test]
fn track_lengths() {
    for length in [98_400, 102_405] {
        let mut system = System::new();
        let mut disk = disk();
        let mut cells: Vec<bool> = disk.track(0, 0).unwrap().cells();
        let gap = cells[..16].repeat(length / 16);
        cells.extend(gap);
        disk.tracks[0] = Some(Track::from_cells(&cells[..length]));
        system.drives.0[0].insert(disk);
        system.ready();
        let bytes: Vec<u8> = (0..=255).rev().collect();
        system.command(&[0x45, 0x00, 0, 0, 5, 1, 16, 0x20, 0xFF]);
        system.write_execution(&bytes, true);
        assert_eq!(vec![0x00, 0x00, 0x00, 0, 0, 6, 1], system.result());

        system.command(&[0x46, 0x00, 0, 0, 4, 1, 6, 0x20, 0xFF]);
        let read = system.read_execution(None);
        assert_eq!([data(0, 0, 4), bytes, data(0, 0, 6)].concat(), read);
    }
}

/// The weak cells of a sector give other bytes each time that it is read, and a CRC error.
#[test]
fn weak_cells() {
    let mut system = System::new();
    let mut disk = disk();
    // The data of the first sector follows 206 bytes. Its bytes 100 to 119 are weak.
    let track = disk.tracks[0].as_mut().unwrap();
    let cells = (206 + 100) * 16..(206 + 120) * 16;
    let others = track.pulses().filter(|pulse| !cells.contains(&(pulse.time / 80)));
    let weak = cells.clone().map(|cell| Pulse { time: cell * 80 + 40, is_weak: true });
    *track = Track::from_pulses(others.chain(weak));
    system.drives.0[0].insert(disk);
    system.ready();
    let mut read = || {
        system.command(&[0x46, 0x00, 0, 0, 1, 1, 1, 0x20, 0xFF]);
        let bytes = system.read_execution(None);
        assert_eq!(vec![0x40, 0x20, 0x20, 0, 0, 1, 1], system.result());
        assert_eq!(data(0, 0, 1)[..100], bytes[..100]);
        assert_eq!(data(0, 0, 1)[120..], bytes[120..]);
        bytes
    };
    let first = read();
    assert_ne!(first, read());
}

/// Each command finds the sectors of its density on a track that has both. The bytes F5 and 7E have the same cells in
/// MFM as an ID address mark in FM, so that the data of an MFM sector can also have an ID field in FM. A disk for the
/// PC-8801 has such data, with an ID of zeros.
#[test]
fn both_densities() {
    let id_field = [&[0xAA; 12][..], &[0xF5, 0x7E], &[0xAA; 8], &[0xFE, 0xAB, 0xFF, 0xAE]].concat();
    let data = [id_field, vec![0xFF; 230]].concat();
    let mfm = Sector { data: Some((data.clone(), false)), ..sector(1, 1) };
    let fm = Sector { density: Density::Fm, ..sector(17, 0) };
    let mut system = System::with_track(&[mfm.clone(), fm]);
    let ids = [0, 1, 2].map(|_| {
        system.command(&[0x0A, 0x00]);
        system.result()
    });
    assert!(ids.contains(&vec![0x00, 0x00, 0x00, 0, 0, 0, 0]));
    assert!(ids.contains(&vec![0x00, 0x00, 0x00, 0, 0, 17, 0]));

    system.command(&[0x05, 0x00, 0, 0, 17, 0, 17, 0x07, 0x80]);
    system.write_execution(&[0xE5; 128], false);
    assert_eq!(vec![0x40, 0x80, 0x00, 0, 0, 17, 0], system.result());
    system.command(&[0x06, 0x00, 0, 0, 17, 0, 17, 0x07, 0x80]);
    assert_eq!([0xE5; 128], *system.read_execution(None));
    assert_eq!(vec![0x40, 0x80, 0x00, 0, 0, 17, 0], system.result());
    system.command(&[0x46, 0x00, 0, 0, 1, 1, 1, 0x20, 0xFF]);
    assert_eq!(data, system.read_execution(None));
    assert_eq!(vec![0x40, 0x80, 0x00, 0, 0, 1, 1], system.result());
    // The sector of the other density is not found.
    for (command, r, n) in [(0x46, 17, 0), (0x06, 1, 1)] {
        system.command(&[command, 0x00, 0, 0, r, n, r, 0x20, 0xFF]);
        assert_eq!(vec![0x40, 0x04, 0x00, 0, 0, r, n], system.result());
    }
    // The ID field in the data of the MFM sector is not a sector of the track.
    let sectors = system.drives.0[0].track(0).unwrap().sectors();
    assert_eq!((2, &mfm), (sectors.len(), &sectors[0]));
}

/// The controller finds address marks at any cell, and keeps the alignment of a sector until its end.
#[test]
fn alignment() {
    let mut system = System::new();
    let mut disk = disk();
    // The first sector has 1024 bytes, up to the fourth one, and the third sector starts 3 cells late. The first one
    // follows 146 bytes. A sector takes 318 bytes from its sync bytes to its CRC, and the gaps after the first two have
    // 63 and 51 bytes.
    let mut sectors = disk.track(0, 0).unwrap().sectors();
    sectors[0].id.n = 3;
    let mut cells: Vec<bool> = Track::new(Density::Mfm, &sectors).cells();
    let third = (146 + 318 + 63 + 318 + 51) * 16;
    cells.splice(third..third, [true, false, false]);
    // The data field of the third sector goes from its sync bytes to its CRC. Zeros replace the gap that follows it.
    let field = third + 44 * 16 + 3..third + 318 * 16 + 3;
    cells[field.end..field.end + 48].copy_from_slice(&[true, false].repeat(24));
    let first = Track::from_cells(&cells).sectors().remove(0);
    disk.tracks[0] = Some(Track::from_cells(&cells));
    system.drives.0[0].insert(disk);
    system.ready();

    system.command(&[0x46, 0x00, 0, 0, 1, 3, 1, 0x20, 0xFF]);
    assert_eq!(first.data.unwrap().0, system.read_execution(None));
    assert_eq!(vec![0x40, 0x20, 0x20, 0, 0, 1, 3], system.result());

    // A write to the third sector leaves the others as they are. Its data field begins 9 cells later than the one that
    // was there (microcode), and a byte 4E follows it (NEC, Application Note 8, fig. 8).
    let bytes: Vec<u8> = (0..=255).rev().collect();
    system.command(&[0x45, 0x00, 0, 0, 3, 1, 16, 0x20, 0xFF]);
    system.write_execution(&bytes, true);
    assert_eq!(vec![0x00, 0x00, 0x00, 0, 0, 4, 1], system.result());
    sectors[2].data = Some((bytes, false));
    assert_eq!(sectors[1..], system.drives.0[0].track(0).unwrap().sectors()[1..]);
    let field = field.start + 9..field.end + 9;
    let written = system.drives.0[0].track(0).unwrap().cells();
    let byte = read_byte(&written, Density::Mfm, field.end);
    assert_eq!(TrackByte { value: 0x4E, is_mark: false }, byte);
    assert_eq!(cells[..field.start], written[..field.start]);
    assert_eq!(cells[field.end + 16..], written[field.end + 16..]);

    system.command(&[0x46, 0x00, 0, 0, 2, 1, 4, 0x20, 0xFF]);
    let data = sectors[1..4].iter().flat_map(|sector| sector.data.clone().unwrap().0);
    assert_eq!(data.collect::<Vec<_>>(), system.read_execution(None));
}

/// TC ends a write after the last byte that the processor gives. It may come before that byte, once the controller asks
/// for it (Intel, AP-116, p. 2-148), or right after it, as the firmware of the PC-8031-2W has it (03C2). Zeros fill the
/// rest of the sector.
#[test]
fn write_data_with_tc() {
    for (length, is_tc_first) in [(256, false), (256, true), (100, false), (100, true)] {
        let mut system = System::new();
        system.ready();
        let mut bytes = vec![0xA5; length];
        system.command(&[0x45, 0x00, 0, 0, 5, 1, 16, 0x20, 0xFF]);
        system.write_execution(&bytes[1..], false);
        system.run_until(1.0, |system| system.fdc.status() & (RQM | DIO | EXM) == RQM | EXM);
        if is_tc_first {
            system.fdc.terminal_count();
            system.fdc.write_data(0xA5);
        } else {
            system.fdc.write_data(0xA5);
            system.fdc.terminal_count();
        }
        assert_eq!(vec![0x00, 0x00, 0x00, 0, 0, 6, 1], system.result());

        bytes.resize(256, 0);
        let sectors = system.drives.0[0].track(0).unwrap().sectors();
        assert_eq!(Some((bytes, false)), sectors[4].data, "{length} bytes, {is_tc_first}");
    }
}

/// TC does not count while the head loads. Between two sectors of a write, it ends the command after the second one,
/// which holds the last value of the data register, then zeros (microcode).
#[test]
fn tc_between_sectors() {
    let mut system = System::new();
    system.ready();
    system.command(&[0x46, 0x00, 0, 0, 1, 1, 2, 0x20, 0xFF]);
    system.run_until(0.01, |system| system.fdc.head_load());
    system.fdc.terminal_count();
    assert_eq!([data(0, 0, 1), data(0, 0, 2)].concat(), system.read_execution(None));
    assert_eq!(vec![0x40, 0x80, 0x00, 0, 0, 2, 1], system.result());

    system.command(&[0x45, 0x00, 0, 0, 5, 1, 16, 0x20, 0xFF]);
    system.write_execution(&[0xA5; 256], false);
    (0..10 * 128).for_each(|_| system.tick());
    system.fdc.terminal_count();
    assert_eq!(vec![0x00, 0x00, 0x00, 0, 0, 7, 1], system.result());
    let sectors = system.drives.0[0].track(0).unwrap().sectors();
    assert_eq!(Some((vec![0xA5; 256], false)), sectors[4].data);
    assert_eq!(Some(([&[0xA5][..], &[0; 255]].concat(), false)), sectors[5].data);
}

/// The head load output is active from a command that writes until the head unload time runs out, 320 ms at 4 MHz
/// with the values of Specify of the PC-8031-2W, and the write enable output while the controller writes to the disk.
#[test]
fn head_load_and_write_enable() {
    let mut system = System::new();
    system.ready();
    assert!(!system.fdc.head_load());
    system.command(&[0x45, 0x00, 0, 0, 1, 1, 1, 0x20, 0xFF]);
    // The command starts once the controller is done with its last byte.
    system.run_until(0.001, |system| system.fdc.head_load());
    let (mut bytes, mut written) = (0, 0);
    while system.fdc.status() & (RQM | DIO) != RQM | DIO {
        if system.fdc.status() & (RQM | DIO | EXM) == RQM | EXM {
            system.fdc.write_data(0);
            bytes += 1;
            if bytes == 256 {
                system.fdc.terminal_count();
            }
        }
        written += u64::from(system.fdc.write_enable());
        system.tick();
    }
    // 12 sync bytes, an address mark, the data, the CRC and a byte of Gap 3 (NEC, Application Note 8, fig. 8).
    assert_eq!((12 + 4 + 256 + 2 + 1) * CLOCK * 32 / 1_000_000, written);
    // The sector is the last of the track, so that the next one is on the next cylinder.
    assert_eq!(vec![0x00, 0x00, 0x00, 1, 0, 1, 1], system.result());

    let start = system.clocks;
    assert!(system.fdc.head_load());
    system.run_until(1.0, |system| !system.fdc.head_load());
    let seconds = (system.clocks - start) as f64 / CLOCK as f64;
    assert!((0.30..0.33).contains(&seconds), "{seconds} s");
}

/// The unit select outputs stay on a drive until its head unloads, without polling the others. A change of the READY
/// signal of any drive in the meantime is reported afterwards.
#[test]
fn unit_select_while_head_is_loaded() {
    let mut system = System::new();
    system.drives.0[1].insert(disk());
    system.drives.0[1].set_motor(true);
    // Both drives become ready in the same cycle, which only interrupts once.
    system.ready();
    system.command(&[0x08]);
    assert_eq!(vec![0xC1, 0], system.result());

    system.command(&[0x4A, 0x00]);
    system.result();
    let ejected = system.drives.0[1].eject().unwrap();
    system.run_until(0.4, |system| {
        assert!(!system.fdc.head_load() || system.fdc.unit_select() == 0 && !system.fdc.int());
        !system.fdc.head_load()
    });
    // The polling goes on a cycle later (microcode), in which unit 1 comes 120 clock periods after unit 0.
    let start = system.clocks;
    system.run_until(0.01, |system| system.fdc.int());
    assert_eq!(8192 + 120, system.clocks - start);
    assert_eq!(vec![0xC9, 0], system.sense_interrupt());
    system.drives.0[1].insert(ejected);
    assert_eq!(vec![0xC1, 0], system.sense_interrupt());

    // Sense Drive Status still reports the signals of the other drive meanwhile. It selects this drive, which unloads
    // the head.
    system.command(&[0x4A, 0x00]);
    system.result();
    system.command(&[0x04, 0x01]);
    assert_eq!(vec![0x39], system.result());
    assert_eq!((1, false), (system.fdc.unit_select(), system.fdc.head_load()));
}

/// A command that writes to a protected disk is refused before the head loads.
#[test]
fn no_head_load_for_protected_disk() {
    let mut system = System::new();
    system.drives.0[0].set_write_protected(true);
    system.ready();
    system.command(&[0x45, 0x00, 0, 0, 1, 1, 1, 0x20, 0xFF]);
    system.run_until(0.01, |system| {
        assert!(!system.fdc.head_load());
        system.fdc.int()
    });
    assert_eq!(vec![0x40, 0x02, 0x00, 0, 0, 1, 1], system.result());
    assert!(!system.fdc.head_load());
    // The drives are only polled again after the head unload time of 160 cycles (microcode).
    let start = system.clocks;
    system.run_until(1.0, |system| system.fdc.unit_select() == 3);
    assert!((159 * 8192..162 * 8192).contains(&(system.clocks - start)));
}

/// A seek unloads the head, so that the next command takes longer by the head load time. This is 48 ms with the values
/// of Specify of the PC-8031-2W, whose last byte, 19, gives 12 units of 4 ms at 4 MHz.
#[test]
fn head_unload_during_seek() {
    let mut system = System::new();
    system.ready();
    // Reads an ID field, and returns the time that it takes in milliseconds.
    let read_id = |system: &mut System| {
        let start = system.clocks;
        system.command(&[0x4A, 0x00]);
        system.result();
        (system.clocks - start) as f64 / 4000.0
    };
    // An ID field passes under the head every 12 ms at most, except around the index hole.
    let is_loaded = |milliseconds: f64| milliseconds < 25.0;
    assert!(!is_loaded(read_id(&mut system)));
    assert!(is_loaded(read_id(&mut system)));
    assert!(system.fdc.head_load());

    system.command(&[0x0F, 0x00, 1]);
    system.run_until(0.001, |system| !system.fdc.head_load());
    assert_eq!(vec![0x20, 1], system.sense_interrupt());
    let milliseconds = read_id(&mut system);
    assert!((46.0..75.0).contains(&milliseconds), "{milliseconds} ms");

    // The head is still loaded after a seek to the same cylinder.
    system.command(&[0x0F, 0x00, 1]);
    assert_eq!(vec![0x20, 1], system.sense_interrupt());
    assert!(is_loaded(read_id(&mut system)));
}

/// Format records a track in both densities, here with the Gap 3 that the firmware of the PC-8031-2W gives in MFM, and
/// the one that NEC suggests in FM (1984 catalog, p. 6-11). The first byte is at the index hole, and the index address
/// mark comes after Gap 4a and the sync bytes (p. 6-13).
#[test]
fn format() {
    for (density, command, position, value) in [
        (Density::Mfm, [0x4D, 0x00, 1, 16, 0x33, 0xE5], 80 + 12, 0xC2),
        (Density::Fm, [0x0D, 0x00, 0, 16, 0x19, 0xE5], 40 + 6, 0xFC),
    ] {
        let mut system = System::new();
        system.ready();
        system.command(&command);
        let n = command[2];
        let ids: Vec<u8> = (1..=16).flat_map(|r| [0, 0, r, n]).collect();
        system.write_execution(&ids, false);
        assert_eq!(vec![0x00, 0x00, 0x00, 0, 1 << n, 16, n], system.result());

        let track = system.drives.0[0].track(0).unwrap();
        let byte = read_byte(&track.cells(), density, position * density.byte_cells());
        assert_eq!(TrackByte { value, is_mark: true }, byte);
        let data = Some((vec![0xE5; 128 << n], false));
        let sectors = (1..=16).map(|r| Sector { density, data: data.clone(), ..sector(r, n) });
        assert_eq!(sectors.collect::<Vec<_>>(), track.sectors());
    }
}

/// After a format, C is as the last command left it, H is the number of blocks of 128 bytes in a sector, and R the
/// number of sectors, even after an overrun, which a missing last byte does not cause (Kevin Thacker, `fdctest3`,
/// format_sc_all, format_filler_all, format_norm_8k and format_overrun).
#[test]
fn format_result() {
    let mut system = System::new();
    system.ready();
    system.command(&[0x0F, 0x00, 3]);
    system.sense_interrupt();
    system.command(&[0x4A, 0x00]);
    assert_eq!(3, system.result()[3]);
    for (n, sectors, count, result) in [
        (1, 16, 64, [0x00, 0x00, 0x00, 3, 0x02, 16, 1]),
        (6, 1, 4, [0x00, 0x00, 0x00, 3, 0x40, 1, 6]),
        (2, 9, 35, [0x00, 0x00, 0x00, 3, 0x04, 9, 2]),
        (2, 9, 34, [0x40, 0x10, 0x00, 3, 0x04, 9, 2]),
    ] {
        system.command(&[0x4D, 0x00, n, sectors, 0x33, 0xE5]);
        system.write_execution(&vec![0; count], false);
        assert_eq!(result, *system.result(), "{count} bytes for {sectors} sectors");
    }
}

/// Format asks for the IDs of all its sectors even if they do not fit on the track (Kevin Thacker, `fdctest3`,
/// format_mfm_sc_all). Ten sectors of 512 bytes with a Gap 3 of 48 bytes, which are 116 bytes too long, only overwrite
/// the gap at the beginning of the track (roudoudou, episode 4). If the last ID field comes after the index hole, the
/// controller fills the rest of the track until it comes again (microcode).
#[test]
fn format_past_index() {
    let mut system = System::new();
    system.ready();
    system.command(&[0x4D, 0x00, 1, 40, 0x52, 0xE5]);
    system.write_execution(&[0; 4 * 40], false);
    assert_eq!(vec![0x00, 0x00, 0x00, 0, 2, 40, 1], system.result());

    system.command(&[0x4D, 0x00, 2, 10, 48, 0xE5]);
    let ids: Vec<u8> = (1..=10).flat_map(|r| [0, 0, r, 2]).collect();
    system.write_execution(&ids, false);
    assert_eq!(vec![0x00, 0x00, 0x00, 0, 4, 10, 2], system.result());
    system.command(&[0x46, 0x00, 0, 0, 1, 2, 10, 0x2A, 0xFF]);
    assert_eq!([0xE5; 10 * 512], *system.read_execution(None));
    assert_eq!(vec![0x40, 0x80, 0x00, 0, 0, 10, 2], system.result());

    // The index hole comes within the 17th of these sectors, which take 369 bytes each.
    system.command(&[0x4D, 0x00, 1, 19, 51, 0xE5]);
    let ids: Vec<u8> = (1..=19).flat_map(|r| [0, 0, r, 1]).collect();
    system.write_execution(&ids, false);
    assert_eq!(vec![0x00, 0x00, 0x00, 0, 2, 19, 1], system.result());
    let sectors = system.drives.0[0].track(0).unwrap().sectors();
    assert_eq!(vec![18, 19], sectors.iter().map(|sector| sector.id.r).collect::<Vec<_>>());
}

/// An SC or a GPL of 0 stands for 256 (Kevin Thacker, `fdctest3`, format_sc_all and format_GPL_all).
#[test]
fn format_counts_of_zero() {
    let mut system = System::new();
    system.ready();
    system.command(&[0x4D, 0x00, 0, 0, 1, 0xE5]);
    system.write_execution(&[0; 4 * 256], false);
    assert_eq!(vec![0x00, 0x00, 0x00, 0, 1, 0, 0], system.result());

    system.command(&[0x4D, 0x00, 1, 2, 0, 0xE5]);
    system.write_execution(&[0, 0, 1, 1, 0, 0, 2, 1], false);
    assert_eq!(vec![0x00, 0x00, 0x00, 0, 2, 2, 1], system.result());
    // The second ID address mark follows 146 bytes, the first sector, the gap and 12 zeros.
    let mark = (146 + 318 + 256 + 12) * 16;
    let cells = system.drives.0[0].track(0).unwrap().cells();
    let byte = read_byte(&cells, Density::Mfm, mark);
    assert_eq!(TrackByte { value: 0xA1, is_mark: true }, byte);
}

/// TC ends a format after the sector in process. The gap after the last sector goes up to the index hole, at which the
/// command ends (microcode).
#[test]
fn end_of_format() {
    let mut system = System::new();
    system.ready();
    let ids: Vec<u8> = (1..=16).flat_map(|r| [0, 0, r, 1]).collect();
    // The 16 sectors end 11 bytes before the index hole.
    for (count, r) in [(8, 2), (64, 16)] {
        system.command(&[0x4D, 0x00, 1, 16, 67, 0xE5]);
        system.write_execution(&ids[..count], true);
        system.run_until(1.0, |system| system.fdc.int());
        assert!(system.position() < 5 * 16);
        assert_eq!(vec![0x00, 0x00, 0x00, 0, 2, r, 1], system.result());
        let sectors = system.drives.0[0].track(0).unwrap().sectors();
        assert_eq!(usize::from(r), sectors.len());
    }
}

/// If the disk is removed while the controller reads or writes a sector, it goes on to its end at the same rate, as it
/// does not look at READY there (microcode). A read then has a CRC error.
#[test]
fn disk_removed_during_sector() {
    for (command, density, result) in [
        (0x46, Density::Mfm, [0x40, 0x20, 0x20, 0, 0, 1, 1]),
        (0x06, Density::Fm, [0x40, 0x20, 0x20, 0, 0, 1, 1]),
        (0x45, Density::Mfm, [0x48, 0x00, 0x00, 0, 0, 2, 1]),
    ] {
        let mut system = System::with_track(&[Sector { density, ..sector(1, 1) }]);
        system.command(&[command, 0x00, 0, 0, 1, 1, 2, 0x20, 0xFF]);
        let mut start = 0;
        for count in 0..256 {
            if count == 56 {
                system.drives.0[0].eject();
                start = system.clocks;
            }
            system.run_until(1.0, |system| system.fdc.status() & (RQM | EXM) == RQM | EXM);
            if system.fdc.status() & DIO != 0 {
                system.fdc.read_data();
            } else {
                system.fdc.write_data(0);
            }
            system.tick();
        }
        assert_eq!(result, *system.result(), "{command:02X}");
        // 200 bytes, the CRC, and for the write also the bytes up to the next search.
        let bytes = (system.clocks - start) as f64 / (density.byte_cells() * 8) as f64;
        assert!((201.0..213.0).contains(&bytes), "{command:02X} {bytes}");
    }
}

/// A Read ID that fails reports the ID register, in which the last seek has left its cylinder, in C for unit 0 and in H
/// for unit 1, and the bit of the unit in R (microcode). Kevin Thacker measured both results, that of unit 1 on a
/// µPD765AC-2, after a Read ID on the cylinders 16 to 18, whose IDs have other values of H and N (`fdc_gen`,
/// read_id_unform). A drive that is not ready ends the command with NR (read_id_nr).
#[test]
fn failed_read_id() {
    let mut disk = Disk::unformatted(84);
    for (c, h, n) in [(16, 0, 5), (17, 1, 4), (18, 2, 3)] {
        let sector = Sector { id: Id { c, h, r: 1, n }, ..sector(1, n) };
        disk.tracks[usize::from(c) * 2] = Some(Track::new(Density::Mfm, &[sector]));
    }
    for (unit, results) in [
        (0, [[8, 0, 1, 5], [8, 1, 1, 4], [8, 2, 1, 3]]),
        (1, [[16, 8, 2, 5], [17, 8, 2, 4], [18, 8, 2, 3]]),
    ] {
        let mut system = System::new();
        system.drives.0[1].insert(disk.clone());
        system.drives.0[0].insert(disk.clone());
        system.drives.0[1].set_motor(true);
        system.ready();
        let seek = |system: &mut System, cylinder| {
            system.command(&[0x0F, unit, cylinder]);
            assert_eq!(vec![0x20 | unit, cylinder], system.sense_interrupt());
        };
        for (cylinder, result) in (16..).zip(results) {
            seek(&mut system, cylinder);
            system.command(&[0x4A, unit]);
            assert_eq!([unit, 0x00, 0x00, cylinder], system.result()[..4]);
            seek(&mut system, 8);
            system.command(&[0x4A, unit]);
            assert_eq!([&[0x40 | unit, 0x01, 0x00][..], &result].concat(), system.result());
        }
        system.drives.0[usize::from(unit)].set_motor(false);
        system.command(&[0x4A, unit]);
        assert_eq!([&[0x48 | unit, 0x00, 0x00][..], &results[2]].concat(), system.result());
    }

    // Recalibrate counts its 77 steps down in the same register. Unit 2 has N, and the drive does not need to be ready.
    let mut system = System::new();
    system.ready();
    system.command(&[0x07, 0x00]);
    assert_eq!(vec![0x20, 0], system.sense_interrupt());
    system.command(&[0x0F, 0x02, 9]);
    assert_eq!(vec![0x6A, 0], system.sense_interrupt());
    // Format only sets N, and has the byte that selects the unit and the head in R until it starts.
    system.drives.0[0].set_motor(false);
    for (command, result) in [
        (&[0x4A, 0x00][..], [0x48, 0x00, 0x00, 77, 0, 4, 9]),
        (&[0x4D, 0x00, 1, 16, 0x33, 0xE5], [0x48, 0x00, 0x00, 77, 0, 0, 1]),
    ] {
        system.command(command);
        assert_eq!(result, *system.result(), "{command:02X?}");
    }
}

/// A command that sets the ID register while a drive seeks also changes the target of the seek, which is H for unit 1
/// (microcode). NEC does not allow this (1984 catalog, p. 6-12).
#[test]
fn read_during_seek() {
    let mut system = System::new();
    system.drives.0[1].insert(disk());
    system.drives.0[1].set_motor(true);
    system.ready();
    system.command(&[0x08]);
    assert_eq!(vec![0xC1, 0], system.result());
    system.command(&[0x0F, 0x01, 20]);
    system.run_until(1.0, |system| system.drives.0[1].cylinder() == 3);
    system.command(&[0x46, 0x04, 0, 1, 1, 1, 1, 0x20, 0xFF]);
    assert_eq!(data(0, 1, 1), system.read_execution(None));
    assert_eq!(vec![0x44, 0x80, 0x00, 0, 1, 1, 1], system.result());
    assert_eq!(vec![0x21, 1], system.sense_interrupt());
    assert_eq!(1, system.drives.0[1].cylinder());
}

/// Read ID gives the first ID field that passes under the head.
#[test]
fn read_id() {
    let mut system = System::new();
    system.ready();
    system.command(&[0x4A, 0x00]);
    let result = system.result();
    assert_eq!(&[0x00, 0x00, 0x00, 0, 0], &result[..5]);
    assert!((1..=16).contains(&result[5]));
}
