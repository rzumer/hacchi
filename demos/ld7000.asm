; Wired remote control for a Pioneer LD-7000 on the PC-8001mkII PORT.
; Assemble with pyz80 --obj=ld7000.bin ld7000.asm. BASIC puts a command at 0A100h.
; Protocol based on Monthly ASCII, March 1984, pp. 123-124 and 141.
        ORG 40960
        DI
        PUSH HL
        PUSH DE
        PUSH BC
        LD A,64
        OUT (64),A
        CALL packet
        LD D,20
        CALL delay
        CALL packet
        LD D,180
        CALL delay
        LD BC,0
poll:   IN A,(48)
        AND 128
        JR NZ,done
        DEC BC
        LD A,B
        OR C
        JR NZ,poll
done:   POP BC
        POP DE
        POP HL
        EI
        RET

packet: LD D,16
        CALL low
        LD D,8
        CALL high
        LD A,168
        CALL pair
        LD A,(41216)
        CALL pair
        LD D,1
        CALL low
        LD A,64
        OUT (64),A
        RET

; Send a byte followed by its complement, least significant bit first.
pair:   PUSH AF
        CALL send
        POP AF
        CPL
send:   LD C,A
        LD E,8
bitloop:LD D,1
        CALL low
        LD D,1
        SRL C
        JR NC,shortbit
        LD D,3
shortbit:CALL high
        DEC E
        JR NZ,bitloop
        RET

low:    XOR A
        OUT (64),A
        JR delay
high:   LD A,64
        OUT (64),A
; D units of about half a millisecond each before display DMA.
delay:  LD B,128
loop:   DJNZ loop
        DEC D
        JR NZ,delay
        RET
