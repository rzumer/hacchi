//! The MIDI devices of the host that a PC-8801-10 is connected to.
//!
//! The machine runs for a whole frame at once. A thread therefore sends each message at the time at which the machine
//! has sent it, with the delay of the sound, so that both stay in time. Those that the machine receives keep their
//! times as well.

use crate::audio::Audio;
use crate::machine::Timeline;
use crate::NAME;
use hacchi::sound_board;
use midir::{Ignore, MidiIO, MidiInput, MidiInputConnection, MidiOutput, SendError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// The names of the devices that the user has chosen, if any.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Settings {
    pub output: Option<String>,
    pub input: Option<String>,
}

/// The names of the devices that are connected to the host.
#[derive(Clone, Debug, Default)]
pub struct Devices {
    pub outputs: Vec<String>,
    pub inputs: Vec<String>,
}

impl Devices {
    pub fn list() -> Self {
        // Devices of the same model can have the same name, and only the first one can be found by it.
        fn names<T: MidiIO>(ports: &T) -> Vec<String> {
            let names = ports.ports().into_iter().filter_map(|port| port_name(ports, &port));
            names.collect::<BTreeSet<_>>().into_iter().collect()
        }
        Self {
            outputs: MidiOutput::new(NAME).map(|output| names(&output)).unwrap_or_default(),
            inputs: MidiInput::new(NAME).map(|input| names(&input)).unwrap_or_default(),
        }
    }
}

/// Returns the name of a device, unless it is this program.
fn port_name<T: MidiIO>(ports: &T, port: &T::Port) -> Option<String> {
    let name = ports.port_name(port).ok()?;
    let name = if cfg!(target_os = "linux") { without_numbers(&name) } else { &name };
    (!name.starts_with(&format!("{NAME}:"))).then(|| name.into())
}

/// Returns a name of ALSA without the numbers at its end, such as 128:0, which can be others after the next launch.
fn without_numbers(name: &str) -> &str {
    let is_number = |text: &str| text.parse::<u32>().is_ok();
    let has_numbers =
        |end: &str| end.split_once(':').is_some_and(|(a, b)| is_number(a) && is_number(b));
    name.rsplit_once(' ').filter(|(_, end)| has_numbers(end)).map_or(name, |(name, _)| name)
}

/// Returns the device with the given name.
fn find<T: MidiIO>(ports: &T, name: &str) -> Result<T::Port, String> {
    let has_name = |port: &T::Port| port_name(ports, port).as_deref() == Some(name);
    ports.ports().into_iter().find(has_name).ok_or_else(|| "it is not connected".into())
}

/// Puts together the messages of a stream of bytes, as the host only takes whole ones.
#[derive(Default)]
struct Parser {
    /// The message so far. Once it is complete, only its status remains if the next message can leave it out.
    message: Vec<u8>,
}

impl Parser {
    /// Adds a byte, and returns the message that it completes, if any. An exclusive message that another one interrupts
    /// is left out.
    fn push(&mut self, byte: u8) -> Option<Vec<u8>> {
        match byte {
            // These are not defined.
            0xF9 | 0xFD => return None,
            // These messages have a single byte, and can come in the middle of another one.
            0xF8..=0xFF => return Some(vec![byte]),
            0xF7 if self.message.first() == Some(&0xF0) => {
                self.message.push(byte);
                return Some(std::mem::take(&mut self.message));
            }
            0x80..=0xF7 => self.message = vec![byte],
            _ if self.message.is_empty() => return None,
            _ => self.message.push(byte),
        }
        let length = match self.message[0] {
            // A system exclusive message lasts until F7.
            0xF0 => return None,
            0x80..=0xBF | 0xE0..=0xEF | 0xF2 => 3,
            0xC0..=0xDF | 0xF1 | 0xF3 => 2,
            0xF6 => 1,
            // The others are not defined.
            _ => {
                self.message.clear();
                return None;
            }
        };
        if self.message.len() < length {
            return None;
        }
        let message = std::mem::take(&mut self.message);
        if message[0] < 0xF0 {
            self.message.push(message[0]);
        }
        Some(message)
    }
}

