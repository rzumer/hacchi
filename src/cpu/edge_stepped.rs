//! A Z80 that runs one edge of its clock at a time.

use super::*;
#[cfg(feature = "state")]
use bus::Received;
use std::cell::{Ref, RefCell};
use std::rc::Rc;

/// A [`Z80`] that runs one edge of its clock at a time, for a machine where it takes turns with something else.
///
/// [`Z80::step`] goes through the same edges, but only returns at the end of an instruction. To stop between two edges,
/// the future of the instruction has to be kept until the next one. It borrows the CPU, which therefore cannot hold it,
/// so this type owns both.
///
/// The progress of a future cannot be saved. However, an instruction only depends on the state that the CPU has when it
/// begins, and on what it receives at the end of each machine cycle, so these are kept. An instruction that begins
/// again from the same state and receives the same things gets to the same point, which lets the state be saved between
/// any two edges.
pub struct EdgeSteppedZ80 {
    /// The CPU, which is borrowed while it runs an instruction.
    cpu: Rc<RefCell<Z80>>,
    bus: Rc<BusInterface>,
    pins: Rc<PinSet>,
    /// The future that runs one instruction after another.
    execution: Pin<Box<dyn Future<Output = ()>>>,
    /// Whether an instruction is running.
    is_running: bool,
    /// The state of the CPU at the beginning of the current instruction, but for its pins and its bus interface, which
    /// are shared and up to date.
    #[cfg(feature = "state")]
    start: Z80,
    /// What the current instruction has received since it began.
    #[cfg(feature = "state")]
    received: Vec<Received>,
}

impl EdgeSteppedZ80 {
    /// Returns a processor that goes on from the state of a CPU, which must be between two instructions.
    pub fn new(cpu: Z80) -> Self {
        let (bus, pins) = (cpu.bus.clone(), cpu.pins.clone());
        #[cfg(feature = "state")]
        let start = Z80 { bus: bus.clone(), pins: pins.clone(), ..Z80::default() };
        let cpu = Rc::new(RefCell::new(cpu));
        Self {
            execution: Box::pin(Self::run(cpu.clone())),
            cpu,
            bus,
            pins,
            is_running: false,
            #[cfg(feature = "state")]
            start,
            #[cfg(feature = "state")]
            received: Vec::new(),
        }
    }

    /// Runs instructions one after another. The CPU is only borrowed during each of them, and the future is suspended
    /// once more in between.
    #[allow(
        clippy::await_holding_refcell_ref,
        reason = "the borrow tells whether an instruction is running"
    )]
    async fn run(cpu: Rc<RefCell<Z80>>) {
        loop {
            cpu.borrow_mut().run_operation().await;
            bus::suspend().await;
        }
    }

    pub fn pins(&self) -> &Rc<PinSet> {
        &self.pins
    }

    /// Returns the CPU if it is between two instructions, or none while it runs one.
    pub fn cpu(&self) -> Option<Ref<'_, Z80>> {
        self.cpu.try_borrow().ok()
    }

    /// Goes through the next edge of the clock, which is a rising one at the beginning of an instruction. The rest of the
    /// machine must then react to the outputs of the CPU, and drive the inputs that it samples on the following edge.
    #[inline]
    pub fn clock_edge(&mut self) {
        if !self.is_running {
            self.begin_instruction();
        }
        self.pins.clk.set(!self.pins.clk.get());
        if self.bus.clock_edge(&self.pins) {
            self.resume();
        }
    }

    /// Begins the next instruction, up to its first machine cycle.
    fn begin_instruction(&mut self) {
        #[cfg(feature = "state")]
        {
            self.start.copy_state(&self.cpu.borrow());
            self.received.clear();
        }
        self.poll();
    }

    /// Resumes the current instruction at the end of a machine cycle.
    fn resume(&mut self) {
        #[cfg(feature = "state")]
        self.received.push(self.bus.received());
        self.poll();
    }

    fn poll(&mut self) {
        let _ = self.execution.as_mut().poll(&mut Context::from_waker(Waker::noop()));
        self.is_running = self.cpu.try_borrow().is_err();
    }
}

#[cfg(feature = "state")]
impl serde::Serialize for EdgeSteppedZ80 {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.is_running {
            (&self.start, Some(&self.received)).serialize(serializer)
        } else {
            (&*self.cpu.borrow(), None::<&Vec<Received>>).serialize(serializer)
        }
    }
}

#[cfg(feature = "state")]
impl<'de> serde::Deserialize<'de> for EdgeSteppedZ80 {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let (cpu, received) = <(Z80, Option<Vec<Received>>)>::deserialize(deserializer)?;
        let mut processor = Self::new(cpu);
        if let Some(received) = received {
            // The instruction leaves the pins alone, but it uses the bus interface to get to the same point. The machine
            // cycle that was in progress is set aside in the meantime.
            let bus = BusInterface::clone(&processor.bus);
            processor.bus.reset();
            processor.begin_instruction();
            for received in received {
                processor.bus.receive(received);
                processor.resume();
            }
            processor.bus.copy_from(&bus);
        }
        Ok(processor)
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
        pins.reset.set(is_active(5, 60, 100));
    }

    fn levels(pins: &PinSet) -> (Outputs, bool, bool, bool) {
        let outputs = Outputs::from(pins);
        (outputs, pins.rfsh.get(), pins.halt.get(), pins.clk.get())
    }

    /// A processor goes through the same edges as [`Z80::step`].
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

        let (mut processor, mut memory) = (EdgeSteppedZ80::new(Z80::default()), random_memory());
        for edge in 0..EDGES {
            processor.clock_edge();
            assert_eq!(expected[edge as usize], levels(processor.pins()), "edge {edge}");
            update(processor.pins(), &mut memory, edge + 1);
        }
    }

    /// The state can be saved after any edge, and a processor that is restored from it goes on in the same way.
    #[cfg(feature = "state")]
    #[test]
    fn restore_after_any_edge() {
        const EDGES: u64 = 60_000;
        let state = |processor: &EdgeSteppedZ80| postcard::to_stdvec(processor).unwrap();
        let (mut processor, mut memory) = (EdgeSteppedZ80::new(Z80::default()), random_memory());
        // The processors restored earlier, which are checked again after a few instructions.
        let mut others = std::collections::VecDeque::<EdgeSteppedZ80>::new();
        for edge in 1..=EDGES {
            let saved = state(&processor);
            let other: EdgeSteppedZ80 = postcard::from_bytes(&saved).unwrap();
            assert!(saved == state(&other), "edge {edge}");
            others.push_back(other);

            // The other processors do not have a memory of their own, but would ask for the same accesses.
            for other in &mut others {
                other.clock_edge();
            }
            processor.clock_edge();
            let outputs = Outputs::from(&**processor.pins());
            for other in &others {
                assert_eq!(outputs, Outputs::from(&**other.pins()), "edge {edge}");
            }
            update(processor.pins(), &mut memory, edge);
            for other in &others {
                other.pins().data.set(processor.pins().data.get());
                other.pins().wait.set(processor.pins().wait.get());
                other.pins().int.set(processor.pins().int.get());
                other.pins().nmi.set(processor.pins().nmi.get());
                other.pins().busrq.set(processor.pins().busrq.get());
                other.pins().reset.set(processor.pins().reset.get());
            }
            if others.len() > 60 {
                let other = others.pop_front().unwrap();
                assert!(state(&processor) == state(&other), "edge {edge}");
            }
        }
    }
}
