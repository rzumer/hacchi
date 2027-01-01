# Demos

BASIC programs as tape images and source files. To load one, drop the tape image on the window, enter `CLOAD"<Program>"`, then press Play in the window of the cassette recorder.

| File | Program | Description |
|---|---|---|
| `plotter.t88` | `PLOT` | Watanabe WX4671 X-Y plotter demo over parallel cable. Requires the plotter connected to the printer port. In plotter mode, `RUN` draws a demo page. In printer mode, `LLIST -50` writes the first five lines of the program. |
| `pcg.t88` | `BEE` | HAL Laboratory PCG-8100 demo. Requires the PCG-8100 with its switch on. `RUN` defines characters, then draws a flying bee with them while the unit plays a tune with 1 or 3 voices. |
| `8tx.t88` | `8TX` | File transfer over the serial port of the PC-8001 or a channel of the PC-8011. Requires 32 KB of RAM, DISK BASIC with at least 1 file, and [8Transfer](../tools/8tx/README.md) on the PC. `RUN` displays a menu to list the files of the PC and those of the disks, and to copy them. |
| `midi.t88` | `MIDI` | MIDI recorder for the PC-8001mkII and the PC-8001mkIISR. Requires a PC-8801-10 with a MIDI output, and an input to record. `RUN` prepares a tune, then displays a menu to play it and to record another one from a MIDI keyboard. The space bar stops either. |
| `stereo.t88` | `STEREO` | PC-8801-10 stereo test for the PC-8001mkII and PC-8001mkIISR. Requires a PC-8801-10 with Line out (stereo) output. `RUN` repeats a low tone on the left, a higher tone on the right, then both together. Press Space to stop. |
| `pen.t88` | `PEN` | PC-8045 light pen response test adapted from 鈴木雅晴, [Monthly Micom, January 1981](https://archive.org/details/micom-1981-01), p. 131, program 1. Enable the light pen under Monitor and enter `RUN`. Hold the left mouse button over a bar to choose the text mode, then over the vertical line to calibrate. Draw on the dots. Touch 80 or 40 to change columns, RESTART to recalibrate or EXIT to return to BASIC. |
| `port.t88` | `PORT` | PC-8001mkII PORT test. In Settings under Peripherals, select Micom joystick. It drives port 30h and does not type at the BASIC prompt. `RUN` shows the two input bits and direction. Down reads as idle. Press Space to stop. The circuit was published for the PC-8801mkII in [Monthly Micom, September 1984](https://archive.org/details/micom-1984-09/page/n493/mode/2up), pp. 486-487, figure 3. |
| `ld7000.t88` | `LD7000` | Pioneer LD-7000 remote for N80-BASIC on the PC-8001mkII. [Prepare and load a side](../tools/laserdisc/README.md), then enter `RUN`. Use F to search for a frame, P to play, H to pause, S to stop and Q to exit. |
