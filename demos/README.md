# Demos

BASIC programs as tape images and source files. To load one, open the tape image in the cassette recorder, enter `CLOAD"<Program>"`, then press Play.

| File | Program | Description |
|---|---|---|
| `plotter.t88` | `PLOT` | Watanabe WX4671 X-Y plotter demo over parallel cable. Requires the plotter connected to the printer port. In plotter mode, `RUN` draws a demo page. In printer mode, `LLIST -50` writes the first five lines of the program. |
| `multimeter.t88` | `METER` | HP 3438A multimeter demo over IEEE-488. Requires the PC-8011, and the multimeter at address 23. `RUN` displays the readings and a chart of them until STOP is pressed. |
| `pcg.t88` | `BEE` | HAL Laboratory PCG-8100 demo. Requires the PCG-8100 with its switch on. `RUN` defines characters, then draws a flying bee with them while the unit plays a tune with 1 or 3 voices. |
| `8tx.t88` | `8TX` | File transfer over the serial port of the PC-8001 or a channel of the PC-8011. Requires 32 KB of RAM, DISK BASIC with at least 1 file, and [8Transfer](../tools/8tx/README.md) on the PC. `RUN` displays a menu to list the files of the PC and those of the disks, and to copy them. `8tx.asm` is the source of its machine code, for the [sjasmplus](https://github.com/z00m128/sjasmplus) assembler. |
