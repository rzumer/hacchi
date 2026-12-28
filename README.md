# Hacchi

<img src="gui/icon.svg" alt="Hacchi icon" width="96" align="right">

NEC PC-8001, PC-8001mkII and PC-8001mkIISR emulator written in Rust, with support for a large part of NEC's PC-8000 line of expansion units and peripherals.

## Supported hardware

| Type | Models |
|---|---|
| Computers | PC-8001 with 16 or 32 KB of RAM, and PC-8001mkII and PC-8001mkIISR with an optional kanji ROM, each with an optional expansion ROM |
| Expansion units of the PC-8001 | PC-8033, PC-8011, PC-8012 and PC-8013, including their PROMs, interrupt controller and real-time interrupt |
| Memory | PC-8006 memory packs, and PC-8012-02 and PC-8801-02 RAM cards (up to 608 KB) |
| Disk units | PC-8031, PC-8031-1V, PC-8031-1W, PC-8031-2W and PC-80S31, with up to 4 drives |
| Printers | PC-8023 and PC-8023A-C, connected to the computer or to the disk unit |
| Plotter | Watanabe WX4671, connected to the computer or to the parallel port of the PC-8011 |
| Character generator | HAL Laboratory PCG-8100, with 1 or 3 voices, and PCG-8200 |
| Sound boards | HAL Laboratory GSX-8800, and PC-8801-10 without its MIDI interface |
| Joystick | Digital joystick for the PORT connector of the PC-8001mkIISR, controlled with a game controller |
| Monitors | PC-8041 (monochrome), PC-8042 and PC-8043 (color) |

Disks are read from D88, HFE, IMD and SCP (flux) images, and tapes from T88, CSW and CMT images and WAV recordings. They are saved as SCP and CSW images, and can be exported as D88 and T88 images.

The serial ports of the PC-8011 and the computer's own serial connector can be connected to other programs over TCP. The slots of the PC-8001mkII only support RAM cards, sound boards and the PCG-8200 for now, and that of the PC-8001mkIISR only RAM cards and sound boards. The general-purpose connector of the PC-8001mkII is not yet supported, nor is the keyboard of the PC-8801mkII on the PORT connector of the PC-8001mkIISR.

## Design

