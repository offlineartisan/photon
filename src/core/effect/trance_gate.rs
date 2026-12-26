//! Ramps the volume down and up given a duration.

/// The parameters consumed by [`TranceGate`].
#[derive(Debug, Clone, Copy)]
pub struct TranceGateParameters {
    /// The length of the gate effect.
    pub gate_length: usize,
    /// The midpoint of the gate effect.
    pub gate_midpoint: usize,
    /// Determines how much of the repeated samples is mixed with the
    /// original audio.
    ///
    /// A value of `1.0` will fully mute the original track while the
    /// "default" value of `0.8` will let some pass through.
    pub mix_factor: f32,
    /// The number of samples before fading out.
    pub fade_out: usize,
    /// The number of samples before fading in.
    pub fade_in: usize,
}

impl TranceGateParameters {
    /// Creates a new [`TranceGateParameters`].
    ///
    /// # Example
    ///
    /// If you want a trance gate that completes a full cycle in 8th
    /// notes (or a 16th note each to go down then up) in 256 BPM with
    /// some of the original track playing through:
    ///
    /// ```rust
    /// # use photon::core::effect::trance_gate::*;
    /// let gate_duration = 60.0 / 256.0 * 4.0 / 8.0;
    /// let _ = TranceGateParameters::new(gate_duration, 0.8);
    /// ```
    pub fn new(gate_duration: f64, mix_factor: f32) -> Self {
        let gate_length = gate_duration * 44100.0;
        let gate_midpoint = gate_length / 2.0;
        let fade_out = gate_midpoint * 0.05;
        let fade_in = gate_midpoint * 0.95;
        let mix_factor = mix_factor.clamp(0.0, 1.0);
        Self {
            gate_length: gate_length as usize,
            gate_midpoint: gate_midpoint as usize,
            mix_factor,
            fade_out: fade_out as usize,
            fade_in: fade_in as usize,
        }
    }
}

/// The trance gate DSP and its internal state.
#[derive(Debug)]
pub struct TranceGate {
    /// The parameters for the effect.
    parameters: Option<TranceGateParameters>,
    /// The number of samples processsed, used for bookkeeping.
    counter: usize,
}

impl TranceGate {
    pub fn new() -> Self {
        Self {
            parameters: None,
            counter: 0,
        }
    }
}

impl TranceGate {
    /// Initializes the [`TranceGate`] i.e. turning it on
    pub fn initialize(&mut self, parameters: TranceGateParameters) {
        self.parameters = Some(parameters);
        self.counter = 0;
    }

    /// Deinitializes the [`TranceGate`] i.e. turning it off
    pub fn deinitialize(&mut self) {
        self.parameters = None;
        self.counter = 0;
    }

