//! Tests of the 8255A through its registers and pins, according to Intel's data sheet (1979 Peripheral Design Handbook,
//! pp. 1-52 to 1-72) and to the assumptions that the documentation of the module lists.

use hacchi::ppi::{Access, Port, PortOutputs, I8255};

const PORT_A: u8 = 0;
const PORT_B: u8 = 1;
const PORT_C: u8 = 2;
const CONTROL: u8 = 3;

/// The bus while the chip is not selected.
const IDLE: Access = Access { address: 0, data: 0, is_read: false, is_write: false };

/// Returns the state of the bus while a register is read.
fn reading(address: u8) -> Access {
    Access { address, is_read: true, ..IDLE }
}

/// Returns the state of the bus while a register is written.
fn writing(address: u8, data: u8) -> Access {
    Access { address, data, is_write: true, ..IDLE }
}

/// Reads a register from start to end.
fn read(chip: &mut I8255, address: u8) -> Option<u8> {
    chip.follow_bus(reading(address), IDLE);
    let value = chip.read(address);
    chip.follow_bus(IDLE, reading(address));
    value
}

/// Writes a register from start to end.
fn write(chip: &mut I8255, address: u8, data: u8) {
    chip.follow_bus(writing(address, data), IDLE);
    chip.follow_bus(IDLE, writing(address, data));
}

fn floating() -> PortOutputs {
    PortOutputs { levels: 0, driven: 0 }
}

#[test]
fn reset() {
    let mut chip = I8255::default();
    write(&mut chip, CONTROL, 0x80);
    write(&mut chip, PORT_A, 0x12);
    chip.reset();

    // Every port is an input, whose pins are read as they are.
    for port in [Port::A, Port::B, Port::C] {
        assert_eq!(floating(), chip.outputs(port));
        chip.set_inputs(port, 0x5A);
    }
    for address in [PORT_A, PORT_B, PORT_C] {
        assert_eq!(Some(0x5A), read(&mut chip, address));
    }
}

#[test]
fn control_register_is_not_readable() {
    let mut chip = I8255::default();
    assert_eq!(None, read(&mut chip, CONTROL));
}

/// The mode of the disk port of the PC-8001: port A and the lower half of port C are inputs, port B and the upper half
/// of port C are outputs.
#[test]
fn mode_0() {
    let mut chip = I8255::default();
    write(&mut chip, CONTROL, 0x91);
    assert_eq!(PortOutputs { levels: 0, driven: 0xFF }, chip.outputs(Port::B));
    assert_eq!(PortOutputs { levels: 0, driven: 0xF0 }, chip.outputs(Port::C));

    write(&mut chip, PORT_B, 0xA5);
    assert_eq!(PortOutputs { levels: 0xA5, driven: 0xFF }, chip.outputs(Port::B));
    // Reading an output returns its latch.
    assert_eq!(Some(0xA5), read(&mut chip, PORT_B));

    // Inputs are not latched.
    chip.set_inputs(Port::A, 0x3C);
    chip.follow_bus(reading(PORT_A), IDLE);
    assert_eq!(Some(0x3C), chip.read(PORT_A));
    chip.set_inputs(Port::A, 0xC3);
    assert_eq!(Some(0xC3), chip.read(PORT_A));
    chip.follow_bus(IDLE, reading(PORT_A));

    // Each half of port C reads its latch or its pins.
    chip.set_inputs(Port::C, 0xFA);
    write(&mut chip, PORT_C, 0x95);
    assert_eq!(Some(0x9A), read(&mut chip, PORT_C));
    assert_eq!(0x90, chip.outputs(Port::C).levels);
}

#[test]
fn bit_set_reset() {
    let mut chip = I8255::default();
    write(&mut chip, CONTROL, 0x91);
    write(&mut chip, CONTROL, 0x0F);
    write(&mut chip, CONTROL, 0x09);
    // Bit 7, then bit 4.
    assert_eq!(0x90, chip.outputs(Port::C).levels);
    write(&mut chip, CONTROL, 0x0E);
    assert_eq!(0x10, chip.outputs(Port::C).levels);
}

