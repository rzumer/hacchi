; The machine code of 8tx.bas, which holds it in DATA lines. It exchanges XMODEM blocks on the serial connector.
; It assembles with sjasmplus.
;
; N-BASIC calls each routine with a string of 128 characters, which holds the data of the block, and gets a number:
; - 0 to 255: the number of the block that was received.
; - Below -1: the control character that was received instead, negated.
; - -1: nothing or a wrong block was received, or STOP is pressed.

DATA    EQU  20H                ; Data of the USART
STATUS  EQU  21H                ; Its status: bit 0 is TxRDY, and bit 1 is RxRDY
KEYS    EQU  09H                ; Row of the keyboard with STOP on bit 0, low when it is pressed
MAKINT  EQU  24H                ; Address of the routine of N-BASIC that returns HL as the result of USR

SOH     EQU  01H

        ORG  0BF00H

CODE    DB   0                  ; The character that RECV sends, or the number of the block that SEND sends

; Sends a character, then receives a block or a control character.
RECV:   CALL STRING
        IN   A,(DATA)           ; Discard a character that was received before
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
        IN   A,(DATA)           ; Discard a character that was received before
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
GET:    LD   HL,0
GET1:   IN   A,(KEYS)
        RRCA
        CCF
        RET  C
        IN   A,(STATUS)
        AND  2
        JR   NZ,GET2
        DEC  HL
        LD   A,H
        OR   L
        JR   NZ,GET1
        SCF
        RET
GET2:   IN   A,(DATA)
        RET

; Sends the character in A.
PUT:    PUSH AF
PUT1:   IN   A,(STATUS)
        RRCA
        JR   NC,PUT1
        POP  AF
        OUT  (DATA),A
        RET
