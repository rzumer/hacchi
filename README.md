# Hacchi

WIP Z80 CPU emulator written in Rust, using [DeZ80](https://github.com/rzumer/dez80) for instruction decoding.

Implements all official and unofficial instructions and passes the Z80 Instruction Exerciser ZEXALL test suite.

Timing is inaccurate and instruction-stepped, and interrupts are not yet implemented. Attempting to improve timing to T-cycle accuracy while keeping the code clean and readable has stalled progress, but who knows what the future may bring...

Since Z80 CPUs can generally run quite quickly on modern hardware, I sacrificed performance for other quality attributes such as readability, modularity, and testability. Even with instruction stepping it is fairly slow to run, so this may change if I succeed in reducing CPU tick size.

## Testing

Unit tests can be run simply via `cargo test`.

Frank Cringle's ZEXDOC and ZEXALL test suites are implemented as integration tests, and can be run via `cargo test --release -- --ignored exerciser`. By default, the test suites don't output much useful information to determine what operation has failed, so I listed each test case and jump to them directly for ease of debugging. ZEXALL and ZEXDOC share the same test cases, but ZEXDOC only iterates through documented instructions, while ZEXALL also covers undocumented opcodes. Since we aim to implement all opcodes, including the undocumented ones, ZEXALL is run first, and for any test case that fails, we then run its ZEXDOC equivalent to narrow down the root of the error before failing the integration test.

## Benchmarking

For evidence of just how slow instruction decoding and execution is right now, simply run `cargo bench`, which goes through the ZEXALL test suite, benchmarking each test case, with a cap on the number of executed instructions to allow it to run in a reasonable amount of time. Divide the benchmark result by that cap to see how much time is needed to decode and execute a single instruction on average. Since the test suite has a lot of boilerplate for iteration and checking results, it's not a great way to identify bottlenecks on particular instructions, so I hope to replace it with something better eventually.
