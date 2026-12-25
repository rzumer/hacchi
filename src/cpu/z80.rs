//! Runs the instructions of a [`Core`] along with the clock.

use super::*;
#[cfg(feature = "state")]
use bus::Received;
use std::{
    cell::Cell,
    ops::{Deref, DerefMut},
};

/// A Z80 CPU.
///
/// It runs whole instructions with [`Self::step`], or a single edge of the clock with [`Self::clock_edge`], for a
/// machine that advances other components in between. Both go through the same edges.
///
/// To stop between two edges, the future of the instruction has to be kept until the next one. It owns the [`Core`] in
/// the meantime, so the registers are only available between two instructions. Accessing them while the CPU
/// [is running](Self::is_running) an instruction panics.
///
/// The progress of a future cannot be saved. However, an instruction only depends on the state that the core has when
/// it begins, and on what it receives at the end of each machine cycle, so these are kept. An instruction that begins
/// again from the same state and receives the same inputs gets to the same point, which lets the state be saved between
/// any two edges.
pub struct Z80 {
    // The core shares the pins and the bus interface. The CPU needs them on every clock edge, including while an
    // instruction owns the core.
    pub pins: Rc<PinSet>, // Also shared with other components of the system
    bus: Rc<BusInterface>,
    /// The core, unless an instruction is running.
    core: Option<Box<Core>>,
    /// Passes the core to `execution` at the beginning of an instruction, and back at the end.
    exchange: Rc<Cell<Option<Box<Core>>>>,
    /// The future that runs one instruction after another.
    execution: Pin<Box<dyn Future<Output = ()>>>,
    /// The state of the core at the beginning of the current instruction, but for its pins and its bus interface, which
    /// are shared and up to date.
    #[cfg(feature = "state")]
    start: Core,
    /// What the current instruction has received since it began.
    #[cfg(feature = "state")]
    received: Vec<Received>,
}

impl Default for Z80 {
    fn default() -> Self {
        Self::new(Core::default())
    }
}

/// Gives access to the registers between two instructions.
impl Deref for Z80 {
    type Target = Core;

    fn deref(&self) -> &Core {
        self.core.as_ref().expect("the CPU should not be running an instruction")
    }
}

impl DerefMut for Z80 {
    fn deref_mut(&mut self) -> &mut Core {
        self.core.as_mut().expect("the CPU should not be running an instruction")
    }
}

impl Z80 {
    /// Returns a CPU that goes on from the state of a core, which must be between two instructions.
    fn new(core: Core) -> Self {
        let exchange = Rc::default();
        Self {
            pins: core.pins.clone(),
            bus: core.bus.clone(),
            #[cfg(feature = "state")]
            start: Core { bus: core.bus.clone(), pins: core.pins.clone(), ..Core::default() },
            #[cfg(feature = "state")]
            received: Vec::new(),
            core: Some(Box::new(core)),
            execution: Box::pin(Self::run(Rc::clone(&exchange))),
            exchange,
        }
    }

    /// Runs instructions one after another. The future is suspended once more in between, after it has given the core
    /// back.
    async fn run(exchange: Rc<Cell<Option<Box<Core>>>>) {
        loop {
            let mut core = exchange.take().expect("an instruction should begin with the core");
            core.run_operation().await;
            exchange.set(Some(core));
            bus::suspend().await;
        }
    }

    /// Returns whether the CPU is running an instruction, as opposed to being between two of them.
    pub fn is_running(&self) -> bool {
        self.core.is_none()
    }

    /// Runs a single instruction or interrupt response to completion, or a reset from start to end if the RESET line is
    /// activated. The CPU must be between two instructions.
    ///
    /// The given function is called after every clock edge, so that other devices can react to the outputs of the CPU
    /// and drive its inputs, which are sampled on the following edges. At a minimum, it should respond to memory
    /// accesses.
    pub fn step(&mut self, mut on_clock_edge: impl FnMut(&PinSet)) {
        let core = self.core.as_mut().expect("the CPU should not be running an instruction");
        loop {
            // The instruction ends here, so its future does not have to be kept in `execution`, which would be slower.
            drive(&self.bus, &self.pins, pin!(core.run_operation()), &mut on_clock_edge);
            if !self.bus.is_resetting() {
                break;
            }
        }
    }

    /// Goes through the next edge of the clock, which is a rising one at the beginning of an instruction. The rest of
    /// the machine must then react to the outputs of the CPU, and drive the inputs that it samples on the following
    /// edge.
    #[inline]
    pub fn clock_edge(&mut self) {
        if !self.is_running() {
            self.begin_instruction();
        }
        self.pins.clk.set(!self.pins.clk.get());
        if self.bus.clock_edge(&self.pins) {
            self.resume();
        }
    }

    /// Begins the next instruction, up to its first machine cycle.
    fn begin_instruction(&mut self) {
        let core = self.core.take();
        #[cfg(feature = "state")]
        {
            self.start.copy_state(core.as_ref().expect("no instruction should be running"));
            self.received.clear();
        }
        self.exchange.set(core);
        self.poll();
    }

    /// Resumes the current instruction at the end of a machine cycle.
    fn resume(&mut self) {
        #[cfg(feature = "state")]
        self.received.push(self.bus.received());
        self.poll();
    }

