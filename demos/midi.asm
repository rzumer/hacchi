; The machine code of midi.bas, which holds it in DATA lines. It records and plays the notes of a PC-8801-10.
; It assembles with sjasmplus.
;
; It follows the recorder of 高見敦 (I/O, September 1988, p. 111), which also stores each byte with the time before it.
;
; A recording is a sequence of bytes, each preceded by the number of ticks since the previous one. It ends with a number
; of 0. A tick takes 396 clock cycles, or about 0.14 ms with those that the display takes.

KEYS    EQU  09H                ; Row of the keyboard with the space bar on bit 6, low when it is pressed
DATA    EQU  0C2H               ; The ports of the USART. Bit 0 of the status is TxRDY, bit 1 RxRDY
STATUS  EQU  0C3H

FIRST   EQU  0A100H             ; The recording, and the high byte of the address where it must end
LIMIT   EQU  0E5H

        ORG  0A000H

RECORD: CALL SETUP
        LD   DE,0
RECORD1:INC  DE
        LD   A,D
        OR   E
        JR   NZ,RECORD2
        DEC  DE                 ; The longest time is 65,535 ticks, or about 9 seconds
RECORD2:LD   B,22
        CALL TICK
        JR   Z,FINISH
        IN   A,(STATUS)
        AND  2
        JR   Z,RECORD1
        IN   A,(DATA)
        CP   0F8H               ; The clock and the active sensing of a keyboard would only fill the memory
        JR   NC,RECORD1
        LD   (HL),E
        INC  HL
        LD   (HL),D
        INC  HL
        LD   (HL),A
        INC  HL
        LD   DE,0
        LD   A,H
        CP   LIMIT
        JR   C,RECORD1
FINISH: LD   (HL),0
        INC  HL
        LD   (HL),0
        JR   SILENCE

PLAY:   CALL SETUP
PLAY1:  LD   E,(HL)
        INC  HL
        LD   D,(HL)
        INC  HL
        LD   A,D
        OR   E
        JR   Z,SILENCE
PLAY2:  LD   B,24               ; With the NOP, a tick takes as long as in RECORD
        NOP
        CALL TICK
        JR   Z,SILENCE
        DEC  DE
        LD   A,D
        OR   E
        JR   NZ,PLAY2
        LD   A,(HL)
        INC  HL
        CALL SEND
        JR   PLAY1

; Sends the message "All Notes Off" on each channel.
SILENCE:LD   C,0B0H
SILENCE1:LD  A,C
        CALL SEND
        LD   A,7BH
        CALL SEND
        XOR  A
        CALL SEND
        INC  C
        LD   A,C
        CP   0C0H
        JR   NZ,SILENCE1
        EI
        RET

SEND:   PUSH AF
SEND1:  IN   A,(STATUS)
        RRA
        JR   NC,SEND1
        POP  AF
        OUT  (DATA),A
        RET

; Waits for the rest of a tick, and returns Z if the space bar is pressed.
TICK:   DJNZ TICK
        IN   A,(KEYS)
        AND  40H
        RET

; Sets the USART up, and has HL point to the recording.
SETUP:  DI
        LD   HL,COMMANDS
        LD   BC,600H+STATUS
        OTIR
        IN   A,(DATA)           ; A byte that arrived earlier
        LD   HL,FIRST
        RET

; A reset, then 8 data bits, no parity, 1 stop bit, a clock factor of 16, and both directions enabled.
COMMANDS:DB  0,0,0,40H,4EH,15H
