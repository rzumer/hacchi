# 8Transfer

Copies files between a folder of the PC and the disks of the PC-8001, for emulators that can connect a serial port over TCP. The application serves the folder, and the demo program [`8TX`](../../demos/README.md) runs in DISK BASIC, where all the copies are started. It can also connect the terminal mode of N-BASIC to a [Telnet server](#telnet).

## Usage

1. Serve a folder:

   ```
   cargo run --release -p hacchi-8tx -- <folder> [port]
   ```

   It listens on port 8001 by default, and only accepts connections from the same computer. The files of the folder are available to the PC-8001, but not its subfolders.

2. Set the serial port of the PC-8001 to 4800 baud, and connect it to port 8001. In hacchi, the rate is in the settings, and the connection in the "Serial ports" window. The transfer works at any rate, but 300 baud is 16 times slower. A channel of the PC-8011 can be connected instead, and is then selected from the menu of `8TX`.
3. Start DISK BASIC with at least 1 file, on a machine with 32 KB of RAM. Load `demos/8tx.t88` with `CLOAD"8TX"`, then enter `RUN`.

`8TX` can be saved to a system disk or to a data disk. For drive 2, enter `MOUNT 2:SAVE"2:8TX"` before running it, then `MOUNT 2:RUN"2:8TX"` the next time. If the system disk has the program `setinf.o`, it can make DISK BASIC start `8TX` by itself: answer `1` for the number of files, and `MOUNT 1:RUN"1:8TX"` for the text.

A file of the PC can be entered by its name, or by its number once the files were listed. A file of a disk is entered as in DISK BASIC, with the number of its drive if it is not the first one, such as `2:NAME.BAS`. STOP ends the program at any time.

`8TX` only mounts a disk while it uses it, so that disks can be changed at its menu. They have to be mounted again with `MOUNT` after it ends.

To copy a BASIC program between a disk and a tape, use `LOAD` and `CSAVE`, or `CLOAD` and `SAVE`.

Files are copied without any conversion:

- BASIC programs keep the format that they were saved in. A listing that is written on the PC must have Windows line ends (CR LF).
- The files of a disk consist of records of 256 bytes. The last one is completed as DISK BASIC does for sequential files, with the character 1Ah and zeros, which are removed from the copies on the PC.

## Telnet

The terminal mode of N-BASIC can be connected to a Telnet server, such as a BBS or a computer emulated by [SIMH](https://simh.trailing-edge.com). The server needs no configuration for the PC-8001. SIMH makes the console of the computer available to any Telnet client with `set console telnet=<port>`.

1. Start the application with the address of the server, whose port is 23 by default:

   ```
   cargo run --release -p hacchi-8tx -- --telnet <server>[:port] [port]
   ```

2. Set the serial port of the PC-8001 to 600 baud. N-BASIC loses characters at higher rates.
3. Enter `WIDTH 80,25:CONSOLE 0,25,0,0`, then `TERM A,0,1,0`, and connect the serial port to port 8001.

CTRL+B ends the terminal mode. f.7 turns the display of typed characters on or off: turn it on if they do not appear, and off if they appear twice.

INS DEL sends the DEL character, which most systems use to delete a character, and early versions of Unix to interrupt a program. Both INS DEL and CTRL+C skip the output that is waiting to be displayed.

Characters that the PC-8001 lacks are replaced with similar ones, or with a question mark. Escape sequences are removed, so programs that position the cursor, such as full-screen editors, are not displayed correctly.

## Protocol

The PC-8001 sends requests, and data goes in either direction in the blocks of XMODEM: SOH (01h), the number of the block, its complement, 128 bytes of data, and the low byte of their sum. The receiver answers a block with ACK (06h), or NAK (15h) to get it again. EOT (04h) ends the data, and CAN (18h) cancels the transfer.

A request is a block with the number 0, which follows a CAN that ends any interrupted transfer. Once it is acknowledged, the PC-8001 sends NAK to receive the answer, which is another block 0. Both contain text in the character set of the PC-8001 that ends with a zero. The blocks of data that follow are numbered from 1, and the number after 255 is 0.

| Request | Answer |
|---|---|
| `L` | `+`, then the list of the files as text |
| `G` and the name of a file, or its number in the last list | `+`, or `*` for a BASIC program in binary format, then the number of records, a comma, and a suitable name for the disk. The data of the file follows |
| `P` and a name | `+` if the PC is ready to receive the file from block 1, or `?` if it exists |
| `R` and a name | As for `P`, but the file replaces the one that exists |

An answer that starts with `-` is an error message.
