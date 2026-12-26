//! Tests of the connection of a plotter to the machine.

use super::expansion::{pc8011, PC8011};
use super::n_basic::{boot, run_frames, type_text};
use super::ports::{run, WAIT};
use super::*;
use hacchi::clock::{period, MILLISECOND};
use hacchi::cpu::register::SingleRegisterType;
use hacchi::pc8001::{ParallelInputs, PlotterPort};
use hacchi::plotter::{Mode, Point, Stroke, Wx4671};
use hacchi::printer::Pc8023;
#[cfg(feature = "state")]
use test_case::test_case;

/// Returns a program that sends the commands to draw a line of 3 mm and back to a plotter. The last terminator has no
/// effect, but the plotter only reads it once it has drawn both lines, which ends the program. `status` is the port
/// whose bit 0 is its BUSY signal, `data` the port of the data lines, and `strobe` the port of STROBE, with the values
/// that make it low and high.
fn program(status: u8, data: u8, strobe: u8, [low, high]: [u8; 2]) -> Vec<u8> {
    #[rustfmt::skip]
    let mut program = vec![
        0x21, 0x1A, 0x00,       // LD HL, 0x001A
        0xDB, status,           // IN A, (status)
        0x0F,                   // RRCA
        0x38, 0xFB,             // JR C, -5
        0x7E,                   // LD A, (HL)
        0xB7,                   // OR A
        0x28, 0x0D,             // JR Z, +13
        0xD3, data,             // OUT (data), A
        0x3E, low,              // LD A, low
        0xD3, strobe,           // OUT (strobe), A
        0x3E, high,             // LD A, high
        0xD3, strobe,           // OUT (strobe), A
        0x23,                   // INC HL
        0x18, 0xEA,             // JR -22
        HALT,
    ];
    assert_eq!(0x1A, program.len());
    program.extend(b"D30,0\nD\n\n\0");
    program
}

/// Returns the strokes that [`program`] draws.
fn strokes() -> [Stroke; 2] {
    let ends = [Point { x: 0, y: 0 }, Point { x: 30, y: 0 }];
    [Stroke { start: ends[0], end: ends[1] }, Stroke { start: ends[1], end: ends[0] }]
}

/// A plotter can take the place of the printer, and the other way around. The end of the strobe signal is what makes it
/// read a byte.
#[test]
fn printer_port() {
    let mut machine = machine(&program(0x40, 0x10, 0x40, [0x00, 0x01]));
    machine.connect_printer(Pc8023::new(Default::default()));
    machine.connect_plotter(PlotterPort::Printer, Default::default());
    assert!(machine.printer().is_none() && machine.disconnect_printer().is_none());
    assert_eq!(Some(PlotterPort::Printer), machine.plotter_port());
    run_until_halt(&mut machine);
    assert_eq!(strokes()[..], machine.plotter().unwrap().take_output());

    machine.connect_printer(Pc8023::new(Default::default()));
    assert!(machine.plotter().is_none() && machine.disconnect_plotter().is_none());
    assert!(machine.printer().is_some());
}

/// A plotter on the parallel port of a PC-8011 receives the data of port B1 and the strobe of bit 0 of port B3, and its
/// BUSY signal is bit 0 of port B0. It leaves the other inputs as they are, and gives bit 0 back once it is
/// disconnected.
#[test]
fn parallel_port() {
    let mut machine = machine_with_expansion(&program(0xB0, 0xB1, 0xB3, [0x01, 0x00]), PC8011);
    machine.connect_plotter(PlotterPort::Pc8011, Default::default());
    assert_eq!(Some(PlotterPort::Pc8011), machine.plotter_port());
    run_until_halt(&mut machine);
    assert_eq!(strokes()[..], machine.plotter().unwrap().take_output());

    let mut machine = machine_with_expansion(&[0xDB, 0xB0, 0xDB, 0xB0, HALT], PC8011); // IN A, (0xB0); IN A, (0xB0)
    let inputs = ParallelInputs { data: 0x5B, ..ParallelInputs::default() };
    pc8011(&mut machine).set_parallel_inputs(inputs);
    machine.connect_plotter(PlotterPort::Pc8011, Default::default());
    machine.step();
    assert_eq!(0x5A, machine.cpu().registers[SingleRegisterType::A]);
    machine.disconnect_plotter().unwrap();
    assert_eq!(0x5B, run(&mut machine));
}

/// A read of port B0 gives the state of BUSY when the CPU takes the data, on the last of the 26 clock edges of the
/// instruction, and not at the beginning of the cycle.
#[test]
fn busy_during_read() {
    for (busy_edges, expected) in [(25, 0xFE), (26, 0xFF)] {
        let mut machine = machine_with_expansion(&[0xDB, 0xB0, HALT], PC8011); // IN A, (0xB0)
        machine.connect_plotter(PlotterPort::Pc8011, Default::default());
        // BUSY lasts for 1 ms from the rising edge of STROBE.
        let plotter = machine.plotter().unwrap();
        plotter.advance(0, b'D', true);
        plotter.advance(0, b'D', false);
        let clock_edge = period(2 * CPU_FREQUENCY, 1);
        plotter.advance(MILLISECOND - busy_edges * clock_edge, b'D', false);
        machine.step();
        assert_eq!(expected, machine.cpu().registers[SingleRegisterType::A]);
    }
}

