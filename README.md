# Hacchi

WIP Z80 CPU emulator written in Rust, using [DeZ80](https://github.com/rzumer/dez80) for instruction decoding.

Implements all official and unofficial instructions with clock-edge-precise synchronization and passes the Z80 Instruction Exerciser ZEXALL test suite.

Since Z80 CPUs can generally run quite quickly on modern hardware, I sacrificed performance for other quality attributes such as readability, modularity, and testability.

## Testing

Unit tests can be run simply via `cargo test`.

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

The [SingleStepTests](https://github.com/SingleStepTests/z80) suite is also supported. It tests the full state of the CPU and memory before and after each instruction, with 1000 test cases per opcode, but it is too large to include here. To run it, clone its repository and set the `SINGLE_STEP_TESTS` environment variable to the path of its `v1` directory.

They can be run via `cargo test --release -- --ignored`. To avoid running all integration test suites at once, which is redundant and time-consuming, append `zex_`, `zexall2`, `z80test`, `zx_spectrum_next`, `woody`, or `single_step` to the command line to filter to their respective group.

## Benchmarking

Single-instruction benchmarks for full fetch-decode-execute cycles can be run with optimizations enabled via `cargo bench`.

Due to the large number of instruction variants and overhead required to stabilize measurements, it's best to filter benchmarks by instruction mnemonic.
The full list of benchmarked instructions is in [benches/benchstream.asm](benches/benchstream.asm).

Benchmarks report throughput in CPU clock cycles/second, but the figures may not be representative of actual performance, as the per-iteration setup in most benchmarks
seems to affects measurements significantly: the `Step/NOP` benchmark does not include this setup step and runs approximately 3-4x faster than the equivalent benchmark
`Fetch-Decode-Execute/NOP`, which does.
