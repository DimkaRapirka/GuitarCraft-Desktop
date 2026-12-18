//! DI transport for both device backends. Cache only the next 3 ms of the
//! outgoing signal so the old recording can leave the audio thread at once.
pub(super) struct Player {
    clip: Box<Vec<f32>>,
    pos: usize,
    playing: bool,
    tail: Vec<f32>,
    fade: usize,
}

impl Player {
    pub fn new(sr: u32) -> Self {
        let n = (sr as usize * 3 / 1000).max(1);
        Self {
            clip: Box::default(),
            pos: 0,
            playing: false,
            tail: vec![0.; n],
            fade: n,
        }
    }

    #[inline]
    fn next(&mut self) -> f32 {
        let mut sample = 0.;
        if self.playing && !self.clip.is_empty() {
            sample = self.clip[self.pos];
            self.pos += 1;
            if self.pos == self.clip.len() {
                self.pos = 0;
            }
        }
        if self.fade < self.tail.len() {
            let wet = self.fade as f32 / self.tail.len() as f32;
            sample = self.tail[self.fade] * (1. - wet) + sample * wet;
            self.fade += 1;
        }
        sample
    }

    fn transition(&mut self) {
        for i in 0..self.tail.len() {
            // next() reads at or beyond i, even on an interrupted fade.
            self.tail[i] = self.next();
        }
        self.fade = 0;
        self.pos = 0;
    }

    pub fn replace(&mut self, clip: Box<Vec<f32>>) -> Box<Vec<f32>> {
        if self.playing {
            self.transition();
        }
        self.pos = 0;
        std::mem::replace(&mut self.clip, clip)
    }

    pub fn transport(&mut self, play: bool, restart: bool) {
        if self.playing != play || (play && restart) {
            self.transition();
            self.playing = play;
        }
    }

    pub fn position(&self) -> u64 {
        self.pos as u64
    }

    pub fn render(&mut self, out: &mut [f32]) {
        if !self.playing && self.fade == self.tail.len() {
            out.fill(0.);
            return;
        }
        for sample in out {
            *sample = self.next();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{decode_file, resample};

    #[test]
    fn stop_restart_and_switches_are_ramped_across_buffers() {
        let mut p = Player::new(48000);
        p.replace(Box::new(vec![1.; 11]));
        p.transport(true, true);
        let mut y = [0.; 172];
        p.render(&mut y);
        assert_eq!((y[0], y[171]), (0., 1.));
        assert_eq!(p.position(), 172 % 11);
        p.replace(Box::new(vec![-1.; 7]));
        p.render(&mut y[..50]);
        let last = y[49];
        p.replace(Box::new(vec![-0.5; 23]));
        p.render(&mut y);
        assert!((y[0] - last).abs() < 0.02);
        assert_eq!(y[171], -0.5);
        p.transport(false, false);
        p.render(&mut y);
        assert_eq!((y[0], y[171]), (-0.5, 0.));
        p.transport(true, true);
        p.render(&mut y);
        assert_eq!((y[0], y[171]), (0., -0.5));
        assert_eq!(p.position(), 172 % 23);
    }

    #[test]
    fn all_recorded_loops_decode_and_repeat_at_session_rates() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/assets/di");
        let items: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../../../app/assets/di/loops.json")).unwrap();
        let mut count = 0;
        for row in items.iter().filter(|v| v["group"] != "classic") {
            let file = row["file"].as_str().unwrap();
            let (samples, sr) = decode_file(root.join(file).to_str().unwrap()).unwrap();
            let bpm = row["bpm"].as_f64().unwrap();
            assert_eq!(sr, 48000);
            assert_eq!(samples.len(), (sr as f64 * 960. / bpm).round() as usize);
            let rms = (samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt();
            assert!((0.031..0.07).contains(&rms), "{file} RMS {rms}");
            assert!(samples.iter().all(|v| v.abs() < 0.5));
            for rate in [44100, 48000, 96000] {
                let x = resample(&samples, sr as f32, rate as f32);
                assert!((x[0] - x[x.len() - 1]).abs() < 0.0001, "{file}");
                let len = x.len();
                let mut p = Player::new(rate);
                p.replace(Box::new(x));
                p.transport(true, false);
                let mut both = vec![0.; 2 * len];
                for block in both.chunks_mut(511) {
                    p.render(block);
                }
                assert_eq!(p.position(), 0);
                assert_eq!(both[512..len], both[len + 512..]);
            }
            count += 1;
        }
        assert_eq!(count, 8);
    }
}
