//! Williams Electronics 1983 Sinistar sound synthesizer + authentic HC-55516 CVSD speech decoder.
//!
//! Decodes the original digitized Sinistar voice clips extracted from `reference/sinistar/SPEECH.ASM`
//! ("BEWARE, I LIVE!", "I HUNGER!", "RUN, COWARD!", "I AM SINISTAR!", *ROAR*) at the exact
//! 6808 hardware bit clock (~16,450 Hz) and mixes them with Williams 8-bit DAC sound effects over `cpal`.
//! Gracefully degrades to silent mode if no audio output device is available.

#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::speech_data::{
    CVSD_AM, CVSD_BEWARE, CVSD_COWARD, CVSD_HUNGER, CVSD_I, CVSD_LIVE, CVSD_ROAR, CVSD_RUN,
    CVSD_SINISTAR,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundEffect {
    GameStart,
    PlayerLaser,
    SinibombFire,
    CrystalCollect,
    WorkerDie,
    WarriorDie,
    WarriorShot,
    PlanetoidHit,
    PlanetoidShatter,
    SinistarPieceAdd,
    SinistarHit,
    SinistarDie,
    PlayerDie,
    Warp,
    ExtraShip,
    Credit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpeechPhrase {
    IAmSinistar,
    BewareILive,
    IHunger,
    BewareCoward,
    RunCoward,
    RunRunRun,
    IHungerCoward,
    Roar,
}

#[derive(Clone, Copy)]
enum SpeechSegment {
    Clip(&'static [u8]),
    Pause(f32),
}

impl SpeechPhrase {
    fn segments(self) -> Vec<SpeechSegment> {
        use SpeechSegment::{Clip, Pause};
        match self {
            SpeechPhrase::IAmSinistar => vec![Clip(CVSD_I), Clip(CVSD_AM), Clip(CVSD_SINISTAR)],
            SpeechPhrase::BewareILive => vec![Clip(CVSD_BEWARE), Pause(0.14), Clip(CVSD_I), Clip(CVSD_LIVE)],
            SpeechPhrase::IHunger => vec![Clip(CVSD_I), Clip(CVSD_HUNGER)],
            SpeechPhrase::BewareCoward => vec![Clip(CVSD_BEWARE), Pause(0.06), Clip(CVSD_COWARD)],
            SpeechPhrase::RunCoward => vec![Clip(CVSD_RUN), Pause(0.05), Clip(CVSD_COWARD)],
            SpeechPhrase::RunRunRun => vec![Clip(CVSD_RUN), Pause(0.04), Clip(CVSD_RUN), Pause(0.04), Clip(CVSD_RUN)],
            SpeechPhrase::IHungerCoward => vec![Clip(CVSD_I), Clip(CVSD_HUNGER), Pause(0.12), Clip(CVSD_COWARD)],
            SpeechPhrase::Roar => vec![Clip(CVSD_ROAR)],
        }
    }
}

/// Real-time Harris HC-55516 CVSD speech decoder matching Sinistar's 6808 sound board (~16,450 bps).
struct CvsdDecoder {
    queue: Vec<SpeechSegment>,
    seg_idx: usize,
    byte_idx: usize,
    bit_idx: u8,
    pause_rem: f32,
    phase_acc: f32,
    shift_reg: u8,
    syl: f32,
    integ: f32,
    lp: f32,
    dc: f32,
    active: bool,
    env_level: f32,
}

impl CvsdDecoder {
    const CVSD_CLOCK_HZ: f32 = 16_450.0;

    fn new() -> Self {
        Self {
            queue: Vec::new(),
            seg_idx: 0,
            byte_idx: 0,
            bit_idx: 0,
            pause_rem: 0.0,
            phase_acc: 0.0,
            shift_reg: 0xAA,
            syl: 0.02,
            integ: 0.0,
            lp: 0.0,
            dc: 0.0,
            active: false,
            env_level: 0.0,
        }
    }

    fn start(&mut self, phrase: SpeechPhrase) {
        self.queue = phrase.segments();
        self.seg_idx = 0;
        self.byte_idx = 0;
        self.bit_idx = 0;
        self.pause_rem = 0.0;
        self.phase_acc = 0.0;
        self.shift_reg = 0xAA;
        self.syl = 0.02;
        self.integ = 0.0;
        self.lp = 0.0;
        self.dc = 0.0;
        self.active = !self.queue.is_empty();
        self.env_level = 0.0;
    }

    fn step_bit(&mut self, bit: u8) {
        self.shift_reg = ((self.shift_reg << 1) | (bit & 1)) & 0x07;
        // HC-55516 syllabic filter: 3 consecutive matching bits increase step size
        let coincidence = self.shift_reg == 0x00 || self.shift_reg == 0x07;
        if coincidence {
            self.syl = self.syl * 0.996 + 0.004 * 1.0;
        } else {
            self.syl *= 0.996;
        }
        let step = 0.003 + self.syl * 0.14;
        // Leaky integrator
        self.integ *= 0.935;
        if bit != 0 {
            self.integ += step;
        } else {
            self.integ -= step;
        }
        self.integ = self.integ.clamp(-1.0, 1.0);
    }

    fn sample(&mut self, dt: f32) -> f32 {
        if !self.active {
            self.env_level *= 0.95;
            return 0.0;
        }

        let mut raw = 0.0;
        while self.seg_idx < self.queue.len() {
            match self.queue[self.seg_idx] {
                SpeechSegment::Pause(dur) => {
                    if self.pause_rem <= 0.0 {
                        self.pause_rem = dur;
                    }
                    self.pause_rem -= dt;
                    self.integ *= 0.96;
                    raw = self.integ;
                    if self.pause_rem <= 0.0 {
                        self.pause_rem = 0.0;
                        self.seg_idx += 1;
                    }
                    break;
                }
                SpeechSegment::Clip(bytes) => {
                    self.phase_acc += Self::CVSD_CLOCK_HZ * dt;
                    while self.phase_acc >= 1.0 {
                        self.phase_acc -= 1.0;
                        if self.byte_idx >= bytes.len() {
                            self.seg_idx += 1;
                            self.byte_idx = 0;
                            self.bit_idx = 0;
                            break;
                        }
                        let b = bytes[self.byte_idx];
                        let bit = (b >> self.bit_idx) & 1;
                        self.step_bit(bit);
                        self.bit_idx += 1;
                        if self.bit_idx >= 8 {
                            self.bit_idx = 0;
                            self.byte_idx += 1;
                        }
                    }
                    raw = self.integ;
                    break;
                }
            }
        }

        if self.seg_idx >= self.queue.len() {
            self.active = false;
        }

        // Gentle DC blocker + low-pass reconstruction filter
        self.dc = self.dc * 0.995 + raw * 0.005;
        let centered = raw - self.dc;
        self.lp = self.lp * 0.72 + centered * 0.28;
        self.env_level = self.env_level * 0.985 + self.lp.abs() * 0.015;
        (self.lp * 1.45).clamp(-0.95, 0.95)
    }
}

#[derive(Clone)]
struct Voice {
    effect: SoundEffect,
    t: f32,
    duration: f32,
    phase: f32,
    phase2: f32,
    lfsr: u32,
    gain: f32,
}

impl Voice {
    fn new(effect: SoundEffect) -> Self {
        let (duration, gain) = match effect {
            SoundEffect::GameStart => (0.75, 0.30),
            SoundEffect::PlayerLaser => (0.11, 0.22),
            SoundEffect::SinibombFire => (0.34, 0.30),
            SoundEffect::CrystalCollect => (0.24, 0.26),
            SoundEffect::WorkerDie => (0.24, 0.26),
            SoundEffect::WarriorDie => (0.34, 0.30),
            SoundEffect::WarriorShot => (0.14, 0.18),
            SoundEffect::PlanetoidHit => (0.12, 0.22),
            SoundEffect::PlanetoidShatter => (0.42, 0.30),
            SoundEffect::SinistarPieceAdd => (0.22, 0.24),
            SoundEffect::SinistarHit => (0.48, 0.36),
            SoundEffect::SinistarDie => (1.65, 0.42),
            SoundEffect::PlayerDie => (0.72, 0.36),
            SoundEffect::Warp => (1.10, 0.32),
            SoundEffect::ExtraShip => (0.78, 0.32),
            SoundEffect::Credit => (0.22, 0.24),
        };
        Self {
            effect,
            t: 0.0,
            duration,
            phase: 0.0,
            phase2: 0.0,
            lfsr: 0xACE1_u32 ^ ((effect as u32).wrapping_mul(0x9E37)),
            gain,
        }
    }

    #[inline]
    fn next_noise(&mut self) -> f32 {
        let bit = ((self.lfsr >> 0) ^ (self.lfsr >> 2) ^ (self.lfsr >> 3) ^ (self.lfsr >> 5)) & 1;
        self.lfsr = (self.lfsr >> 1) | (bit << 15);
        if (self.lfsr & 1) != 0 { 1.0 } else { -1.0 }
    }

    #[inline]
    fn sample(&mut self, dt: f32) -> f32 {
        let p = (self.t / self.duration).clamp(0.0, 1.0);
        let env = 1.0 - p;
        let out = match self.effect {
            SoundEffect::GameStart => {
                let notes = [220.0, 261.6, 329.6, 440.0, 523.2, 659.3, 880.0, 1046.5];
                let idx = ((self.t * 12.0) as usize).min(notes.len() - 1);
                self.phase += notes[idx] * dt;
                let sq = if self.phase.fract() < 0.5 { 1.0 } else { -1.0 };
                sq * (0.35 + 0.65 * env)
            }
            SoundEffect::PlayerLaser => {
                // Crisp Williams descending laser zap
                let freq = 1480.0 * (1.0 - 0.78 * p) + 120.0 * (self.t * 140.0).sin();
                self.phase += freq.max(120.0) * dt;
                let sq = if self.phase.fract() < 0.35 { 1.0 } else { -1.0 };
                sq * env
            }
            SoundEffect::SinibombFire => {
                // Pulsing homing-missile whoosh
                let freq = 260.0 + 380.0 * (1.0 - p) + 95.0 * (self.t * 68.0).sin();
                self.phase += freq.max(80.0) * dt;
                let sq = if self.phase.fract() < 0.5 { 1.0 } else { -1.0 };
                (sq * 0.55 + self.next_noise() * 0.45) * env
            }
            SoundEffect::CrystalCollect => {
                // Sparkling ascending 4-note crystal chime
                let notes = [659.25, 880.0, 1174.66, 1567.98];
                let idx = ((p * 4.0) as usize).min(3);
                self.phase += notes[idx] * dt;
                let sq = if self.phase.fract() < 0.45 { 1.0 } else { -1.0 };
                sq * env
            }
            SoundEffect::WorkerDie => {
                let freq = 520.0 * (1.0 - 0.80 * p) + 140.0 * (self.t * 60.0).sin();
                self.phase += freq.max(50.0) * dt;
                let sq = if self.phase.fract() < 0.5 { 1.0 } else { -1.0 };
                (sq * 0.45 + self.next_noise() * 0.55) * env
            }
            SoundEffect::WarriorDie => {
                let freq = 420.0 * (1.0 - 0.85 * p) + 110.0 * (self.t * 48.0).sin();
                self.phase += freq.max(40.0) * dt;
                let sq = if self.phase.fract() < 0.5 { 1.0 } else { -1.0 };
                (sq * 0.40 + self.next_noise() * 0.60) * env
            }
            SoundEffect::WarriorShot => {
                let freq = 920.0 * (1.0 - 0.65 * p);
                self.phase += freq.max(180.0) * dt;
                let sq = if self.phase.fract() < 0.3 { 1.0 } else { -1.0 };
                sq * env
            }
            SoundEffect::PlanetoidHit => {
                let freq = 150.0 * (1.0 - 0.55 * p);
                self.phase += freq.max(40.0) * dt;
                let sq = if self.phase.fract() < 0.5 { 1.0 } else { -1.0 };
                (sq * 0.5 + self.next_noise() * 0.5) * env * env
            }
            SoundEffect::PlanetoidShatter => {
                let freq = 220.0 * (1.0 - 0.8 * p) + 60.0 * (self.t * 32.0).sin();
                self.phase += freq.max(30.0) * dt;
                let sq = if self.phase.fract() < 0.5 { 1.0 } else { -1.0 };
                (sq * 0.35 + self.next_noise() * 0.65) * env
            }
            SoundEffect::SinistarPieceAdd => {
                let freq = 280.0 + 340.0 * p;
                self.phase += freq * dt;
                let sq = if self.phase.fract() < 0.5 { 1.0 } else { -1.0 };
                sq * env
            }
            SoundEffect::SinistarHit => {
                // Deep resonant impact + metallic screech
                let freq = 320.0 * (1.0 - 0.82 * p) + 180.0 * (self.t * 75.0).sin();
                self.phase += freq.max(35.0) * dt;
                let sq = if self.phase.fract() < 0.5 { 1.0 } else { -1.0 };
                (sq * 0.45 + self.next_noise() * 0.55) * (1.0 - p * 0.8)
            }
            SoundEffect::SinistarDie => {
                // Epic cascading Williams boss explosion
                let pulse = (self.t * 14.0).sin().abs();
                let freq = 260.0 * (1.0 - 0.82 * p) + 120.0 * (self.t * 42.0).sin();
                self.phase += freq.max(28.0) * dt;
                let sq = if self.phase.fract() < 0.5 { 1.0 } else { -1.0 };
                (sq * 0.38 + self.next_noise() * 0.62) * (0.45 + 0.55 * pulse) * (1.0 - p * 0.75)
            }
            SoundEffect::PlayerDie => {
                let freq = 380.0 * (1.0 - 0.88 * p) + 95.0 * (self.t * 45.0).sin();
                self.phase += freq.max(30.0) * dt;
                let sq = if self.phase.fract() < 0.5 { 1.0 } else { -1.0 };
                (sq * 0.42 + self.next_noise() * 0.58) * (1.0 - p * 0.82)
            }
            SoundEffect::Warp => {
                // Rising hyperdrive shimmer into next zone
                let freq = 140.0 + 1150.0 * p * p + 140.0 * (self.t * 90.0).sin();
                self.phase += freq * dt;
                self.phase2 += 24.0 * dt;
                let gate = if self.phase2.fract() < 0.6 { 1.0 } else { 0.3 };
                let sq = if self.phase.fract() < 0.5 { 1.0 } else { -1.0 };
                sq * gate * (1.0 - p * 0.5)
            }
            SoundEffect::ExtraShip => {
                let notes = [523.25, 659.25, 783.99, 1046.5, 783.99, 1046.5, 1318.5, 1568.0];
                let idx = ((self.t * 10.5) as usize).min(notes.len() - 1);
                self.phase += notes[idx] * dt;
                let sq = if self.phase.fract() < 0.5 { 1.0 } else { -1.0 };
                sq * (0.4 + 0.6 * env)
            }
            SoundEffect::Credit => {
                let freq = if p < 0.4 { 987.77 } else { 1318.51 };
                self.phase += freq * dt;
                let sq = if self.phase.fract() < 0.5 { 1.0 } else { -1.0 };
                sq * env
            }
        };

        self.t += dt;
        // Authentic 8-bit Williams DAC quantization
        (out * self.gain * 32.0).round() / 32.0
    }
}

struct SynthState {
    voices: Vec<Voice>,
    speech: CvsdDecoder,
    volume: f32,
}

pub struct AudioEngine {
    state: Arc<Mutex<SynthState>>,
    muted: Arc<AtomicBool>,
    speaking: Arc<AtomicBool>,
    speech_mouth: Arc<AtomicU8>,
    _stream: Option<cpal::Stream>,
}

impl AudioEngine {
    pub fn new() -> Self {
        let state = Arc::new(Mutex::new(SynthState {
            voices: Vec::with_capacity(24),
            speech: CvsdDecoder::new(),
            volume: 0.78,
        }));
        let muted = Arc::new(AtomicBool::new(false));
        let speaking = Arc::new(AtomicBool::new(false));
        let speech_mouth = Arc::new(AtomicU8::new(0));

        let stream = Self::open_stream(
            Arc::clone(&state),
            Arc::clone(&muted),
            Arc::clone(&speaking),
            Arc::clone(&speech_mouth),
        );

        Self {
            state,
            muted,
            speaking,
            speech_mouth,
            _stream: stream,
        }
    }

    fn open_stream(
        state: Arc<Mutex<SynthState>>,
        muted: Arc<AtomicBool>,
        speaking: Arc<AtomicBool>,
        speech_mouth: Arc<AtomicU8>,
    ) -> Option<cpal::Stream> {
        let host = cpal::default_host();
        let device = host.default_output_device()?;
        let config = device.default_output_config().ok()?;
        let sample_rate = config.sample_rate().0 as f32;
        let channels = config.channels() as usize;
        let dt = 1.0 / sample_rate.max(8000.0);

        let err_fn = |_err| {};
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => device
                .build_output_stream(
                    &config.into(),
                    move |data: &mut [f32], _| {
                        Self::render_f32(data, channels, dt, &state, &muted, &speaking, &speech_mouth);
                    },
                    err_fn,
                    None,
                )
                .ok()?,
            cpal::SampleFormat::I16 => device
                .build_output_stream(
                    &config.into(),
                    move |data: &mut [i16], _| {
                        let mut tmp = vec![0.0f32; data.len()];
                        Self::render_f32(&mut tmp, channels, dt, &state, &muted, &speaking, &speech_mouth);
                        for (dst, &s) in data.iter_mut().zip(tmp.iter()) {
                            *dst = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                        }
                    },
                    err_fn,
                    None,
                )
                .ok()?,
            cpal::SampleFormat::U16 => device
                .build_output_stream(
                    &config.into(),
                    move |data: &mut [u16], _| {
                        let mut tmp = vec![0.0f32; data.len()];
                        Self::render_f32(&mut tmp, channels, dt, &state, &muted, &speaking, &speech_mouth);
                        for (dst, &s) in data.iter_mut().zip(tmp.iter()) {
                            *dst = ((s.clamp(-1.0, 1.0) * 0.5 + 0.5) * u16::MAX as f32) as u16;
                        }
                    },
                    err_fn,
                    None,
                )
                .ok()?,
            _ => return None,
        };
        stream.play().ok()?;
        Some(stream)
    }

    fn render_f32(
        data: &mut [f32],
        channels: usize,
        dt: f32,
        state: &Arc<Mutex<SynthState>>,
        muted: &Arc<AtomicBool>,
        speaking: &Arc<AtomicBool>,
        speech_mouth: &Arc<AtomicU8>,
    ) {
        let is_muted = muted.load(Ordering::Relaxed);
        let Ok(mut st) = state.lock() else {
            data.fill(0.0);
            return;
        };
        let vol = if is_muted { 0.0 } else { st.volume };

        for frame in data.chunks_mut(channels) {
            let mut mix = 0.0f32;
            let mut i = 0;
            while i < st.voices.len() {
                mix += st.voices[i].sample(dt);
                if st.voices[i].t >= st.voices[i].duration {
                    st.voices.swap_remove(i);
                } else {
                    i += 1;
                }
            }
            let sp = st.speech.sample(dt);
            mix += sp * 0.62;
            let out = (mix * vol).clamp(-0.92, 0.92);
            for s in frame.iter_mut() {
                *s = out;
            }
        }

        speaking.store(st.speech.active, Ordering::Relaxed);
        let env = st.speech.env_level;
        let mf = if !st.speech.active || env < 0.04 {
            0
        } else if env < 0.14 {
            1
        } else {
            2
        };
        speech_mouth.store(mf, Ordering::Relaxed);
    }

    pub fn play(&self, effect: SoundEffect) {
        if self.muted.load(Ordering::Relaxed) {
            return;
        }
        if let Ok(mut st) = self.state.lock() {
            if st.voices.len() < 18 {
                st.voices.push(Voice::new(effect));
            }
        }
    }

    pub fn speak(&self, phrase: SpeechPhrase) {
        if let Ok(mut st) = self.state.lock() {
            st.speech.start(phrase);
        }
    }

    pub fn is_speaking(&self) -> bool {
        self.speaking.load(Ordering::Relaxed)
    }

    pub fn speech_mouth_frame(&self) -> usize {
        self.speech_mouth.load(Ordering::Relaxed) as usize
    }

    pub fn set_volume(&self, vol: f32) {
        if let Ok(mut st) = self.state.lock() {
            st.volume = vol.clamp(0.0, 1.0);
        }
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
    }
}
