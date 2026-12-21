# Hacchi

NEC PC-8001 emulator written in Rust, with support for a large part of NEC's PC-8000 line of expansion units and peripherals.

## Supported hardware

| Type | Models |
|---|---|
| Computer | PC-8001 with 16 or 32 KB of RAM, and an optional expansion ROM |
| Expansion units | PC-8033, PC-8011, PC-8012 and PC-8013, including their PROMs, interrupt controller and real-time interrupt |
| Memory | PC-8006 memory packs, and PC-8012-02 RAM cards (up to 128 KB) |
| Disk units | PC-8031, PC-8031-1V, PC-8031-1W and PC-8031-2W, with up to 4 drives |
| Printer | PC-8023, connected to the computer or to the disk unit |
| Monitors | PC-8041 (monochrome), PC-8042 and PC-8043 (color) |

Disks are read from D88 and IMD images and written to D88 images. Tapes are read and written as T88 images, CMT images and WAV recordings.

The PC-8011's serial and parallel ports and the PC-8001's own serial connector are emulated, but cannot be connected to anything yet. The PC-8011's IEEE-488 interface, the PCG-8100 and the PC-8001mkII are not yet supported.

## Design

The Z80 CPU core aims for perfect accuracy and precise timing. It was written almost entirely between 2022 and 2024. It is edge-stepped and passes all known Z80 CPU test suites. Behavioral quirks are thoroughly researched and noted in code comments. It uses [DeZ80](https://github.com/rzumer/dez80) for instruction decoding and supports multiple model variants.

WAIT states and the bus cycles that the display takes through DMA result from the signals of the chips, rather than from estimated delays. The resulting speed is tested against published measurements of the real machine, such as the "nearly 30%" gained by turning the display off (*PC-Techknow 8000*, 1982). The disk unit runs its original firmware on a second emulated CPU, and the monitor has its own oscillators, so that programs that disturb the synchronization distort the picture as they do on a CRT.

The implementation follows schematics, data sheets, NEC's manuals and publications of the time, which are cited in code comments. Wherever there is doubt, they are cross-checked against other reliable sources, and any assumption that remains necessary is noted in the comments.

Every chip is emulated separately in a module of its own. They only interact through their pins, as on the real machine:

| Module | Component |
|---|---|
| `calendar` | µPD1990 calendar clock |
| `cpu` | Z80 CPU and its variants |
| `crtc` | µPD3301 CRT controller |
| `disk` | Floppy disks and drives, and D88 and IMD images |
| `disk_unit` | PC-8031 disk units |
| `dma` | 8257 DMA controller |
| `fdc` | µPD765A floppy disk controller |
| `memory` | ROM and RAM chips, and their mapping |
| `monitor` | Color monitor |
| `pc8001` | PC-8001 main board and expansion units |
| `pic` | µPB8214 interrupt controller |
| `ppi` | 8255 parallel interface |
| `printer` | PC-8023 printer |
| `speaker` | Speaker |
| `tape` | Cassette recorder, and tapes in the T88, CMT and WAV formats |
| `usart` | 8251 serial interface |

## Usage

The `gui` directory has a graphical interface for the emulator. To run it from the root of the repository:

```
cargo run --release -p hacchi-gui
```

It needs images of the ROMs of the machine, N-BASIC (24 KB) and the character generator (2 KB), which can be dropped on the window or chosen in the settings. Disks also need the firmware of the disk unit (2 KB), which is chosen in the settings.

Keys are at the same position as on a Japanese keyboard, regardless of the layout of yours. The Keyboard menu shows the keyboard of the PC-8001 under the picture: its keys can be clicked, and those that are elsewhere on your keyboard, such as STOP, tell where when the pointer is over them.

## Testing

Unit tests can be run simply via `cargo test`, along with `--workspace` to include those of the graphical interface.

So far, the following standard Z80 test suites are included as integration tests:
- Frank Cringle's Z80 Instruction Set Exerciser
    - ZEXDOC
    - ZEXALL
- Patrik Hak's expanded version of ZEXALL
    - ZEXALL2
- Patrik Hak's Zilog Z80 CPU test suite
    - z80docflags
    - z80doc
    - z80flags
    - z80full
- Peter Helcmanovsky's tests for the ZX Spectrum from the [ZXSpectrumNextTests](https://github.com/MrKWatkins/ZXSpectrumNextTests) project, which rely on interrupts
    - Z80BlockInstructionFlags
    - Z80CcfScfOutcomeStability
    - Z80IntSkip
- Mark Woodmass's Z80 test suite, whose expected results come from an NEC CPU, and which operates on the ZX Spectrum ROM (see [tests/woody/readme.txt](tests/woody/readme.txt))
    - Flags
    - MEMPTR

Each set of suites above is implemented as a single unit, with the most exhaustive tests running first, and less exhaustive tests running on failure to help narrow errors down more precisely.

The [SingleStepTests](https://github.com/SingleStepTests/z80) suite is also supported. It tests the full state of the CPU and memory before and after each instruction, with 1000 test cases per opcode. As it is over 1 GB in size, it is included as a submodule, which must be initialized with `git submodule update --init` to run it.

They can be run via `cargo test --release -- --ignored`. To avoid running all integration test suites at once, which is redundant and time-consuming, append `zex_`, `zexall2`, `z80test`, `zx_spectrum_next`, `woody`, or `single_step` to the command line to filter to their respective group.

## Benchmarking

The performance of the whole machine is measured by `cargo bench -- PC-8001`, for the duration of a frame with a full screen of text, alone, with each expansion unit, and with a disk unit. It is reported in CPU clock cycles/second.

Single-instruction benchmarks for full fetch-decode-execute cycles can be run with optimizations enabled via `cargo bench`.

Due to the large number of instruction variants and overhead required to stabilize measurements, it's best to filter benchmarks by instruction mnemonic.
The full list of benchmarked instructions is in [benches/benchstream.asm](benches/benchstream.asm).

Benchmarks report throughput in CPU clock cycles/second, but the figures may not be representative of actual performance, as the per-iteration setup in most benchmarks
seems to affects measurements significantly: the `Step/NOP` benchmark does not include this setup step and runs approximately 3-4x faster than the equivalent benchmark
`Fetch-Decode-Execute/NOP`, which does.
