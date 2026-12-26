//! Handles raw sample processing and playback.
//!
//! The [`Engine`] type operates over the raw stream of samples and is generally
//! concerned about applying DSPs and writing samples to the audio
//! sink. Likewise, effects such as
//! [crossfading](https://en.wikipedia.org/wiki/Fade_(audio_engineering)#Crossfading)
//! may be implemented in the future as a higher-level abstraction.
//!
//! [`Engine`]: Engine

use std::sync::Arc;

use rtrb::{Consumer, Producer};

use super::effect::{Retrigger, RetriggerParameters, TranceGate, TranceGateParameters};

/// Messages into the engine.
#[derive(Debug)]
pub enum MessageIntoEngine {
    Play,
    Pause,
    RetriggerOn {
        repeat_duration: f64,
        mix_factor: f32,
    },
    RetriggerOff,
    TranceGateOn {
        gate_duration: f64,
        mix_factor: f32,
    },
    TranceGateOff,
}

/// Messages from the engine.
#[derive(Debug)]
pub enum MessageFromEngine {}

/// The audio engine.
#[derive(Debug)]
pub struct Engine {
    /// The stream of samples.
    ///
    /// Implemented as an `Arc<Vec<f32>>` in the meantime for simplicity. For
    /// instance, DSPs such as the `retrigger` effect benefits from having
    /// pre-cached samples as all it needs to do is hijack the playhead.
    pub samples: Arc<Vec<f32>>,
    /// The sample index.
    ///
    /// This represents the current "canonical" index for the [`samples`]
    /// stream. DSPs such as `retrigger` may maintain their own indices,
    /// effectively overriding playback.
    ///
    /// [`samples`]: Self::samples
    pub index: usize,
    /// Determines if playback is active.
    pub playing: bool,
    /// Total number of samples processed.
    pub total: usize,
    /// A channel for incoming messages.
    pub into_engine: Consumer<MessageIntoEngine>,
    /// A channel for outgoing messages.
    pub from_engine: Producer<MessageFromEngine>,
    /// The retrigger audio effect.
    pub retrigger: Retrigger,
    /// The trance gate audio effect.
    pub trance_gate: TranceGate,
}

impl Engine {
    /// Creates a new [`Engine`].
    pub fn new(
        samples: Arc<Vec<f32>>,
        into_engine: Consumer<MessageIntoEngine>,
        from_engine: Producer<MessageFromEngine>,
    ) -> Self {
        let retrigger = Retrigger::new(samples.clone());
        let trance_gate = TranceGate::new();
        Self {
            samples,
            index: 0,
            playing: false,
            total: 0,
            into_engine,
            from_engine,
            retrigger,
            trance_gate,
        }
    }
}

impl Engine {
    /// The core callback consumed by the audio thread.
    ///
    /// # Notes
    ///
    /// See [Real-time audio programming 101: time waits for
    /// nothing](http://www.rossbencina.com/code/real-time-audio-programming-101-time-waits-for-nothing)
    /// for a crash course on what _not_ to do inside of this function.
    ///
    /// ## tl;dr
    ///
    /// Do not do anything that blocks this from executing, otherwise, the audio
    /// backend will rain vitriol and hellfire down upon the listener. The best
    /// way to alleviate this is to mute the `buffer` by filling it with zeroes
    /// if you expect to wait on some external event.
    pub fn process(&mut self, buffer: &mut [f32]) {
        while let Ok(message) = self.into_engine.pop() {
            match message {
                MessageIntoEngine::Play => self.playing = true,
                MessageIntoEngine::Pause => self.playing = false,
                MessageIntoEngine::RetriggerOn {
                    repeat_duration,
                    mix_factor,
                } => {
                    let parameters =
                        RetriggerParameters::new(self.index, repeat_duration, mix_factor);
                    self.retrigger.initialize(parameters);
                }
                MessageIntoEngine::RetriggerOff => {
                    self.retrigger.deinitialize();
                }
                MessageIntoEngine::TranceGateOn {
                    gate_duration,
                    mix_factor,
                } => {
                    let parameters = TranceGateParameters::new(gate_duration, mix_factor);
                    self.trance_gate.initialize(parameters);
                }
                MessageIntoEngine::TranceGateOff => {
                    self.trance_gate.deinitialize();
                }
            }
        }
        if !self.playing {
            quiet(buffer);
        } else {
            let track_index = self.index;
            let frames = buffer.len() / 2;
            let sample_frames = self.samples.len() / 2;
            let avail_frames = sample_frames.saturating_sub(self.index);
            let copy_frames = frames.min(avail_frames);
            let copy_samples = copy_frames * 2;
            let total_samples = frames * 2;
            let src_start = self.index * 2;

            if copy_samples > 0 {
                buffer[..copy_samples]
                    .copy_from_slice(&self.samples[src_start..src_start + copy_samples]);
            }
            if copy_samples < total_samples {
                buffer[copy_samples..total_samples].fill(0.0);
            }
            self.index += frames;

            self.retrigger.process(track_index, buffer);
            self.trance_gate.process(track_index, buffer);
        }
    }
}

/// Fill a buffer with silence.
pub fn quiet(buffer: &mut [f32]) {
    buffer.fill(0.0);
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rtrb::RingBuffer;

    use super::Engine;

    #[test]
    fn sample_overflow() {
        let samples = Arc::new(vec![1.0; 4]);
        let (_, into_engine) = RingBuffer::new(8);
        let (from_engine, _) = RingBuffer::new(8);
        let mut engine = Engine::new(samples, into_engine, from_engine);
        let mut buffer = vec![0.0; 8];
        engine.playing = true;
        engine.process(&mut buffer);
        assert_eq!(buffer, vec![1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
    }
}