#[test]
fn mode_set_clears_outputs() {
    let mut chip = I8255::default();
    write(&mut chip, CONTROL, 0x80);
    write(&mut chip, PORT_A, 0xFF);
    write(&mut chip, PORT_C, 0xFF);
    write(&mut chip, CONTROL, 0x80);
    assert_eq!(PortOutputs { levels: 0, driven: 0xFF }, chip.outputs(Port::A));
    assert_eq!(PortOutputs { levels: 0, driven: 0xFF }, chip.outputs(Port::C));
}

const STB_A: u8 = 1 << 4;
const IBF_A: u8 = 1 << 5;
const INTR_A: u8 = 1 << 3;
const ACK_A: u8 = 1 << 6;
const OBF_A: u8 = 1 << 7;

#[test]
fn mode_1_input() {
    let mut chip = I8255::default();
    // Group A in mode 1 with port A as an input, and the rest of port C as outputs.
    write(&mut chip, CONTROL, 0xB0);
    assert_eq!(PortOutputs { levels: 0, driven: 0xEF }, chip.outputs(Port::C));
    // INTE is set through bit 4.
    write(&mut chip, CONTROL, 0x09);

    // STB loads the input latch and sets IBF.
    chip.set_inputs(Port::A, 0x42);
    chip.set_inputs(Port::C, !STB_A);
    assert_eq!(IBF_A, chip.outputs(Port::C).levels & (IBF_A | INTR_A));
    chip.set_inputs(Port::A, 0x24);
    chip.set_inputs(Port::C, 0xFF);
    chip.set_inputs(Port::A, 0x99);
    // INTR follows the rising edge of STB.
    assert_eq!(IBF_A | INTR_A, chip.outputs(Port::C).levels & (IBF_A | INTR_A));
    // The status shows INTE in place of STB.
    assert_eq!(Some(IBF_A | INTR_A | STB_A), read(&mut chip, PORT_C).map(|value| value & 0x38));

    // RD resets INTR when it begins, and IBF when it ends.
    chip.follow_bus(reading(PORT_A), IDLE);
    assert_eq!(IBF_A, chip.outputs(Port::C).levels & (IBF_A | INTR_A));
    assert_eq!(Some(0x24), chip.read(PORT_A));
    chip.follow_bus(IDLE, reading(PORT_A));
    assert_eq!(0, chip.outputs(Port::C).levels & (IBF_A | INTR_A));
}

#[test]
fn mode_1_input_without_interrupts() {
    let mut chip = I8255::default();
    write(&mut chip, CONTROL, 0xB0);
    chip.set_inputs(Port::C, !STB_A);
    chip.set_inputs(Port::C, 0xFF);
    assert_eq!(IBF_A, chip.outputs(Port::C).levels & (IBF_A | INTR_A));

    // Enabling interrupts afterwards activates INTR at once.
    write(&mut chip, CONTROL, 0x09);
    assert_eq!(IBF_A | INTR_A, chip.outputs(Port::C).levels & (IBF_A | INTR_A));
}

#[test]
fn mode_1_output() {
    let mut chip = I8255::default();
    // Group A in mode 1 with port A as an output, and the rest of port C as inputs.
    write(&mut chip, CONTROL, 0xA9);
    write(&mut chip, CONTROL, 0x0D);
    chip.set_inputs(Port::C, 0xFF);
    // OBF is inactive, so INTR is active until the first write.
    assert_eq!(OBF_A | INTR_A, chip.outputs(Port::C).levels & (OBF_A | INTR_A));

    // The falling edge of WR resets INTR, and the rising edge sets OBF.
    chip.follow_bus(writing(PORT_A, 0x77), IDLE);
    assert_eq!(OBF_A, chip.outputs(Port::C).levels & (OBF_A | INTR_A));
    chip.follow_bus(IDLE, writing(PORT_A, 0x77));
    assert_eq!(PortOutputs { levels: 0x77, driven: 0xFF }, chip.outputs(Port::A));
    assert_eq!(0, chip.outputs(Port::C).levels & (OBF_A | INTR_A));

    // ACK resets OBF, and INTR follows its rising edge.
    chip.set_inputs(Port::C, !ACK_A);
    assert_eq!(OBF_A, chip.outputs(Port::C).levels & (OBF_A | INTR_A));
    chip.set_inputs(Port::C, 0xFF);
    assert_eq!(OBF_A | INTR_A, chip.outputs(Port::C).levels & (OBF_A | INTR_A));
}

