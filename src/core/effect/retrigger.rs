//! Repeats a short duration of samples while active.
//!
//! # Overview
//!
//! This audio effect transforms the track from:
//! ```text
//! A B C D E F G H I J K L
//! ```
//! into:
//! ```text
//!  start            end
//!    v               v
//! A B C D C D C D C D K L
//!    |   |   |   |   |
//!    +---+---+---+---+
//!        retrigger
//! ```
use std::sync::Arc;

/// The parameters consumed by [`Retrigger`].
#[derive(Debug, Clone, Copy)]
pub struct RetriggerParameters {
    /// The starting index of the repetition.
    pub repeat_start: usize,
    /// The ending index of the repetition.
    pub repeat_end: usize,
    /// The threshold for fading between repetitions.
    ///
    /// By default, this is set to 441 or about 10ms in 441000 Hz. If
    /// the total duration of the samples being repeated is smaller,
    /// then the 1/4th and 3/4th points are used.
    pub fade_threshold: usize,
    /// Determines how much of the repeated samples is mixed with the
    /// original audio.
    ///
    /// A value of `1.0` will fully mute the original track while the
    /// "default" value of `0.8` will let some pass through.
    pub mix_factor: f32,
}

impl RetriggerParameters {
    /// Creates a new [`RetriggerParameters`].
    ///
    /// # Example
    ///
    /// If you want to repeat the 16th notes of 256 BPM track with
    /// some of the original track playing through:
    ///
    /// ```rust
    /// # use photon::core::effect::retrigger::*;
    /// let repeat_duration = 60.0 / 256.0 * 4.0 / 16.0;
    /// let _ = RetriggerParameters::new(0, repeat_duration, 0.8);
    /// ```
    pub fn new(repeat_start: usize, repeat_duration: f64, mix_factor: f32) -> Self {
        let repeat_samples = (repeat_duration * 44100.0) as usize;
        let repeat_end = repeat_start + repeat_samples as usize;
        let fade_threshold = (repeat_samples as usize / 4).min(441);
        let mix_factor = mix_factor.clamp(0.0, 1.0);
        Self {
            repeat_start,
            repeat_end,
            fade_threshold,
            mix_factor,
        }
    }

    /// Compute the fade factor given the current index of the
    /// retrigger. This value is used for fading in and out of
    /// repetitions to allow for smoother transitions.
    pub fn fade_factor(&self, index: usize) -> f32 {
        let fade = self.fade_threshold;
        let after = self.repeat_end - fade;
        let until = self.repeat_start + fade;
        if index < until {
            (fade - (until - index) + 1) as f32 / fade as f32
        } else if index > after {
            (fade - (index - after) + 1) as f32 / fade as f32
        } else {
            1.0
        }
    }
}

/// The retrigger DSP and its internal state.
#[derive(Debug)]
pub struct Retrigger {
    /// The stream of audio samples.
    pub samples: Arc<Vec<f32>>,
    /// The parameters for the effect.
    pub parameters: Option<RetriggerParameters>,
    /// The current index of the effect.
    pub index: Option<usize>,
}

impl Retrigger {
    pub fn new(samples: Arc<Vec<f32>>) -> Self {
        Self {
            samples,
            parameters: None,
            index: None,
        }
    }
}

impl Retrigger {
    /// Initializes the [`Retrigger`] i.e. turning it on
    pub fn initialize(&mut self, parameters: RetriggerParameters) {
        self.parameters = Some(parameters);
        self.index = Some(parameters.repeat_start);
    }

    /// Deinitializes the [`Retrigger`] i.e. turning it off
    pub fn deinitialize(&mut self) {
        self.parameters = None;
        self.index = None;
    }

