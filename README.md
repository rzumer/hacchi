# Hacchi

WIP NEC PC-8001 emulator written in Rust.

## Design

The Z80 CPU core aims for perfect accuracy and precise timing. It was written almost entirely between 2022 and 2024. It is edge-stepped and passes all known Z80 CPU test suites. Behavioral quirks are thoroughly researched and noted in code comments. It uses [DeZ80](https://github.com/rzumer/dez80) for instruction decoding and supports multiple model variants.

Other components are built with AI and follow the same standards: thorough research, perfect accuracy, high resolution, heavy documentation, and performance.

Every chip is emulated separately in a module of its own. They only interact through their pins, as on the real machine:

| Module | Component |
|---|---|
| `calendar` | µPD1990 calendar clock |
| `cpu` | Z80 CPU and its variants |
| `crtc` | µPD3301 CRT controller |
| `dma` | 8257 DMA controller |
| `usart` | 8251 serial interface |
| `memory` | ROM and RAM chips, and their mapping |
| `monitor` | Color monitor |
| `pc8001` | The machine that connects them |
| `printer` | Printer |
| `speaker` | Speaker |
| `tape` | Cassette recorder, and tapes in the T88 and CMT formats |

The machine can run and display N-BASIC, drive the speaker, print, and save and load programs on tapes.

## Usage

The `gui` directory has a graphical interface for the emulator. To run it from the root of the repository:

```
cargo run --release -p hacchi-gui
```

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

N-BASIC is not included either for copyright reasons. To test it on the PC-8001, set the `N_BASIC_ROM` environment variable to the path of a ROM image, and append `n_basic` to the command line.

## Benchmarking

The performance of the whole machine is measured by `cargo bench -- PC-8001`, for the duration of a frame with a full screen of text. It is reported in CPU clock cycles/second.

Single-instruction benchmarks for full fetch-decode-execute cycles can be run with optimizations enabled via `cargo bench`.

Due to the large number of instruction variants and overhead required to stabilize measurements, it's best to filter benchmarks by instruction mnemonic.
The full list of benchmarked instructions is in [benches/benchstream.asm](benches/benchstream.asm).

Benchmarks report throughput in CPU clock cycles/second, but the figures may not be representative of actual performance, as the per-iteration setup in most benchmarks
seems to affects measurements significantly: the `Step/NOP` benchmark does not include this setup step and runs approximately 3-4x faster than the equivalent benchmark
`Fetch-Decode-Execute/NOP`, which does.
