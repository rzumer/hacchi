# Telnet bridge

Connects the terminal mode of N-BASIC to a Telnet server, for emulators that can connect a serial port over TCP. The bridge answers the options that the server negotiates, which some servers wait for before they display anything, and converts text between UTF-8 and the character set of the PC-8001.

## Usage

1. Start the bridge with the address of the server, whose port is 23 by default:

   ```
   cargo run --release -p telnet-bridge -- <server>[:port] [port]
   ```

   It listens on port 8001 by default, and only accepts connections from the same computer.

2. Set the serial port of the PC-8001 to 600 baud. N-BASIC loses characters at higher rates.
3. Enter `WIDTH 80,25:CONSOLE 0,25,0,0`, then `TERM A,0,1,0`.
4. Connect the serial port to port 8001. In hacchi, the connection is in the "Serial ports" window.

CTRL+B ends the terminal mode. f.7 turns the display of typed characters on or off: turn it on if they do not appear, and off if they appear twice.

INS DEL sends the DEL character, which most systems use to delete a character, and early versions of Unix to interrupt a program. Both INS DEL and CTRL+C skip the output that is waiting to be displayed.

Characters that the PC-8001 lacks are replaced with similar ones, or with a question mark. Escape sequences are removed, so programs that position the cursor, such as full-screen editors, are not displayed correctly.