/// What the thread of an output receives.
enum Event {
    Message {
        time: Instant,
        message: Vec<u8>,
    },
    /// All notes are to end.
    Silence,
}

/// The thread that sends messages to a device.
struct Output {
    /// This is only `None` while the output is being closed.
    events: Option<Sender<Event>>,
    /// Whether the thread leaves out the messages that wait, because the notes are to end.
    is_silenced: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Output {
    /// Opens the device with the given name.
    fn open(name: &str) -> Result<Self, String> {
        let output = MidiOutput::new(NAME).map_err(|error| error.to_string())?;
        let port = find(&output, name)?;
        let connection = output.connect(&port, name).map_err(|error| error.to_string());
        let mut connection = connection?;
        Ok(Self::new(move |message| connection.send(message)))
    }

    /// Starts the thread, given the function that sends a message. The thread ends if this fails.
    fn new(mut send: impl FnMut(&[u8]) -> Result<(), SendError> + Send + 'static) -> Self {
        let (events, receiver) = mpsc::channel();
        let is_silenced = Arc::new(AtomicBool::new(false));
        let is_message_skipped = is_silenced.clone();
        let mut silence_and_send = move |event| match event {
            Event::Message { .. } if is_message_skipped.load(Ordering::Relaxed) => Ok(()),
            Event::Message { time, message } => {
                thread::sleep(time.saturating_duration_since(Instant::now()));
                send(&message)
            }
            Event::Silence => {
                is_message_skipped.store(false, Ordering::Relaxed);
                // Older devices may only know the second message, which ends the notes as if their keys were released.
                let messages =
                    (0xB0..=0xBF).flat_map(|status| [120, 123].map(|mode| [status, mode, 0]));
                messages.into_iter().try_for_each(|message| send(&message))
            }
        };
        let thread = thread::spawn(move || {
            for event in receiver {
                // The host does not take all messages that a program can send.
                if matches!(silence_and_send(event), Err(SendError::Other(_))) {
                    return;
                }
            }
            let _ = silence_and_send(Event::Silence);
        });
        Self { events: Some(events), is_silenced, thread: Some(thread) }
    }

    /// Passes an event on to the thread. Returns whether it is still running.
    fn send(&self, event: Event) -> bool {
        self.events.as_ref().is_some_and(|events| events.send(event).is_ok())
    }

    /// Ends all notes, instead of sending the messages that wait.
    fn silence(&self) {
        self.is_silenced.store(true, Ordering::Relaxed);
        self.send(Event::Silence);
    }
}

impl Drop for Output {
    /// Waits until the thread has ended all notes, as the program may be about to end.
    fn drop(&mut self) {
        self.is_silenced.store(true, Ordering::Relaxed);
        self.events = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A device that sends messages to the machine.
struct Input {
    _connection: MidiInputConnection<()>,
    /// The messages, with the times at which they were received.
    messages: Receiver<(Instant, Vec<u8>)>,
}

impl Input {
    /// The highest number of messages that wait. It is only reached while the machine does not run.
    const QUEUE: usize = 1000;

    /// Opens the device with the given name.
    fn open(name: &str) -> Result<Self, String> {
        let mut input = MidiInput::new(NAME).map_err(|error| error.to_string())?;
        // The board also receives the messages that time others, and those that show that a device is there.
        input.ignore(Ignore::None);
        let port = find(&input, name)?;
        let (sender, messages) = mpsc::sync_channel(Self::QUEUE);
        let receive = move |_, message: &[u8], _: &mut ()| {
            let _ = sender.try_send((Instant::now(), message.to_vec()));
        };
        let connection = input.connect(&port, name, receive, ());
        Ok(Self { _connection: connection.map_err(|error| error.to_string())?, messages })
    }
}

/// The devices that the board is connected to.
#[derive(Default)]
pub struct Midi {
    settings: Settings,
    output: Option<Output>,
    input: Option<Input>,
    parser: Parser,
    /// Whether the machine has stopped since it last ran.
    is_stopped: bool,
    /// When the devices were last looked for.
    last_check: Option<Instant>,
}

impl Midi {
    /// How often to look for devices that were connected or disconnected.
    const CHECK_INTERVAL: Duration = Duration::from_secs(1);
    /// The delay of the messages that the machine receives, which is a little longer than a frame. They would otherwise
    /// come after the time that they are for.
    const INPUT_DELAY: Duration = Duration::from_millis(20);

    pub fn new(settings: Settings) -> Self {
        Self { settings, ..Self::default() }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Changes the devices, which [`Self::connect`] then opens.
    pub fn set_settings(&mut self, settings: Settings) {
        if settings.output != self.settings.output {
            self.output = None;
        }
        if settings.input != self.settings.input {
            self.input = None;
        }
        self.settings = settings;
    }

    /// Connects the board of the machine to the devices that the user has chosen, or closes them if there is no board.
    /// Returns messages for the user about those that cannot be used.
    pub fn connect(&mut self, board: Option<&mut sound_board::Midi>) -> Vec<String> {
        let Some(board) = board else {
            (self.output, self.input) = (None, None);
            return Vec::new();
        };
        self.connect_cables(board);
        self.open()
    }

    /// Connects the cables of the board if the user has chosen a device, even one that is not connected to the host.
    fn connect_cables(&self, board: &mut sound_board::Midi) {
        board.set_connected(self.settings != Settings::default());
    }

    /// Opens the devices that are not open yet. Returns messages for the user about those that cannot be used.
    fn open(&mut self) -> Vec<String> {
        self.last_check = Some(Instant::now());
        let mut errors = Vec::new();
        let mut unusable = |kind: &str, name: &str, error: String| {
            errors.push(format!("The MIDI {kind} \"{name}\" cannot be used: {error}."));
        };
        if let (None, Some(name)) = (&self.output, &self.settings.output) {
            let output = Output::open(name).map_err(|error| unusable("output", name, error));
            self.output = output.ok();
        }
        if let (None, Some(name)) = (&self.input, &self.settings.input) {
            let input = Input::open(name).map_err(|error| unusable("input", name, error));
            self.input = input.ok();
        }
        errors
    }

    /// Closes the devices that were disconnected from the host, and opens those that were connected again. Returns
    /// messages for the user about the former.
    fn check(&mut self) -> Vec<String> {
        let devices = Devices::list();
        let lost_name = |name: &Option<String>, names: &[String]| {
            name.clone().filter(|name| !names.contains(name))
        };
        let mut lost = Vec::new();
        if let Some(name) = lost_name(&self.settings.output, &devices.outputs) {
            lost.extend(self.output.take().map(|_| ("output", name)));
        }
        if let Some(name) = lost_name(&self.settings.input, &devices.inputs) {
            lost.extend(self.input.take().map(|_| ("input", name)));
        }
        // The user already knows about the devices that are not connected.
        self.open();
        let message = |(kind, name)| format!("The MIDI {kind} \"{name}\" was disconnected.");
        lost.into_iter().map(message).collect()
    }

    /// Passes on to the board what the devices have sent, before the machine runs. Returns messages for the user about
    /// the devices that were disconnected.
    pub fn receive(&mut self, board: &mut sound_board::Midi, timeline: Timeline) -> Vec<String> {
        // A state can have been saved with other settings.
        self.connect_cables(board);
        let was_stopped = std::mem::take(&mut self.is_stopped);
        for (time, message) in self.input.iter().flat_map(|input| input.messages.try_iter()) {
            // What was played while the machine was stopped is lost.
            if !was_stopped {
                board.send(timeline.cycles_at(time + Self::INPUT_DELAY), &message);
            }
        }
        if self.last_check.is_some_and(|time| time.elapsed() >= Self::CHECK_INTERVAL) {
            return self.check();
        }
        Vec::new()
    }

    /// Passes on to the devices what the board has sent, once the machine has run.
    pub fn send(&mut self, board: &mut sound_board::Midi, timeline: Timeline) {
        let delay = Duration::from_secs_f64(Audio::DELAY);
        for byte in board.take_sent() {
            let message = self.parser.push(byte.data);
            if let (Some(message), Some(output)) = (message, &self.output) {
                let time = timeline.time_of(byte.time) + delay;
                if !output.send(Event::Message { time, message }) {
                    // The next check opens it again if it is still connected.
                    self.output = None;
                }
            }
        }
    }

    /// Ends all notes when the machine stops, as it cannot do it until it runs again.
    pub fn stop(&mut self) {
        if !std::mem::replace(&mut self.is_stopped, true) {
            self.output.iter().for_each(Output::silence);
        }
    }

    /// Ends all notes when another machine takes the place of this one, or when its state changes.
    pub fn reset(&mut self) {
        self.stop();
        self.parser = Parser::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expansion::{Mk2Choice, Mk2Slot};
    use crate::machine::Machine;
    use crate::roms::tests::{add, image};
    use crate::roms::{Kind, Roms};
    use crate::settings::Model;

    /// ALSA adds numbers to the names of the devices.
    #[test]
    fn names() {
        for (name, expected) in [
            ("Synth:Synth MIDI 1 24:0", "Synth:Synth MIDI 1"),
            ("Synth 24", "Synth 24"),
            ("Synth A:0", "Synth A:0"),
            ("Synth", "Synth"),
        ] {
            assert_eq!(expected, without_numbers(name));
        }
    }

    /// Messages can leave out their status if it is that of the last one, except after a system message. Those of a
    /// single byte can come at any time, and bytes without a status are ignored, as are those that are not defined.
    #[test]
    fn messages() {
        let bytes = [
            &[0x40, 0x90, 60, 100, 62, 0xF8, 0xF9, 100, 0xC1, 5, 6][..],
            &[0xF0, 0x41, 0xFE, 0x10, 0xF7, 7, 0xF2, 1, 2, 3, 0xF6, 0xF4, 8],
            &[0xF0, 0x42, 0xE3, 0, 64],
        ];
        let expected: [&[u8]; 11] = [
            &[0x90, 60, 100],
            &[0xF8],
            &[0x90, 62, 100],
            &[0xC1, 5],
            &[0xC1, 6],
            &[0xFE],
            &[0xF0, 0x41, 0x10, 0xF7],
            &[0xF2, 1, 2],
            &[0xF6],
            &[0xE3, 0, 64],
            &[0xFF],
        ];
        let mut parser = Parser::default();
        let bytes = bytes.concat().into_iter().chain([0xFF]);
        assert_eq!(
            expected.to_vec(),
            bytes.filter_map(|byte| parser.push(byte)).collect::<Vec<_>>()
        );
    }

    /// The messages are sent at their times, and all notes end when the output is closed.
    #[test]
    fn output() {
        let (sender, receiver) = mpsc::channel();
        let output = Output::new(move |message| {
            sender.send((Instant::now(), message.to_vec())).unwrap();
            Ok(())
        });
        let start = Instant::now();
        let times = [0, 20, 50].map(|delay| start + Duration::from_millis(delay));
        for (time, number) in times.into_iter().zip(60..) {
            assert!(output.send(Event::Message { time, message: vec![0x90, number, 100] }));
        }
        let mut sent: Vec<_> = receiver.iter().take(times.len()).collect();
        drop(output);
        sent.extend(receiver);
        for ((time, number), (sent_time, message)) in times.into_iter().zip(60..).zip(&sent) {
            assert_eq!(&[0x90, number, 100], &message[..]);
            assert!(*sent_time >= time);
        }
        let silence = sent[3..].iter().map(|(_, message)| message.clone());
        let channels =
            (0xB0..=0xBF).flat_map(|status| [vec![status, 120, 0], vec![status, 123, 0]]);
        assert!(silence.eq(channels));
    }

    /// Messages are due when the machine sends them, with the delay of the sound, however long it runs at once. All
    /// notes end once when the machine stops.
    #[test]
    fn times() {
        #[rustfmt::skip]
        let program = [
            0x21, 0x26, 0x00,       // LD HL, 0x26
            0x01, 0xC3, 0x06,       // LD BC, 0x06C3
            0xED, 0xB3,             // OTIR: set up the USART
            0x0E, 0x00,             // LD C, 0
            0x3E, 0xF8,             // LD A, 0xF8
            0xD3, 0xC2,             // OUT (0xC2), A
            0x06, 0x00,             // LD B, 0
            0x10, 0xFE,             // DJNZ -2
            0x0D,                   // DEC C
            0x20, 0xFB,             // JR NZ, -5
            0x18, 0xF3,             // JR -13
        ];
        let mut contents = program.to_vec();
        contents.resize(0x26, 0);
        contents.extend([0x00, 0x00, 0x00, 0x40, 0x6E, 0x15]);
        let mut roms = Roms::default();
        add(&mut roms, Model::Pc8001Mk2, Kind::N80Basic, image(Kind::N80Basic, &contents));
        add(&mut roms, Model::Pc8001Mk2, Kind::Characters, image(Kind::Characters, &[]));
        let slots = [Mk2Slot::Pc8801_10, Mk2Slot::Empty];
        let configuration = Mk2Choice { slots, ..Default::default() }.configuration();
        let start = Instant::now();
        let mut machine = Machine::new(&roms, configuration.into(), start).unwrap();
        let state = machine.pc8001.save_state();

        let (events, receiver) = mpsc::channel();
        let output = Output { events: Some(events), is_silenced: Default::default(), thread: None };
        let settings = Settings { output: Some("Synthesizer".into()), input: None };
        let mut midi = Midi { settings, output: Some(output), ..Midi::default() };
        assert!(midi.connect(machine.midi()).is_empty());
        // This keeps it from looking for the device.
        midi.last_check = None;
        // The board stays connected if a state was saved without devices.
        machine.load_state(&state).unwrap();
        for frame in 1..60 {
            let timeline = machine.timeline();
            assert!(midi.receive(machine.midi().unwrap(), timeline).is_empty());
            machine.run_until(start + Duration::from_millis(17 * frame));
            let timeline = machine.timeline();
            midi.send(machine.midi().unwrap(), timeline);
        }
        midi.stop();
        midi.stop();

        let (mut times, mut silences) = (Vec::new(), 0);
        for event in receiver.try_iter() {
            match event {
                Event::Message { time, message } => {
                    assert_eq!(vec![0xF8], message);
                    times.push(time);
                }
                Event::Silence => silences += 1,
            }
        }
        assert_eq!((5, 1), (times.len(), silences));
        // The machine takes 0.23 s from one message to the next, and only its USART can shift them a little.
        let intervals: Vec<_> = times.windows(2).map(|times| times[1] - times[0]).collect();
        let is_regular = |interval: &Duration| interval.abs_diff(intervals[0]).as_micros() < 5;
        assert!(intervals.iter().all(is_regular), "{intervals:?}");
        // The reset at power-on lasts for 70 ms, and the delay of the sound is 30 ms.
        let first = (times[0] - start).as_millis();
        assert!((100..103).contains(&first), "{first} ms");
    }

    /// The messages that wait are left out when all notes are to end, but not those that come later.
    #[test]
    fn silence() {
        let (sender, receiver) = mpsc::channel();
        let output = Output::new(move |message| {
            sender.send(message.to_vec()).unwrap();
            Ok(())
        });
        let message = |number| Event::Message {
            time: Instant::now() + Duration::from_millis(20),
            message: vec![0x90, number, 100],
        };
        for _ in 0..1000 {
            output.send(message(60));
        }
        output.silence();
        output.send(message(61));
        let sent: Vec<_> = receiver.iter().take_while(|message| message[1] != 61).collect();
        // The thread may already have begun to send the first one.
        let count = sent.iter().filter(|message| message[1] == 60).count();
        assert!(count <= 1 && sent.len() == count + 32, "{sent:?}");
    }

    /// An output that is lost no longer takes messages.
    #[test]
    fn lost_output() {
        let mut output = Output::new(|_| Err(SendError::Other("lost")));
        output.silence();
        output.thread.take().unwrap().join().unwrap();
        assert!(!output.send(Event::Silence));
    }
}
