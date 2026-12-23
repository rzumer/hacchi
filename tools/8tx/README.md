# 8Transfer

Serves a folder of the PC to a program on the PC-8001, for emulators that can connect a serial port over TCP.

```
cargo run --release -p hacchi-8tx -- <folder> [port]
```

It listens on port 8001 by default, and only accepts connections from the same computer. The files of the folder are available to the PC-8001, but not its subfolders.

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
