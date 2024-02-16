# Hacchi

WIP Z80 CPU emulator written in Rust, using [DeZ80](https://github.com/rzumer/dez80) for instruction decoding.

Implements all official and unofficial instructions with clock-edge-precise synchronization and passes the Z80 Instruction Exerciser ZEXALL test suite.

Since Z80 CPUs can generally run quite quickly on modern hardware, I sacrificed performance for other quality attributes such as readability, modularity, and testability.

## Testing

Unit tests can be run simply via `cargo test`.

Frank Cringle's ZEXDOC and ZEXALL test suites, as well as Patrik Hak's expanded version ZEXALL2, are implemented as integration tests.
They can be run via `cargo test --release -- --ignored`. To avoid redundantly running both suites at once, append `zexall2` to select the newer version, or `zex_` to select the original suites.

ZEXALL and ZEXDOC share the same test cases, but ZEXDOC only tests the state of documented flags, while ZEXALL also covers undocumented ones.
When running these suites, ZEXALL is run first, and for any test case that fails, we then run its ZEXDOC equivalent to narrow down the root of the error before failing the integration test.
ZEXALL2 lacks a documented variant and splits up some test cases to add more exhaustive checks for the SCF/CCF instructions and their interactions with undocumented flags.

## Benchmarking

Simply run `cargo bench`, which goes through the ZEXALL test suite, benchmarking each test case, with a cap on the number of executed instructions to allow it to run in a reasonable amount of time. Divide the benchmark result by that cap to see how much time is needed to decode and execute a single instruction on average. Since the test suite has a lot of boilerplate for iteration and checking results, it's not a great way to identify bottlenecks on particular instructions, so I hope to replace it with something better eventually.
