//! Clicks, playback and the microphone. Every click is a trimmed recording of a real object.
use std::io::Cursor;
use std::sync::{Arc, Mutex};

const SR: f64 = 44_100.0;

macro_rules! bank { ($($n:literal),* $(,)?) => { [$(($n, include_bytes!(concat!("../assets/sounds/", $n, ".wav")) as &[u8])),*] } }
static BANK: [(&str, &[u8]); 27] = bank![
    "wood0", "wood1", "wood2", "wood3", "wood4", "plank0", "plank1", "plank2", "plank3", "plate0", "plate1", "plate2", "plate3", "heavy0",
    "heavy1", "heavy2", "tin0", "tin1", "tin2", "soft0", "soft1", "soft2", "latch", "click", "ting", "book", "page",
];

/// Samples to take turns with, pitch, level, delay in ms
type Part = (&'static [&'static str], f64, f32, f64);

const WOOD: &[&str] = &["wood0", "wood1", "wood2", "wood3", "wood4"];
const PLANK: &[&str] = &["plank0", "plank1", "plank2", "plank3"];
const PLATE: &[&str] = &["plate0", "plate1", "plate2", "plate3"];
const HEAVY: &[&str] = &["heavy0", "heavy1", "heavy2"];
const TIN: &[&str] = &["tin0", "tin1", "tin2"];
const SOFT: &[&str] = &["soft0", "soft1", "soft2"];

fn recipe(kit: &str, name: &str) -> &'static [Part] {
    match (kit, name) {
        (_, "page") => &[(&["page"], 1.3, 0.35, 0.0)],
        (_, "full") => &[(&["ting"], 1.0, 0.3, 0.0), (&["ting"], 1.335, 0.3, 90.0)],
        ("Metal", "tap") => &[(PLATE, 1.1, 0.32, 0.0)],
        ("Metal", "nav") => &[(TIN, 1.6, 0.5, 0.0)],
        ("Metal", "rat") => &[(&["latch", "plate0", "plate2"], 1.45, 0.24, 0.0)],
        ("Metal", "on") => &[(&["latch"], 1.1, 0.42, 0.0), (&["plate1"], 1.4, 0.3, 45.0)],
        ("Metal", "off") => &[(&["plate1"], 1.2, 0.3, 0.0), (&["latch"], 0.85, 0.42, 45.0)],
        ("Metal", "check") => &[(&["click"], 1.2, 0.6, 0.0), (PLATE, 1.5, 0.22, 40.0)],
        ("Metal", "lock") => &[(TIN, 0.85, 0.75, 0.0), (&["latch"], 0.8, 0.5, 25.0)],
        ("Metal", "key") => &[(PLATE, 1.7, 0.12, 0.0)],
        ("Soft", "tap") => &[(SOFT, 1.9, 0.6, 0.0)],
        ("Soft", "nav") => &[(SOFT, 1.4, 0.7, 0.0)],
        ("Soft", "rat") => &[(SOFT, 2.8, 0.4, 0.0)],
        ("Soft", "on") => &[(&["soft0"], 1.6, 0.6, 0.0), (&["soft1"], 2.2, 0.55, 45.0)],
        ("Soft", "off") => &[(&["soft1"], 2.1, 0.5, 0.0), (&["soft0"], 1.4, 0.6, 45.0)],
        ("Soft", "check") => &[(&["book"], 1.5, 0.6, 0.0)],
        ("Soft", "lock") => &[(&["book"], 0.95, 0.8, 0.0)],
        ("Soft", "key") => &[(SOFT, 2.5, 0.25, 0.0)],
        (_, "tap") => &[(WOOD, 1.7, 0.5, 0.0)],
        (_, "nav") => &[(PLANK, 1.5, 0.5, 0.0)],
        (_, "rat") => &[(WOOD, 2.7, 0.3, 0.0)],
        (_, "on") => &[(&["wood1"], 1.5, 0.5, 0.0), (&["wood3"], 2.1, 0.5, 45.0)],
        (_, "off") => &[(&["wood3"], 2.0, 0.45, 0.0), (&["wood1"], 1.35, 0.5, 45.0)],
        (_, "check") => &[(PLANK, 1.9, 0.6, 0.0), (&["latch"], 1.2, 0.25, 30.0)],
        (_, "lock") => &[(HEAVY, 1.2, 0.85, 0.0), (&["latch"], 1.0, 0.3, 20.0)],
        (_, "key") => &[(WOOD, 2.4, 0.2, 0.0)],
        _ => &[],
    }
}