    fn poll(&mut self) {
        // The future is resumed as needed, so it does not have to be woken up.
        let _ = self.execution.as_mut().poll(&mut Context::from_waker(Waker::noop()));
        self.core = self.exchange.take();
    }
}

#[cfg(feature = "state")]
impl serde::Serialize for Z80 {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match &self.core {
            Some(core) => (core, None::<&Vec<Received>>).serialize(serializer),
            None => (&self.start, Some(&self.received)).serialize(serializer),
        }
    }
}

#[cfg(feature = "state")]
impl<'de> serde::Deserialize<'de> for Z80 {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let (core, received) = <(Core, Option<Vec<Received>>)>::deserialize(deserializer)?;
        let mut cpu = Self::new(core);
        if let Some(received) = received {
            // The instruction leaves the pins alone, but it uses the bus interface to get to the same point. The
            // machine cycle that was in progress is set aside in the meantime.
            let bus = BusInterface::clone(&cpu.bus);
            cpu.bus.reset();
            cpu.begin_instruction();
            for received in received {
                cpu.bus.receive(received);
                cpu.resume();
            }
            cpu.bus.copy_from(&bus);
        }
        Ok(cpu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns a number that looks random but only depends on the seed.
    fn random(seed: u64) -> u64 {
        let seed = (seed ^ seed >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let seed = (seed ^ seed >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
        seed ^ seed >> 31
    }

    /// Returns a memory that is filled with random instructions, among which EI and HALT are more frequent.
    fn random_memory() -> Vec<u8> {
        let byte = |address| match random(address) >> 8 & 0x1F {
            0..3 => 0xFB,
            3 => 0x76,
            _ => random(address) as u8,
        };
        (0..0x10000).map(byte).collect()
    }

    /// Reacts to the outputs of the CPU after an edge, and drives its inputs at random.
    fn update(pins: &PinSet, memory: &mut [u8], edge: u64) {
        let address = usize::from(pins.address.get());
        if pins.mreq.get() && pins.wr.get() {
            memory[address] = pins.data.get();
        } else if pins.rd.get() || pins.iorq.get() {
            let is_memory = pins.mreq.get();
            pins.data.set(if is_memory { memory[address] } else { random(edge) as u8 });
        }

        // Each input is active for one span of a few edges out of many.
        let is_active = |seed: u64, length: u64, odds: u64| {
            random((edge / length) << 8 | seed).is_multiple_of(odds)
        };
        pins.wait.set(is_active(1, 4, 8));
        pins.int.set(is_active(2, 40, 8));
        pins.nmi.set(is_active(3, 10, 100));
        pins.busrq.set(is_active(4, 30, 20));
        // RESET is also released for a few edges at a time, and may be activated again before the reset is over.
        pins.reset.set(is_active(5, 60, 100) && !is_active(6, 3, 8));
    }

    fn levels(pins: &PinSet) -> (Outputs, bool, bool, bool) {
        let outputs = Outputs::from(pins);
        (outputs, pins.rfsh.get(), pins.halt.get(), pins.clk.get())
    }

    /// Single edges are the same as those of whole instructions.
    #[test]
    fn same_edges_as_step() {
        const EDGES: u64 = 200_000;
        let mut expected = Vec::new();
        let (mut cpu, mut memory) = (Z80::default(), random_memory());
        while (expected.len() as u64) < EDGES {
            cpu.step(|pins| {
                expected.push(levels(pins));
                update(pins, &mut memory, expected.len() as u64);
            });
        }

        let (mut cpu, mut memory) = (Z80::default(), random_memory());
        for edge in 0..EDGES {
            cpu.clock_edge();
            assert_eq!(expected[edge as usize], levels(&cpu.pins), "edge {edge}");
            update(&cpu.pins, &mut memory, edge + 1);
        }
    }

    /// The state can be saved after any edge, and a CPU that is restored from it goes on in the same way.
    #[cfg(feature = "state")]
    #[test]
    fn restore_after_any_edge() {
        const EDGES: u64 = 60_000;
        let state = |cpu: &Z80| postcard::to_stdvec(cpu).unwrap();
        let (mut cpu, mut memory) = (Z80::default(), random_memory());
        // The CPUs restored earlier, which are checked again after a few instructions.
        let mut others = std::collections::VecDeque::<Z80>::new();
        for edge in 1..=EDGES {
            let saved = state(&cpu);
            let other: Z80 = postcard::from_bytes(&saved).unwrap();
            assert!(saved == state(&other), "edge {edge}");
            others.push_back(other);

            // The other CPUs do not have a memory of their own, but would ask for the same accesses.
            for other in &mut others {
                other.clock_edge();
            }
            cpu.clock_edge();
            let outputs = Outputs::from(&*cpu.pins);
            for other in &others {
                assert_eq!(outputs, Outputs::from(&*other.pins), "edge {edge}");
            }
            update(&cpu.pins, &mut memory, edge);
            for other in &others {
                other.pins.data.set(cpu.pins.data.get());
                other.pins.wait.set(cpu.pins.wait.get());
                other.pins.int.set(cpu.pins.int.get());
                other.pins.nmi.set(cpu.pins.nmi.get());
                other.pins.busrq.set(cpu.pins.busrq.get());
                other.pins.reset.set(cpu.pins.reset.get());
            }
            if others.len() > 60 {
                let other = others.pop_front().unwrap();
                assert!(state(&cpu) == state(&other), "edge {edge}");
            }
        }
    }
}
