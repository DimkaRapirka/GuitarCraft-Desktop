//! Shared pre-gain measurement. Only a peak and sample counts are retained.
use serde_json::{json, Value};

const SECONDS: u32 = 6;
const TARGET_DBFS: f32 = -12.0;

#[derive(Clone, Copy)]
pub(super) struct InputLevel {
    rate: u32,
    remaining: u32,
    peak: f32,
    active_samples: u32,
}

impl InputLevel {
    pub(super) fn new(rate: u32) -> Self {
        Self {
            rate,
            remaining: rate * SECONDS,
            peak: 0.0,
            active_samples: 0,
        }
    }

    pub(super) fn finished(&self) -> bool {
        self.remaining == 0
    }

    pub(super) fn push(&mut self, sample: f32) {
        if self.finished() {
            return;
        }
        self.remaining -= 1;
        let amplitude = if sample.is_finite() {
            sample.abs()
        } else {
            1.0
        };
        self.peak = self.peak.max(amplitude);
        if amplitude >= 0.01 {
            self.active_samples += 1;
        }
    }

    pub(super) fn report(&self) -> Value {
        if self.rate == 0 {
            return json!({"state":"unavailable"});
        }
        if self.remaining != 0 {
            return json!({"state":"listening","seconds":self.remaining.div_ceil(self.rate),"left":self.remaining});
        }
        if self.peak >= 0.99 {
            return json!({"state":"hot"});
        }
        // Reject low background noise and isolated cable clicks. Never boost silence.
        if self.active_samples < self.rate / 10 || self.peak < 0.032 {
            return json!({"state":"quiet"});
        }
        let peak_db = 20.0 * self.peak.log10();
        let gain = (TARGET_DBFS - peak_db).clamp(-24.0, 12.0);
        json!({"state":"ready", "peak":peak_db, "gain":(gain * 10.0).round() / 10.0})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_silence_noise_single_transients_and_clipping() {
        for (first, rest, expected) in [
            (0., 0., "quiet"),
            (-0.3, 0., "quiet"),
            (0.015, 0.015, "quiet"),
            (0.99, 0.2, "hot"),
            (-1.1, 0.2, "hot"),
        ] {
            let mut probe = InputLevel::new(48000);
            probe.push(first);
            for _ in 1..48000 * SECONDS {
                probe.push(rest);
            }
            assert_eq!(probe.report()["state"], expected);
        }
    }

    #[test]
    fn captures_short_peaks_and_limits_positive_gain() {
        for rate in [44100, 48000, 96000] {
            let mut probe = InputLevel::new(rate);
            for _ in 0..rate * SECONDS - 1 {
                probe.push(0.04);
            }
            assert_eq!(probe.report()["seconds"], 1);
            probe.push(-0.5);
            probe.push(1.0); // after the window
            assert_eq!(probe.report()["gain"], -6.0);
            let mut quiet = InputLevel::new(rate);
            for _ in 0..rate * SECONDS {
                quiet.push(0.04);
            }
            assert_eq!(quiet.report()["gain"], 12.);
        }
    }
}