    /// Applies the effect to the `buffer`.
    ///
    /// This is a no-op if the [`TranceGate`] is deinitialized.
    pub fn process(&mut self, _: usize, buffer: &mut [f32]) {
        let parameters = match self.parameters {
            Some(parameters) => parameters,
            None => return,
        };
        let frames = buffer.len() / 2;
        if frames == 0 || parameters.gate_length == 0 {
            return;
        }

        let gate_length = parameters.gate_length;
        let gate_midpoint = parameters.gate_midpoint;
        let fade_out = parameters.fade_out;
        let fade_in_f = parameters.fade_in as f32;
        let mix_factor = parameters.mix_factor;
        let dry = 1.0 - mix_factor;
        let scale_base = 1.0 - 0.1;
        let gain_high = (1.0 * scale_base + 0.1) * mix_factor + dry;
        let gain_low = (0.0 * scale_base + 0.1) * mix_factor + dry;
        let mid_plus_fade = gate_midpoint.saturating_add(fade_out).min(gate_length);

        let mut counter = self.counter;
        let mut idx = 0;

        while idx < frames {
            if counter >= gate_length {
                counter = 0;
            }
            let rem = frames - idx;
            if counter < gate_midpoint {
                if counter <= fade_out {
                    let seg_end = fade_out.saturating_add(1).min(gate_midpoint);
                    let run = rem.min(seg_end - counter);
                    for sample in &mut buffer[idx * 2..(idx + run) * 2] {
                        *sample *= gain_high;
                    }
                    idx += run;
                    counter += run;
                } else {
                    let run = rem.min(gate_midpoint - counter);
                    let seg = &mut buffer[idx * 2..(idx + run) * 2];
                    for (k, frame) in seg.chunks_exact_mut(2).enumerate() {
                        let c = counter + k;
                        let mut gf = 1.0 - (c - fade_out) as f32 / fade_in_f;
                        gf = gf * scale_base + 0.1;
                        gf = gf * mix_factor + dry;
                        frame[0] *= gf;
                        frame[1] *= gf;
                    }
                    idx += run;
                    counter += run;
                }
            } else {
                let after_mid = counter - gate_midpoint;
                if after_mid <= fade_out {
                    let seg_end = mid_plus_fade.saturating_add(1).min(gate_length);
                    let run = rem.min(seg_end - counter);
                    for sample in &mut buffer[idx * 2..(idx + run) * 2] {
                        *sample *= gain_low;
                    }
                    idx += run;
                    counter += run;
                } else {
                    let run = rem.min(gate_length - counter);
                    let seg = &mut buffer[idx * 2..(idx + run) * 2];
                    for (k, frame) in seg.chunks_exact_mut(2).enumerate() {
                        let c = counter + k;
                        let mut gf = (c - gate_midpoint - fade_out) as f32 / fade_in_f;
                        gf = gf * scale_base + 0.1;
                        gf = gf * mix_factor + dry;
                        frame[0] *= gf;
                        frame[1] *= gf;
                    }
                    idx += run;
                    counter += run;
                }
            }
        }
        self.counter = counter;
    }
}

#[cfg(test)]
mod tests {
    use super::{TranceGate, TranceGateParameters};

    fn ref_process(params: TranceGateParameters, counter: &mut usize, buffer: &mut [f32]) {
        for index in 0..buffer.len() / 2 {
            if *counter >= params.gate_length {
                *counter = 0;
            }
            let mut gate_factor = if *counter < params.gate_midpoint {
                if *counter > params.fade_out {
                    1.0 - (*counter - params.fade_out) as f32 / params.fade_in as f32
                } else {
                    1.0
                }
            } else {
                let after_midpoint = *counter - params.gate_midpoint;
                if after_midpoint > params.fade_out {
                    (after_midpoint - params.fade_out) as f32 / params.fade_in as f32
                } else {
                    0.0
                }
            };
            gate_factor = gate_factor * (1.0 - 0.1) + 0.1;
            gate_factor = gate_factor * params.mix_factor + (1.0 - params.mix_factor);
            buffer[index * 2] *= gate_factor;
            buffer[index * 2 + 1] *= gate_factor;
            *counter += 1;
        }
    }

    #[test]
    fn trance_gate_parity_across_wraps() {
        for &mix in &[0.0f32, 0.5, 0.8, 1.0] {
            let params = TranceGateParameters::new(60.0 / 256.0 * 4.0 / 8.0, mix);
            let mut tg = TranceGate::new();
            tg.initialize(params);
            let mut ref_counter = 0usize;
            for blk in 0..16 {
                let mut got: Vec<f32> = (0..4096)
                    .map(|i| ((blk * 4096 + i) as f32 * 0.0173).sin())
                    .collect();
                let mut expected = got.clone();
                tg.process(blk * 2048, &mut got);
                ref_process(params, &mut ref_counter, &mut expected);
                assert_eq!(tg.counter, ref_counter);
                for (i, (&a, &b)) in got.iter().zip(expected.iter()).enumerate() {
                    assert_eq!(a.to_bits(), b.to_bits(), "mix={} blk={} i={}", mix, blk, i);
                }
            }
        }
    }
}
