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

Each set of suites above is implemented as a single unit, with the most exhaustive tests running first, and less exhaustive tests running on failure to help narrow errors down more precisely.

They can be run via `cargo test --release -- --ignored`. To avoid running all integration test suites at once, which is redundant and time-consuming, append `zex_`, `zexall2`, or `z80test` to the command line to filter to their respective group.

## Benchmarking

Simply run `cargo bench`, which goes through the ZEXALL test suite, benchmarking each test case, with a cap on the number of executed instructions to allow it to run in a reasonable amount of time. Divide the benchmark result by that cap to see how much time is needed to decode and execute a single instruction on average. Since the test suite has a lot of boilerplate for iteration and checking results, it's not a great way to identify bottlenecks on particular instructions, so I hope to replace it with something better eventually.