#[test]
fn mode_2() {
    let mut chip = I8255::default();
    write(&mut chip, CONTROL, 0xC0);
    chip.set_inputs(Port::C, 0xFF);
    // Port A only drives its pins while ACK is low.
    write(&mut chip, PORT_A, 0x55);
    assert_eq!(floating(), chip.outputs(Port::A));
    chip.set_inputs(Port::C, !ACK_A);
    assert_eq!(PortOutputs { levels: 0x55, driven: 0xFF }, chip.outputs(Port::A));
    chip.set_inputs(Port::C, 0xFF);
    assert_eq!(floating(), chip.outputs(Port::A));

    // Reads return the input latch, which is separate from the output latch.
    chip.set_inputs(Port::A, 0x66);
    chip.set_inputs(Port::C, !STB_A);
    chip.set_inputs(Port::C, 0xFF);
    assert_eq!(Some(0x66), read(&mut chip, PORT_A));

    // The handshake takes the upper 5 bits of port C, and group B the rest.
    assert_eq!(0xF8 & !(STB_A | ACK_A) | 0x07, chip.outputs(Port::C).driven);
}

/// Both directions of mode 2 share INTR, but each one has an INTE flip-flop.
#[test]
fn mode_2_handshakes() {
    let mut chip = I8255::default();
    let handshake = |chip: &I8255| chip.outputs(Port::C).levels & (OBF_A | IBF_A | INTR_A);
    write(&mut chip, CONTROL, 0xC0);
    chip.set_inputs(Port::C, 0xFF);
    // The INTE of the input is set through bit 4.
    write(&mut chip, CONTROL, 0x09);
    assert_eq!(OBF_A, handshake(&chip));
    write(&mut chip, PORT_A, 0x55);
    assert_eq!(0, handshake(&chip));

    chip.set_inputs(Port::C, !STB_A);
    chip.set_inputs(Port::C, 0xFF);
    assert_eq!(IBF_A | INTR_A, handshake(&chip));
    read(&mut chip, PORT_A);
    assert_eq!(0, handshake(&chip));

    chip.set_inputs(Port::C, !ACK_A);
    chip.set_inputs(Port::C, 0xFF);
    assert_eq!(OBF_A, handshake(&chip));
    // The INTE of the output is set through bit 6.
    write(&mut chip, CONTROL, 0x0D);
    assert_eq!(OBF_A | INTR_A, handshake(&chip));
}

#[test]
fn group_b_mode_1_input() {
    let mut chip = I8255::default();
    // Group B in mode 1 with port B as an input, and group A in mode 0 with port C as inputs.
    write(&mut chip, CONTROL, 0x9F);
    write(&mut chip, CONTROL, 0x05);
    chip.set_inputs(Port::B, 0x81);
    chip.set_inputs(Port::C, !0x04);
    chip.set_inputs(Port::C, 0xFF);
    assert_eq!(PortOutputs { levels: 0x03, driven: 0x03 }, chip.outputs(Port::C));
    assert_eq!(Some(0x81), read(&mut chip, PORT_B));
    assert_eq!(0, chip.outputs(Port::C).levels);
}

#[test]
fn group_b_mode_1_output() {
    let mut chip = I8255::default();
    // Group B in mode 1 with port B as an output, and group A in mode 0 with port C as inputs.
    write(&mut chip, CONTROL, 0x9D);
    write(&mut chip, CONTROL, 0x05);
    chip.set_inputs(Port::C, 0xFF);
    // OBF is bit 1 and INTR bit 0.
    assert_eq!(PortOutputs { levels: 0x03, driven: 0x03 }, chip.outputs(Port::C));

    write(&mut chip, PORT_B, 0x3C);
    assert_eq!(PortOutputs { levels: 0x3C, driven: 0xFF }, chip.outputs(Port::B));
    assert_eq!(0, chip.outputs(Port::C).levels);
    // ACK is bit 2.
    chip.set_inputs(Port::C, !0x04);
    assert_eq!(0x02, chip.outputs(Port::C).levels);
    chip.set_inputs(Port::C, 0xFF);
    assert_eq!(0x03, chip.outputs(Port::C).levels);
}
