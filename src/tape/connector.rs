use super::{Mode, Recorder};
use crate::circuits::clock::CPU_EDGE;
use crate::speaker::{Speaker, SAMPLE_RATE};

/// The cassette connector of a computer, along with the recorder on it, if any. Times are in cycles of the CPU clock.
#[cfg_attr(feature = "state", derive(serde::Serialize, serde::Deserialize))]
pub(crate) struct Connector {
    recorder: Option<Recorder>,
    /// When the recorder was last updated.
    last_update: u64,
    /// When the signal of the tape changes next.
    pub next_edge: u64,
    /// The speaker of the recorder. It also runs while there is no recorder, so that its samples always have the same
    /// times as those of the speaker of the computer.
    speaker: Speaker,
    /// The input of the speaker.
    is_speaker_on: bool,
    /// When the speaker last received its input.
    last_speaker_update: u64,
}

impl Default for Connector {
    fn default() -> Self {
        Self {
            recorder: None,
            last_update: 0,
            next_edge: u64::MAX,
            speaker: Speaker::new(SAMPLE_RATE, 1),
            is_speaker_on: false,
            last_speaker_update: 0,
        }
    }
}

impl Connector {
    pub fn connect(&mut self, recorder: Recorder, time: u64) {
        self.recorder = Some(recorder);
        self.last_update = time;
    }

    pub fn disconnect(&mut self) -> Option<Recorder> {
        self.recorder.take()
    }

    /// Lets the recorder, if any, go through the clock cycles up to the given time, with the state of the motor control
    /// and the signal that the computer has sent since the last time. Returns the signal that it sends to the computer,
    /// if any.
    pub fn advance(&mut self, time: u64, is_motor_on: bool, output: bool) -> Option<bool> {
        self.next_edge = u64::MAX;
        let recorder = self.recorder.as_mut()?;
        let cycles = time - self.last_update;
        self.last_update = time;
        let signal = recorder.advance(cycles, is_motor_on, output);
        if let Some((_, duration)) = signal {
            self.next_edge = time + duration;
        }
        let input = signal.map(|(input, _)| input);

        // The data recorders of NEC are heard both while loading and while saving (データレコーダ PC-DR330、PC-DR311).
        let is_recording = is_motor_on && recorder.mode() == Mode::Record;
        if let Some(is_speaker_on) = input.or(is_recording.then_some(output)) {
            if is_speaker_on != self.is_speaker_on {
                self.update_speaker(time);
                self.is_speaker_on = is_speaker_on;
            }
        }
        input
    }

    pub fn speaker(&mut self, time: u64) -> &mut Speaker {
        self.update_speaker(time);
        &mut self.speaker
    }

    /// Tells the speaker about its input since the last time. This is only done when it changes, or when the speaker is
    /// accessed.
    fn update_speaker(&mut self, time: u64) {
        let duration = (time - self.last_speaker_update) * 2 * CPU_EDGE;
        self.speaker.drive(0, self.is_speaker_on, duration);
        self.last_speaker_update = time;
    }
}
