# Demos

BASIC programs as tape images and source files. To load one, drop the tape image on the window, enter `CLOAD"<Program>"`, then press Play in the window of the cassette recorder.

| File | Program | Description |
|---|---|---|
| `plotter.t88` | `PLOT` | Watanabe WX4671 X-Y plotter demo over parallel cable. Requires the plotter connected to the printer port. In plotter mode, `RUN` draws a demo page. In printer mode, `LLIST -50` writes the first five lines of the program. |
| `pcg.t88` | `BEE` | HAL Laboratory PCG-8100 demo. Requires the PCG-8100 with its switch on. `RUN` defines characters, then draws a flying bee with them while the unit plays a tune with 1 or 3 voices. |
| `8tx.t88` | `8TX` | File transfer over the serial port of the PC-8001 or a channel of the PC-8011. Requires 32 KB of RAM, DISK BASIC with at least 1 file, and [8Transfer](../tools/8tx/README.md) on the PC. `RUN` displays a menu to list the files of the PC and those of the disks, and to copy them. |
| `midi.t88` | `MIDI` | MIDI recorder for the PC-8001mkII and the PC-8001mkIISR. Requires a PC-8801-10 with a MIDI output, and an input to record. `RUN` prepares a tune, then displays a menu to play it and to record another one from a MIDI keyboard. The space bar stops either. |
| `stereo.t88` | `STEREO` | PC-8801-10 stereo test for the PC-8001mkII and PC-8001mkIISR. Requires a PC-8801-10 with Line out (stereo) output. `RUN` repeats a low tone on the left, a higher tone on the right, then both together. Press Space to stop. |
| `pen.t88` | `PEN` | PC-8045 light pen drawing demo. Requires the light pen, which is connected from the Monitor menu. After `RUN`, hold a mouse button on the bar to calibrate the pen, then draw on the grid. The top row chooses the character to draw with, where the grid itself erases. CLEAR starts again and END returns to BASIC. |