struct Voice {
    data: Arc<Vec<f32>>,
    pos: f64,
    step: f64,
    gain: f32,
    wait: usize,
}

struct Tape {
    data: Arc<Vec<i16>>,
    pos: f64,
    step: f64,
    gain: f32,
}

#[derive(Default)]
struct Mixer {
    voices: Vec<Voice>,
    tape: Option<Tape>,
}

impl Mixer {
    fn next(&mut self) -> f32 {
        let mut out = 0.0;
        self.voices.retain_mut(|v| {
            if v.wait > 0 {
                v.wait -= 1;
                return true;
            }
            let i = v.pos as usize;
            let Some(&a) = v.data.get(i) else { return false };
            let b = v.data.get(i + 1).copied().unwrap_or(0.0);
            out += (a + (b - a) * v.pos.fract() as f32) * v.gain;
            v.pos += v.step;
            true
        });
        if let Some(t) = &mut self.tape {
            let i = t.pos as usize;
            if let Some(&a) = t.data.get(i) {
                let b = t.data.get(i + 1).copied().unwrap_or(a);
                out += (a as f32 + (b as f32 - a as f32) * t.pos.fract() as f32) / 32768.0 * t.gain;
                t.pos += t.step;
            } else {
                self.tape = None;
            }
        }
        // Rounds off peaks when several clicks land together
        out.tanh()
    }
}

pub struct Audio {
    bank: Vec<(&'static str, Arc<Vec<f32>>)>,
    mix: Arc<Mutex<Mixer>>,
    stream: Option<cpal::Stream>,
    out_rate: f64,
    turn: usize,
    seed: u32,
    silent: bool,
    failed: bool,
}

impl Audio {
    pub fn new() -> Self {
        let bank = BANK
            .iter()
            .map(|(n, b)| {
                let w = hound::WavReader::new(Cursor::new(*b)).expect("bundled sound");
                (*n, Arc::new(w.into_samples::<i16>().map(|s| s.unwrap_or(0) as f32 / 32768.0).collect()))
            })
            .collect();
        let silent = std::env::var_os("MECANOTES_SILENT").is_some();
        Audio { bank, mix: Default::default(), stream: None, out_rate: 48_000.0, turn: 0, seed: 0x9e37_79b9, silent, failed: false }
    }

    /// Opened on the first click: browsers refuse to play anything before one.
    fn open(&mut self) -> bool {
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        if self.silent || self.failed {
            return false;
        }
        if self.stream.is_some() {
            return true;
        }
        let mut go = || -> Option<cpal::Stream> {
            let dev = cpal::default_host().default_output_device()?;
            let cfg = dev.default_output_config().ok()?;
            self.out_rate = cfg.sample_rate() as f64;
            let ch = cfg.channels() as usize;
            let base: cpal::StreamConfig = cfg.into();
            // A short buffer keeps a click close to the tap that caused it; some devices only take their own size
            for size in [cpal::BufferSize::Fixed(512), cpal::BufferSize::Default] {
                let mut c = base.clone();
                c.buffer_size = size;
                let mix = self.mix.clone();
                let made = dev.build_output_stream(
                    c,
                    move |out: &mut [f32], _: &_| {
                        let mut m = mix.lock().unwrap_or_else(|e| e.into_inner());
                        for f in out.chunks_mut(ch) {
                            f.fill(m.next());
                        }
                    },
                    |e| eprintln!("audio out: {e}"),
                    None,
                );
                if let Ok(s) = made {
                    if s.play().is_ok() {
                        return Some(s);
                    }
                }
            }
            None
        };
        self.stream = go();
        self.failed = self.stream.is_none();
        self.stream.is_some()
    }

    fn rnd(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed as f32 / u32::MAX as f32
    }