The Z80 CPU core aims for perfect accuracy and precise timing. It was written almost entirely between 2022 and 2024. It is edge-stepped and passes all known Z80 CPU test suites. Behavioral quirks are thoroughly researched and noted in code comments. It uses [DeZ80](https://github.com/rzumer/dez80) for instruction decoding and supports multiple model variants.

WAIT states and the bus cycles that the display takes through DMA result from the signals of the chips, rather than from estimated delays. The resulting speed is tested against published measurements of the real machine, such as the "nearly 30%" gained by turning the display off (*PC-Techknow 8000*, 1982). The disk unit runs its original firmware on a second emulated CPU, and the monitor has its own oscillators, so that programs that disturb the synchronization distort the picture as they do on a CRT.

The implementation follows schematics, data sheets, NEC's manuals and publications of the time, which are cited in code comments. Wherever there is doubt, they are cross-checked against other reliable sources, and any assumption that remains necessary is noted in the comments.

Every chip is emulated separately in a module of its own. They only interact through their pins, as on the real machine:

| Module | Component |
|---|---|
| `calendar` | µPD1990 calendar clock |
| `clock` | Global clock and scheduler |
| `cpu` | Z80 CPU and its variants |
| `crtc` | µPD3301 CRT controller |
| `disk` | Floppy disks and drives, and D88, HFE, IMD and SCP images |
| `disk_unit` | PC-8031 disk units |
| `dma` | 8257 DMA controller |
| `fdc` | µPD765A floppy disk controller |
| `fm` | YM2203 FM sound chip |
| `ieee488` | Lines of the IEEE-488 bus |
| `monitor` | Color monitor |
| `pc8001` | PC-8001, PC-8001mkII and PC-8001mkIISR main boards, and expansion units |
| `pcg` | PCG-8100 and PCG-8200 programmable character generators |
| `pic` | µPB8214 interrupt controller |
| `pit` | 8253 interval timer |
| `plotter` | WX4671 pen plotter |
| `ppi` | 8255 parallel interface |
| `printer` | PC-8023 and PC-8023A-C printers |
| `psg` | AY-3-8910 sound generator |
| `serial` | Link that connects a serial port to the host |
| `sound_board` | GSX-8800 and PC-8801-10 sound boards |
| `speaker` | Speaker |
| `tape` | Cassette recorder, and tapes in the T88, CSW, CMT and WAV formats |
| `usart` | 8251 serial interface |

## Usage

The `gui` directory has a graphical interface for the emulator. To run it from the root of the repository:

```
cargo run --release -p hacchi-gui
```

It needs images of the ROMs of the machine, N-BASIC (24 KB, or its three chips of 8 KB) and the character generator (2 KB), which can be dropped on the window or imported in the settings. The PC-8001mkII needs its own ROM (32 KB) instead of N-BASIC, which holds both N80-BASIC and N-BASIC. The PC-8001mkIISR needs its own version of this ROM, the ROM of N80SR-BASIC (40 KB), and its character generator (4 KB). Disks also need the firmware of the disk unit (2 KB). There can be several versions of each ROM, such as those of N-BASIC and that of the PC-8001BE, and the settings have a list to choose one for each model and disk unit.

Imported files are copied to a library, next to the settings (`%APPDATA%\Hacchi` on Windows). It has the ROM images in the `ROMs` folder, disks as compressed SCP images (`.scp.gz`) in `Disks`, and tapes as CSW images in `Tapes`. Disks and tapes that are dropped on the window are imported and inserted, and the Library window of the Machine menu manages them. The original files are never changed.

Keys are at the same position as on a Japanese keyboard, regardless of the layout of yours. The Keyboard menu shows the keyboard of the machine under the picture, and its keys can be clicked. The layout window of this menu shows which of your keys stand for those of the machine, such as STOP, and can change them.

The `demos` directory has [programs](demos/README.md) that demonstrate some of its features.

The `tools` directory has applications that connect to a serial port of the machine:

- [8Transfer](tools/8tx/README.md) copies files between a folder of the host and the disks of the machine.
- The [Telnet bridge](tools/telnet-bridge/README.md) connects the terminal mode of N-BASIC to a Telnet server.

## Testing

Unit tests can be run simply via `cargo test`, along with `--workspace` to include those of the graphical interface.

So far, the following standard Z80 test suites are included as integration tests:
- Frank Cringle's Z80 Instruction Set Exerciser
    - ZEXDOC
    - ZEXALL
- Patrik Rak's expanded version of ZEXALL
    - ZEXALL2
- Patrik Rak's Zilog Z80 CPU test suite
    - z80docflags
    - z80doc
    - z80flags
    - z80full
    - z80ccf
    - z80ccfscr
    - z80memptr
- Peter Helcmanovsky's tests for the ZX Spectrum from the [ZXSpectrumNextTests](https://github.com/MrKWatkins/ZXSpectrumNextTests) project, which rely on interrupts
    - Z80BlockInstructionFlags
    - Z80CcfScfOutcomeStability
    - Z80IntSkip
- Mark Woodmass's Z80 test suite, whose expected results come from an NEC CPU, and which operates on the ZX Spectrum ROM (see [tests/woody/readme.txt](tests/woody/readme.txt))
    - Flags
    - MEMPTR

Each set of suites above is implemented as a single unit, with the most exhaustive tests running first, and less exhaustive tests running on failure to help narrow errors down more precisely.

The [SingleStepTests](https://github.com/SingleStepTests/z80) suite is also supported. It tests the full state of the CPU and memory before and after each instruction, with 1000 test cases per opcode. As it is over 1 GB in size, it is included as a submodule, which must be initialized with `git submodule update --init` to run it.

Each group can be run via `cargo test --release --test <group> -- --ignored`, where `<group>` is `exerciser` (ZEXDOC and ZEXALL), `zexall2`, `z80test`, `zx_spectrum_next_tests`, `woody`, or `single_step`. The other ignored tests need images of ROMs and disks, whose paths are taken from environment variables.

## Benchmarking

Benchmarks are run with optimizations enabled via `cargo bench`, and report throughput in CPU clock cycles/second:

- `cargo bench -- PC-8001` measures the whole machine for the duration of a frame with a full screen of text: alone, with each expansion unit, with a disk unit, and with a tape.
- `cargo bench -- CPU` measures the CPU by itself, with short programs that each cover a kind of instruction.