/// The machine has a single plotter, which can only be connected to the ports that the machine has.
#[test]
fn single_plotter() {
    let mut machine = machine_with_expansion(&[HALT], PC8011);
    for port in [PlotterPort::Printer, PlotterPort::Pc8011, PlotterPort::Printer] {
        machine.connect_plotter(port, Default::default());
        assert_eq!(Some(port), machine.plotter_port());
    }
    assert!(machine.disconnect_plotter().is_some());
    assert!(machine.plotter().is_none() && machine.plotter_port().is_none());

    let mut machine = self::machine(&[HALT]);
    machine.connect_plotter(PlotterPort::Pc8011, Default::default());
    assert!(machine.plotter().is_none() && machine.plotter_port().is_none());
}

/// A plotter goes on when the machine is turned off and on. It does not take the high level of STROBE on a machine that
/// starts for the beginning of a strobe, which would end the command that it has received in part.
#[test]
fn plotter_with_its_own_power() {
    // The programs leave STROBE low, and begin once the plotter would have read a code.
    let send = |bytes: &[u8]| {
        let strobes = bytes.iter().flat_map(|byte| {
            [&out(0xB1, *byte)[..], &out(0xB3, 0x00), &WAIT, &out(0xB3, 0x01)].concat()
        });
        WAIT.into_iter().chain(out(0xB3, 0x01)).chain(strobes).chain([HALT]).collect::<Vec<_>>()
    };

    let mut machine = machine_with_expansion(&send(b"D3"), PC8011);
    machine.connect_plotter(PlotterPort::Pc8011, Default::default());
    run_until_halt(&mut machine);
    let plotter = machine.disconnect_plotter().unwrap();

    let mut machine = machine_with_expansion(&send(b"0,0\n"), PC8011);
    machine.connect_plotter(PlotterPort::Pc8011, plotter);
    run_frames(&mut machine, 60);
    assert_eq!(strokes()[..1], machine.plotter().unwrap().take_output());
}

/// `LPRINT` sends commands to the plotter in place of the printer. BASIC puts a space before the numbers and another
/// one after them.
#[ignore]
#[test]
fn n_basic_plotter() {
    let mut machine = boot();
    machine.connect_plotter(PlotterPort::Printer, Default::default());
    // The codes are those of D and I. The machine types letters in lower case, which are not commands.
    type_text(&mut machine, "lprint chr$(68);6*7;\",\";30:lprint chr$(73);\"-42,0\"\n");
    run_frames(&mut machine, 60);

    let plotter = machine.plotter().unwrap();
    assert!(!plotter.is_alarm_lit());
    let points = [(0, 0), (42, 30), (0, 30)].map(|(x, y)| Point { x, y });
    let strokes = points.windows(2).map(|ends| Stroke { start: ends[0], end: ends[1] });
    assert_eq!(strokes.collect::<Vec<_>>(), plotter.take_output());
}

/// `LLIST` writes a program in printer mode, with a line of text for each of its lines.
#[ignore]
#[test]
fn n_basic_listing() {
    let mut machine = boot();
    machine.connect_plotter(PlotterPort::Printer, Wx4671::new(Mode::Printer));
    type_text(&mut machine, "10 end\n20 end\nllist\n");
    run_frames(&mut machine, 60 * 30);

    let plotter = machine.plotter().unwrap();
    assert!(!plotter.is_alarm_lit());
    // The first line is at 250 mm, and the next ones are 10 mm apart.
    let line = |stroke: &Stroke| (2500 + 99 - stroke.start.y) / 100;
    let lines: Vec<_> = plotter.take_output().iter().map(line).collect();
    assert!(lines.is_sorted());
    assert_eq!(Some(&1), lines.last());
    assert_eq!(Point { x: 200, y: 2300 }, plotter.pen_position());
}

/// The plotter is part of the state of the machine, along with the stroke that it is drawing.
#[cfg(feature = "state")]
#[test_case(PlotterPort::Printer)]
#[test_case(PlotterPort::Pc8011)]
fn state(port: PlotterPort) {
    use hacchi::clock::SECOND;

    let mut machine = machine_with_expansion(&[HALT], PC8011);
    machine.connect_plotter(port, Default::default());
    let plotter = machine.plotter().unwrap();
    for code in *b"D2000,100\n" {
        plotter.advance(MILLISECOND, code, true);
        plotter.advance(MILLISECOND, code, false);
    }
    plotter.advance(SECOND, 0, false);
    let stroke = plotter.current_stroke();
    assert!(stroke.is_some());

    let mut other = machine_with_expansion(&[HALT], PC8011);
    assert_eq!(Ok(()), other.load_state(&machine.save_state()));
    assert_eq!(Some(port), other.plotter_port());
    assert_eq!(stroke, other.plotter().unwrap().current_stroke());
}