    /// Two clicks are never quite the same: samples rotate, pitch and level wander a little.
    pub fn click(&mut self, kit: &str, name: &str, level: f32) {
        if level <= 0.0 || !self.open() {
            return;
        }
        for &(names, pitch, gain, delay) in recipe(kit, name) {
            self.turn += 1;
            let pick = names[self.turn % names.len()];
            let Some(data) = self.bank.iter().find(|b| b.0 == pick).map(|b| b.1.clone()) else { continue };
            let (p, g) = (0.97 + self.rnd() as f64 * 0.06, 0.9 + self.rnd() * 0.2);
            let v = Voice { data, pos: 0.0, step: SR / self.out_rate * pitch * p, gain: gain * g * level, wait: (delay * self.out_rate / 1000.0) as usize };
            self.mix.lock().unwrap_or_else(|e| e.into_inner()).voices.push(v);
        }
    }

    pub fn play(&mut self, data: Arc<Vec<i16>>, rate: u32, at: f32, speed: f64) -> bool {
        let ok = self.open();
        let pos = data.len() as f64 * at.clamp(0.0, 1.0) as f64;
        let gain = boost(&data);
        self.mix.lock().unwrap_or_else(|e| e.into_inner()).tape = Some(Tape { data, pos, step: rate as f64 / self.out_rate * speed, gain });
        ok
    }

    /// Stands in for the sound card when tests run without one.
    pub fn pretend(&self, dt: f64) {
        if self.silent {
            let mut m = self.mix.lock().unwrap();
            for _ in 0..(dt * self.out_rate) as usize {
                m.next();
            }
        }
    }

    pub fn stop(&self) {
        self.mix.lock().unwrap_or_else(|e| e.into_inner()).tape = None;
    }

    /// How far through the tape is, 0 to 1. None once it has run out.
    pub fn progress(&self) -> Option<f32> {
        let m = self.mix.lock().unwrap_or_else(|e| e.into_inner());
        m.tape.as_ref().map(|t| (t.pos / t.data.len().max(1) as f64) as f32)
    }
}

pub fn read_wav(bytes: &[u8]) -> Option<(Vec<i16>, u32)> {
    let r = hound::WavReader::new(Cursor::new(bytes)).ok()?;
    let rate = r.spec().sample_rate;
    Some((r.into_samples::<i16>().map_while(Result::ok).collect(), rate))
}

/// Brings a quiet recording up to a normal level, within reason: hiss gets louder too.
fn boost(d: &[i16]) -> f32 {
    let peak = d.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0) as f32 / 32768.0;
    (0.8 / peak.max(0.001)).clamp(1.0, 12.0)
}

/// Cuts every quiet stretch down to a fifth of a second.
pub fn skip_silence(d: &[i16], rate: u32) -> Vec<i16> {
    let (win, keep) = ((rate / 50).max(1) as usize, 10);
    let mut quiet = 0;
    let mut out = Vec::with_capacity(d.len());
    for w in d.chunks(win) {
        let peak = w.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        quiet = if peak < 500 { quiet + 1 } else { 0 };
        if quiet <= keep {
            out.extend_from_slice(w);
        }
    }
    out
}

/// Squeezes any number of peaks into `n` bars, loudest at full height.
pub fn bars(peaks: &[f32], n: usize) -> Vec<f32> {
    if peaks.is_empty() {
        return vec![0.08; n];
    }
    let v: Vec<f32> = (0..n)
        .map(|i| {
            let a = i * peaks.len() / n;
            let b = ((i + 1) * peaks.len() / n).max(a + 1).min(peaks.len());
            peaks[a.min(b - 1)..b].iter().fold(0.0f32, |m, &x| m.max(x))
        })
        .collect();
    let top = v.iter().fold(0.01f32, |m, &x| m.max(x));
    v.iter().map(|x| (x / top).sqrt().max(0.08)).collect()
}

/// Turns microphone samples into the saved ones: high-pass, gentle gate, then down to the wanted rate.
pub struct Shaper {
    step: f32,
    phase: f32,
    acc: f32,
    n: f32,
    clean: bool,
    lp: f32,
    env: f32,
    gate: f32,
    floor: f32,
    hz: f32,
}

