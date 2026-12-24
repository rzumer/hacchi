; The machine code of 8tx.bas, which holds it in DATA lines. It exchanges XMODEM blocks through a serial port.
; It assembles with sjasmplus.
;
; N-BASIC calls each routine with a string of 128 characters, which holds the data of the block, and gets a number:
; - 0 to 255: the number of the block that was received.
; - Below -1: the control character that was received instead, negated.
; - -1: nothing or a wrong block was received, or STOP is pressed.

KEYS    EQU  09H                ; Row of the keyboard with STOP on bit 0, low when it is pressed
MAKINT  EQU  24H                ; Address of the routine of N-BASIC that returns HL as the result of USR

SOH     EQU  01H

        ORG  0BF00H

CODE    DB   0                  ; The character that RECV sends, or the number of the block that SEND sends
PORT    DW   21H                ; The status port of the USART, which follows its data port. Bit 0 is TxRDY, bit 1 RxRDY

; Sends a character, then receives a block or a control character.
RECV:   CALL STRING
        LD   A,(CODE)
        CALL PUT
        CALL WAIT
        JR   C,FAIL
        CP   SOH
        JR   NZ,CONTROL
        CALL GET                ; The number of the block, and its complement
        JR   C,FAIL
        LD   (CODE),A
        LD   C,A
        CALL GET
        JR   C,FAIL
        CPL
        CP   C
        JR   NZ,FAIL
        LD   BC,8000H           ; 128 characters, and their sum in C
RECV1:  CALL GET
        JR   C,FAIL
        LD   (DE),A
        INC  DE
        ADD  A,C
        LD   C,A
        DJNZ RECV1
        CALL GET
        JR   C,FAIL
        CP   C
        JR   NZ,FAIL
        LD   A,(CODE)
        LD   L,A
        LD   H,0
        JR   RETURN

; Sends a block, then receives a control character.
SEND:   CALL STRING
        LD   A,SOH
        CALL PUT
        LD   A,(CODE)
        CALL PUT
        CPL
        CALL PUT
        LD   BC,8000H           ; 128 characters, and their sum in C
SEND1:  LD   A,(DE)
        INC  DE
        CALL PUT
        ADD  A,C
        LD   C,A
        DJNZ SEND1
        CALL PUT
        CALL WAIT
        JR   C,FAIL
CONTROL:
        NEG
        LD   L,A
        LD   H,0FFH
RETURN: PUSH HL
        LD   HL,(MAKINT)
        EX   (SP),HL
        RET

; Waits until the line is silent, so that the rest of a wrong block is not taken for the next one.
FAIL:   CALL GET
        JR   NC,FAIL
        LD   HL,-1
        JR   RETURN

; Returns the address of the characters of the string of USR in DE, from its descriptor at DE.
STRING: EX   DE,HL
        INC  HL
        LD   E,(HL)
        INC  HL
        LD   D,(HL)
        RET

; Receives the first character of an answer in A within about 6 seconds, or sets the carry flag.
WAIT:   LD   B,3
WAIT1:  CALL GET
        RET  NC
        DJNZ WAIT1
        RET

; Receives a character in A within about 2 seconds, or sets the carry flag. STOP ends the wait.
GET:    PUSH BC
        LD   BC,(PORT)
        LD   HL,0
GET1:   IN   A,(KEYS)
        RRCA
        CCF
        JR   C,GET3
        IN   A,(C)
        AND  2
        JR   NZ,GET2
        DEC  HL
        LD   A,H
        OR   L
        JR   NZ,GET1
        SCF
        JR   GET3
GET2:   DEC  C
        IN   A,(C)
GET3:   POP  BC
        RET

; Sends the character in A, and discards one that was received before.
PUT:    PUSH BC
        PUSH AF
        LD   BC,(PORT)
PUT1:   IN   A,(C)
        RRCA
        JR   NC,PUT1
        POP  AF
        DEC  C
        OUT  (C),A
        IN   B,(C)
        POP  BC
        RET
