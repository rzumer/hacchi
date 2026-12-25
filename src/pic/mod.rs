//! An emulator of the Intel 8214 priority interrupt control unit, and of its NEC equivalent the µPB8214.
//!
//! Comments refer to the following documents by the name of their author:
//! - Intel, "8214 Priority Interrupt Control Unit", 8080 Microcomputer Systems User's Manual, September 1975,
//!   p. 5-153 to 5-162. Its logic diagram is the reference here (p. 5-153).
//! - NEC, "µPB8214", 1981 Microcomputer Catalog, p. 553 to 559, which has the same diagram, and which the PC-8011B
//!   Expansion Unit Reference Manual reprints (appendix C).
//!
//! The chip compares the highest of 8 requests, R0 to R7 where R7 is the highest, with a current status that software
//! writes, and asks for an interrupt for one clock period if the request is higher. Its signals, active low unless
//! stated otherwise, are:
//! - R0 to R7, the requests.
//! - B0 to B2 and SGS (Status Group Select), the current status, which the chip loads while ECS (Enable Current Status)
//!   is low. Its 3 bits are the complement of those of B0 to B2. SGS high disables the comparison, so that any request
//!   is accepted.
//! - CLK, whose rising edge loads the INT flip-flop, and INTE (Interrupt Enable), active high, which lets it be set.
//! - INT, the request for an interrupt, which is an open collector output, so that the INT outputs of several chips
//!   can be joined.
//! - A0 to A2, the complement of the number of the highest request, which ELR (Enable Level Read) enables. They are open
//!   collector outputs as well.
//! - ETLG (Enable This Level Group), active high, which enables the chip, and ENLG (Enable Next Level Group), active
//!   high, which enables the next one in a cascade when this one has no request and does not compare.
//!
//! The logic diagram has the following parts, which this follows gate by gate:
//! - A latch keeps the requests, and is open until the INT DIS flip-flop is set. "Note that the latch does not store
//!   inactive requests. In order for a request to be monitored by the 8214 it must remain present until it has been
//!   serviced." (Intel, p. 5-155).
//! - The INT flip-flop is set by a rising edge of CLK while there is a request, ETLG is high, the request is higher
//!   than the current status or the comparison is disabled, INT DIS is clear and INTE is high.
//! - The INT line sets the INT DIS flip-flop, which the rising edge of ECS clears. INT therefore lasts a single clock
//!   period, and the chip asks for no other interrupt until its current status is written again. As the line is
//!   joined between chips, an interrupt from any of them disables all of them (NEC, p. 556).
//!
//! NEC's text says that SGS low disables the comparison (p. 557), and Intel's does not say which level does (p. 5-155).
//! In both diagrams, it is the high level, through the inverting input and output of the current status register.
//! 月刊マイコン says the same of the PC-8011 (June 1981, p. 122 and 123), whose data bits go straight to B0 to B2 and SGS
//! as in Intel's typical circuits (p. 5-157 and 5-158). NEC's text also requires ELR to be low for an interrupt
//! (p. 556), whereas in both diagrams it only enables A0 to A2, as Intel's text says (p. 5-156).
//!
//! The chip has no reset input, so its state is unknown at power-on. It is taken to have its interrupts disabled until
//! software writes its current status.

/// An Intel 8214 or NEC µPB8214.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub struct I8214 {
    /// The requests in the latch, bit n for Rn.
    requests: u8,
    /// The current status, the complement of B0 to B2.
    status: u8,
    /// Whether the comparison is disabled, the level of SGS when it was loaded.
    is_comparison_disabled: bool,
    /// The INT DIS flip-flop.
    is_disabled: bool,
    /// The INT flip-flop, which drives INT, and its D input.
    interrupt: bool,
    next_interrupt: bool,
    /// Whether ECS was active and the level of CLK, for their edges.
    ecs: bool,
    clock: bool,
}

impl Default for I8214 {
    fn default() -> Self {
        Self {
            requests: 0,
            status: 0,
            is_comparison_disabled: false,
            is_disabled: true,
            interrupt: false,
            next_interrupt: false,
            ecs: false,
            clock: false,
        }
    }
}

/// The inputs of the chip other than CLK, with the levels of the pins of the current status, and the others active when
/// `true`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Inputs {
    /// R0 to R7, bit n for Rn.
    pub requests: u8,
    /// The levels of B0 to B2 in bits 0 to 2, and of SGS in bit 3.
    pub status: u8,
    /// Enable Current Status, which loads the current status register.
    pub ecs: bool,
    /// The INT line, which the INT outputs of several chips can share.
    pub int: bool,
    /// Interrupt Enable, which lets the chip ask for interrupts.
    pub inte: bool,
    /// Enable Level Read, which enables A0 to A2.
    pub elr: bool,
    /// Enable This Level Group, which enables the chip in a cascade.
    pub etlg: bool,
}

/// The outputs of the chip other than INT.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outputs {
    /// The levels of A0 to A2, which are those of the complement of the highest request when they are enabled, and high
    /// otherwise, as nothing pulls them low.
    pub level: u8,
    /// Enable Next Level Group, which enables the next chip of a cascade.
    pub enlg: bool,
}

impl I8214 {
    /// Changes the level of CLK, and returns whether the chip activates INT.
    ///
    /// The INT flip-flop only takes the inputs that were there up to 110 ns before a rising edge (Intel, p. 5-161).
    /// Those that change along with the edge are for the next one, and go to [`Self::update`] afterwards.
    pub fn set_clock(&mut self, clock: bool) -> bool {
        if clock && !self.clock {
            self.interrupt = self.next_interrupt;
        }
        self.clock = clock;
        self.interrupt
    }

    /// Updates the chip after a change of its other inputs or of the INT line.
    pub fn update(&mut self, inputs: &Inputs) -> Outputs {
        // The register is transparent while ECS is active.
        if inputs.ecs {
            self.status = !inputs.status & 0b0111;
            self.is_comparison_disabled = inputs.status & 0b1000 != 0;
        }
        // The end of ECS has no effect on INT DIS while the INT line holds it set.
        if inputs.int {
            self.is_disabled = true;
        } else if self.ecs && !inputs.ecs {
            self.is_disabled = false;
        }
        self.ecs = inputs.ecs;
        if !self.is_disabled {
            self.requests = inputs.requests;
        }

        let highest = self.requests.checked_ilog2().map(|request| request as u8);
        let is_accepted =
            highest.is_some_and(|request| self.is_comparison_disabled || request > self.status);
        self.next_interrupt = is_accepted && inputs.etlg && !self.is_disabled && inputs.inte;
        Outputs {
            level: match highest {
                Some(request) if inputs.elr && inputs.etlg => !request & 0b0111,
                _ => 0b0111,
            },
            enlg: inputs.etlg && highest.is_none() && self.is_comparison_disabled,
        }
    }

    /// Returns whether [`Self::update`] has no effect for as long as the chip gets no request and its current status is
    /// not written.
    pub fn is_idle(&self) -> bool {
        self.requests == 0 && !self.interrupt && !self.ecs
    }
}