impl Shaper {
    pub fn new(from: u32, to: u32, clean: bool) -> Self {
        Shaper { step: to as f32 / from as f32, phase: 0.0, acc: 0.0, n: 0.0, clean, lp: 0.0, env: 0.0, gate: 1.0, floor: 0.002, hz: from as f32 }
    }
    pub fn run(&mut self, input: &[f32], out: &mut Vec<i16>) -> f32 {
        let mut peak = 0.0f32;
        let lp = 1.0 - (-std::f32::consts::TAU * 90.0 / self.hz).exp();
        for &x in input {
            let mut x = x;
            if self.clean {
                self.lp += (x - self.lp) * lp;
                x -= self.lp;
                self.env = (self.env * (1.0 - 12.0 / self.hz)).max(x.abs());
                // Follows the room's own noise, slowly upwards and at once downwards. Never above a soft voice
                self.floor = (self.floor * (1.0 + 0.23 / self.hz)).min(self.env).clamp(0.0003, 0.008);
                let want = if self.env > self.floor * 2.5 { 1.0 } else { 0.3 };
                self.gate += (want - self.gate) * (60.0 / self.hz);
                x *= self.gate;
            }
            peak = peak.max(x.abs());
            self.acc += x;
            self.n += 1.0;
            self.phase += self.step;
            if self.phase >= 1.0 {
                self.phase -= 1.0;
                out.push((self.acc / self.n * 32767.0).clamp(-32768.0, 32767.0) as i16);
                self.acc = 0.0;
                self.n = 0.0;
            }
        }
        peak
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_has_samples() {
        let a = Audio::new();
        for kit in ["Wood", "Metal", "Soft"] {
            for n in ["tap", "nav", "rat", "on", "off", "check", "lock", "key", "page", "full"] {
                let r = recipe(kit, n);
                assert!(!r.is_empty(), "{kit} {n}");
                for s in r.iter().flat_map(|p| p.0) {
                    let d = &a.bank.iter().find(|b| b.0 == *s).unwrap_or_else(|| panic!("{s}")).1;
                    assert!(d.len() > 500 && d.iter().any(|x| x.abs() > 0.5), "{s}");
                }
            }
        }
    }

    #[test]
    fn shaper_halves_the_rate_and_keeps_speech_level() {
        let tone: Vec<f32> = (0..48_000).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5).collect();
        let mut out = vec![];
        let peak = Shaper::new(48_000, 16_000, true).run(&tone, &mut out);
        assert!((out.len() as i32 - 16_000).abs() < 3);
        assert!(peak > 0.45 && out.iter().any(|&s| s > 14_000));
    }

    #[test]
    fn a_soft_voice_gets_through_and_plays_back_loud() {
        let soft: Vec<f32> = (0..96_000).map(|i| (i as f32 * 300.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.015).collect();
        let mut out = vec![];
        Shaper::new(48_000, 48_000, true).run(&soft, &mut out);
        let peak = out[48_000..].iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!(peak > 400, "{peak}");
        assert!(boost(&out) * peak as f32 / 32768.0 > 0.15);
        assert_eq!(boost(&[30_000]), 1.0);
    }

    #[test]
    fn silence_is_skipped_but_sound_is_not() {
        let mut d = vec![8000i16; 16_000];
        d.extend(vec![0; 32_000]);
        d.extend(vec![8000i16; 16_000]);
        let s = skip_silence(&d, 16_000);
        assert!(s.len() < 36_000 && s.iter().filter(|&&x| x == 8000).count() == 32_000);
    }

    #[test]
    fn mixer_finishes_voices_and_tape() {
        let mut m = Mixer::default();
        m.voices.push(Voice { data: Arc::new(vec![0.5; 10]), pos: 0.0, step: 1.0, gain: 1.0, wait: 3 });
        m.tape = Some(Tape { data: Arc::new(vec![1000; 20]), pos: 0.0, step: 1.0, gain: 1.0 });
        let v: Vec<f32> = (0..30).map(|_| m.next()).collect();
        assert!(v[0] < 0.1 && v[5] > 0.4 && v[29] == 0.0);
        assert!(m.voices.is_empty() && m.tape.is_none());
    }
}
