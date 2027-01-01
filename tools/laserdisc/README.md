# Pioneer LD-7000

This adapter connects a PC-8001mkII to a player with one NTSC CAV side. It uses the two signals in [Monthly ASCII, March 1984, pp. 123–124](https://archive.org/details/ascii-1984-03-8/page/n124/mode/2up). The article demonstrates a PC-8801mkII. The [PC-8001mkII manual, table 13.7](https://archive.org/details/PC8001mk-II-users-manual/page/n211/mode/1up) gives the corresponding signals on its general-purpose connector. Use on physical PC-8001mkII hardware is unconfirmed.

## Try it with a numbered side

Run these commands from the repository root. Preparation needs Python 3, FFmpeg with drawtext, and ffprobe. The emulator needs none of these at runtime.

```sh
python tools/laserdisc/prepare.py target/calibration --calibration
cargo run --release -p hacchi-gui --features laserdisc
```

1. In Settings, choose the PC-8001mkII and N80-BASIC. Under Peripherals, enable the cassette recorder and select Pioneer LD-7000 for the PORT connector.
2. Open **Peripherals → Show the LD-7000…** and choose **Load side…**. Select `target/calibration/side.ld`. The output stays black until a command arrives.
3. Drop [ld7000.t88](../../demos/ld7000.t88) on the main window, enter `CLOAD"LD7000"`, start the recorder and enter `RUN` after loading.
4. With the main window focused, press **F**, enter **121** and press Return. The display should show frame 121. Press **P** to play, **H** to pause or **S** to stop. **Q** exits the remote.

The side lasts 300 frames, with a click alternating between speakers every 30 frames. Video and sound follow emulated time. To restore a saved state, first load the same prepared side. The state stores the player and the side identifier. Keep the prepared files together and unchanged.

## Prepare a capture

A Domesday Duplicator `.ldf` contains RF samples. Decode it externally with [ld-decode](https://happycube.github.io/ld-decode/technical/file-formats/) and export a constant-rate video with aligned audio. Check the original vertical blanking interval (VBI) frame numbers against the exported pictures. A recording can include spin-up, lead-in or missing pictures.

```sh
python tools/laserdisc/prepare.py target/side-a --source decoded.mkv --offset 0
```

Replace 0 with the **zero-based picture index of CAV frame 1**. The tool takes consecutive pictures at 30000/1001 Hz, or every other picture at 60000/1001 Hz starting with the selected field phase. Verify alignment at several known frame addresses. A constant offset cannot correct dropped pictures, edits or variable frame rates. Use `--frames N` to trim lead-out, `--audio N` to select an audio stream starting at zero, or `--silent` to omit audio. Choose a new output directory for each conversion.

Each directory contains one JPEG per frame starting at `00001.jpg`, optional stereo signed 16-bit little-endian PCM at 48 kHz in `audio.pcm`, and `side.ld`. The manifest records a format tag, the frame count and a CRC-32 of the ordered JPEG and PCM bytes. Hacchi trusts that identifier when loading a state. A full side can require several gigabytes and tens of thousands of files.

## Scope

The [Z80 driver](../../demos/ld7000.asm) generates the pulse sequence described on [p. 141](https://archive.org/details/ascii-1984-03-8/page/n142/mode/1up). UOP1 carries the commands and UIP2 returns active-low acknowledgement. The receiver accepts frame searches, play, pause and stop. Pulse tolerances, repeated-button handling, the 50 ms acknowledgement and the fixed 500 ms seek are estimates. The player displays a separate video output. Chapter and marker commands, field-accurate interlacing, genlock and the PSI-8120 overlay are outside this implementation.