    /// Applies the effect to the `buffer`, with the `track_index`
    /// used for mixing the original track.
    ///
    /// This is a no-op if the [`Retrigger`] is deinitialized.
    pub fn process(&mut self, track_index: usize, buffer: &mut [f32]) {
        let parameters = match self.parameters {
            Some(parameters) => parameters,
            None => return,
        };
        let mut current_index = match self.index {
            Some(current_index) => current_index,
            None => return,
        };
        let frames = buffer.len() / 2;
        if frames == 0 || parameters.repeat_end <= parameters.repeat_start {
            return;
        }

        let sample_frames = self.samples.len() / 2;
        let fade = parameters.fade_threshold;
        let fade_f = fade as f32;
        let until = parameters.repeat_start + fade;
        let after = parameters.repeat_end - fade;
        let mix = parameters.mix_factor;
        let dry = 1.0 - mix;

        let mut idx = 0;
        while idx < frames {
            if current_index >= parameters.repeat_end {
                current_index = parameters.repeat_start;
            }
            let rem = frames - idx;

            if current_index >= until && current_index <= after {
                let run = rem.min(after - current_index + 1);
                if current_index + run <= sample_frames && track_index + idx + run <= sample_frames
                {
                    let dst = &mut buffer[idx * 2..(idx + run) * 2];
                    let ret = &self.samples[current_index * 2..(current_index + run) * 2];
                    let orig =
                        &self.samples[(track_index + idx) * 2..(track_index + idx + run) * 2];
                    for ((d, &r), &o) in dst.iter_mut().zip(ret).zip(orig) {
                        *d = (1.0 * r * mix) + (o * dry);
                    }
                    idx += run;
                    current_index += run;
                    continue;
                }
            }

            let seg_end = if current_index < until {
                until.min(parameters.repeat_end)
            } else if current_index <= after {
                (after + 1).min(parameters.repeat_end)
            } else {
                parameters.repeat_end
            };
            let run = rem.min(seg_end - current_index);
            let dst = &mut buffer[idx * 2..(idx + run) * 2];
            for (k, frame) in dst.chunks_exact_mut(2).enumerate() {
                let ci = current_index + k;
                let fade_factor = if ci < until {
                    (fade - (until - ci) + 1) as f32 / fade_f
                } else if ci > after {
                    (fade - (ci - after) + 1) as f32 / fade_f
                } else {
                    1.0
                };

                let (r0, r1) = if ci >= sample_frames {
                    (0.0, 0.0)
                } else {
                    (
                        fade_factor * self.samples[ci * 2] * mix,
                        fade_factor * self.samples[ci * 2 + 1] * mix,
                    )
                };

                let ti = track_index + idx + k;
                let (o0, o1) = if ti >= sample_frames {
                    (0.0, 0.0)
                } else {
                    (self.samples[ti * 2] * dry, self.samples[ti * 2 + 1] * dry)
                };

                frame[0] = r0 + o0;
                frame[1] = r1 + o1;
            }
            idx += run;
            current_index += run;
        }
        self.index = Some(current_index);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{Retrigger, RetriggerParameters};

    fn ref_process(
        samples: &[f32],
        params: RetriggerParameters,
        current_index: &mut usize,
        track_index: usize,
        buffer: &mut [f32],
    ) {
        for index in 0..buffer.len() / 2 {
            if *current_index >= params.repeat_end {
                *current_index = params.repeat_start;
            }
            let fade_factor = params.fade_factor(*current_index);
            let (r0, r1) = if *current_index * 2 >= samples.len() {
                (0.0, 0.0)
            } else {
                (
                    fade_factor * samples[*current_index * 2] * params.mix_factor,
                    fade_factor * samples[*current_index * 2 + 1] * params.mix_factor,
                )
            };
            let (o0, o1) = if (track_index + index) * 2 >= samples.len() {
                (0.0, 0.0)
            } else {
                (
                    samples[(track_index + index) * 2] * (1.0 - params.mix_factor),
                    samples[(track_index + index) * 2 + 1] * (1.0 - params.mix_factor),
                )
            };
            buffer[index * 2] = r0 + o0;
            buffer[index * 2 + 1] = r1 + o1;
            *current_index += 1;
        }
    }

    #[test]
    fn retrigger_parity_across_wraps_and_eof() {
        let samples = Arc::new(
            (0..44100 * 4)
                .map(|i| (i as f32 * 0.0173).sin())
                .collect::<Vec<_>>(),
        );
        for &mix in &[0.0f32, 0.5, 0.8, 1.0] {
            let params = RetriggerParameters::new(1000, 60.0 / 256.0 * 4.0 / 16.0, mix);
            let mut rt = Retrigger::new(samples.clone());
            rt.initialize(params);
            let mut ref_idx = params.repeat_start;
            for blk in 0..16 {
                let ti = blk * 2048;
                let mut got = vec![0.0f32; 4096];
                let mut expected = vec![0.0f32; 4096];
                rt.process(ti, &mut got);
                ref_process(&samples, params, &mut ref_idx, ti, &mut expected);
                assert_eq!(rt.index, Some(ref_idx));
                for (i, (&a, &b)) in got.iter().zip(expected.iter()).enumerate() {
                    assert_eq!(a.to_bits(), b.to_bits(), "mix={} blk={} i={}", mix, blk, i);
                }
            }
            let ti_eof = samples.len() / 2 - 100;
            let mut got = vec![0.0f32; 4096];
            let mut expected = vec![0.0f32; 4096];
            rt.process(ti_eof, &mut got);
            ref_process(&samples, params, &mut ref_idx, ti_eof, &mut expected);
            assert_eq!(rt.index, Some(ref_idx));
            for (i, (&a, &b)) in got.iter().zip(expected.iter()).enumerate() {
                assert_eq!(a.to_bits(), b.to_bits(), "eof mix={} i={}", mix, i);
            }
        }
    }
}
