//! Core 1983 Williams Electronics Sinistar game engine, AI, physics, scanner, and HUD.
//!
//! Speeds, acceleration, toroidal sector geometry, and Sinistar construction/combat rules
//! are modeled directly on the original 6809 arcade source (`SAM/EXECJNK.ASM`, `SAM/PLSHOOT.ASM`,
//! `WITT/SINI.ASM`, `WITT/SINIBOMB.ASM`, `WITT/STBLSINI.ASM`, `FALS/N1ALL.ASM`).

#![allow(dead_code)]

use std::f32::consts::{PI, TAU};

use crate::audio::{AudioEngine, SoundEffect, SpeechPhrase};
use crate::highscores::HighScores;
use crate::settings::UserSettings;
use crate::sprites::{
    SINISTAR_PIECES, SPR_CRYSTAL, SPR_EXPLO, SPR_PLANETS, SPR_PLANFRAG, SPR_PLAYER, SPR_PLSHOT,
    SPR_SINIBOMB, SPR_TURRET, SPR_WARRIOR, SPR_WARRSHOT, SPR_WORKER,
};
use crate::video::{
    COL_BLACK, COL_BLUE, COL_BLUE_GREY, COL_BURGUNDY, COL_CREAM, COL_CYAN, COL_DARK_GREY,
    COL_GREY, COL_ORANGE, COL_PURPLE, COL_RED, COL_SALMON, COL_TAN, COL_WHITE, COL_YELLOW,
    Framebuffer, HUD_H, PLAY_H, SCREEN_H, SCREEN_W, williams_color,
};

/// Toroidal sector dimensions (~4.27 × 4.41 screens, matching `SAM/EXECJNK.ASM` scanner ratios).
pub const WORLD_W: f32 = 1024.0;
pub const WORLD_H: f32 = 1024.0;

/// Tuned Williams Sinistar player physics (60 Hz) matching `SAM/EXECJNK.ASM` (`JOYRTP` max $7F -> 1/16 accel).
const PLAYER_MAX_SPEED: f32 = 2.35;
const PLAYER_ACCEL_FACTOR: f32 = 0.060;
const PLAYER_TURN_RATE: f32 = 0.24;
const PLAYER_LASER_SPEED: f32 = 5.2;
const PLAYER_FIRE_COOLDOWN: u32 = 10;
const MAX_SINIBOMBS: u8 = 20;

/// Sinistar construction & combat constants.
const SINISTAR_BUILD_PIECES: usize = 20;
const SINISTAR_KILL_HITS: usize = 13;

#[derive(Clone, Copy, Default)]
pub struct FrameInput {
    pub move_x: f32,
    pub move_y: f32,
    pub fire_held: bool,
    pub fire_pressed: bool,
    pub bomb_held: bool,
    pub bomb_pressed: bool,
    pub start_1p: bool,
    pub menu_up: bool,
    pub menu_down: bool,
    pub menu_left: bool,
    pub menu_right: bool,
    pub menu_confirm: bool,
    pub menu_back: bool,
    pub open_options: bool,
    pub pause: bool,
    pub toggle_mute: bool,
    pub toggle_scanlines: bool,
    pub toggle_fullscreen: bool,
    pub gamepad_connected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoneKind {
    Worker,
    Warrior,
    Planetoid,
    Void,
}

impl ZoneKind {
    pub fn from_zone(zone: u32) -> Self {
        match (zone.saturating_sub(1)) % 4 {
            0 => ZoneKind::Worker,
            1 => ZoneKind::Warrior,
            2 => ZoneKind::Planetoid,
            _ => ZoneKind::Void,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            ZoneKind::Worker => "WORKER ZONE",
            ZoneKind::Warrior => "WARRIOR ZONE",
            ZoneKind::Planetoid => "PLANETOID ZONE",
            ZoneKind::Void => "VOID ZONE",
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            ZoneKind::Worker => "WORKER",
            ZoneKind::Warrior => "WARRIOR",
            ZoneKind::Planetoid => "PLANET",
            ZoneKind::Void => "VOID",
        }
    }

    /// Exact zone border color from `ZCOLTBL` in `SAM/SAMTABLE.ASM`.
    pub fn color(self) -> u8 {
        match self {
            ZoneKind::Worker => COL_RED,
            ZoneKind::Warrior => COL_PURPLE,
            ZoneKind::Planetoid => COL_BLUE_GREY,
            ZoneKind::Void => COL_WHITE,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GameMode {
    Attract,
    ZoneIntro,
    Playing,
    SinistarDying,
    Warping,
    Paused,
    Options,
    HighScoreEntry,
    GameOver,
}

struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }

    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    fn f32(&mut self) -> f32 {
        (self.next_u32() & 0x00FF_FFFF) as f32 / 16_777_216.0
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + self.f32() * (hi - lo)
    }

    fn usize(&mut self, max: usize) -> usize {
        if max == 0 { 0 } else { (self.next_u32() as usize) % max }
    }
}

#[inline]
fn wrap_coord(v: f32, max: f32) -> f32 {
    v.rem_euclid(max)
}

/// Shortest signed delta from `a` to `b` on a toroidal axis of length `max`.
#[inline]
fn toroidal_delta(a: f32, b: f32, max: f32) -> f32 {
    let mut d = b - a;
    let half = max * 0.5;
    if d > half {
        d -= max;
    } else if d < -half {
        d += max;
    }
    d
}

#[inline]
fn wrap_angle(mut a: f32) -> f32 {
    while a > PI {
        a -= TAU;
    }
    while a < -PI {
        a += TAU;
    }
    a
}

#[inline]
fn dir_from_angle(angle: f32) -> (f32, f32) {
    // angle = 0 is UP (0, -1), increasing CW: right = PI/2 (1, 0)
    (angle.sin(), -angle.cos())
}

#[inline]
fn angle_from_vec(dx: f32, dy: f32) -> f32 {
    dx.atan2(-dy).rem_euclid(TAU)
}

#[inline]
fn sprite_idx_32(angle: f32) -> usize {
    ((angle.rem_euclid(TAU) / TAU * 32.0).round() as usize) % 32
}

#[inline]
fn sprite_idx_16(angle: f32) -> usize {
    ((angle.rem_euclid(TAU) / TAU * 16.0).round() as usize) % 16
}

struct Star {
    x: f32,
    y: f32,
    color: u8,
    parallax: f32,
}

struct Player {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    angle: f32,
    alive: bool,
    respawn_timer: u32,
    invuln_timer: u32,
    fire_cooldown: u32,
    bomb_cooldown: u32,
    thrusting: bool,
    sinibombs: u8,
}

struct Planetoid {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    kind: usize,
    crystals_left: u8,
    damage: u8,
    hp: u8,
    vib_timer: u8,
    radius: f32,
}

struct Crystal {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: u32,
}

struct Worker {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    angle: f32,
    carrying: bool,
    ai_timer: u32,
    mine_cooldown: u32,
}

struct Warrior {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    turret_angle: f32,
    fire_cooldown: u32,
    ai_timer: u32,
    orbit_sign: f32,
}

struct Sinistar {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    pieces: usize,
    hp_hits: usize,
    alive: bool,
    stun_timer: u32,
    flash_timer: u32,
    speech_cooldown: u32,
    roar_cooldown: u32,
    orbit_timer: u32,
    orbit_sign: f32,
    vib_timer: u8,
}

struct LaserShot {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    angle: f32,
    life: u32,
    from_player: bool,
}

struct Sinibomb {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    life: u32,
}

struct Particle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    color: u8,
    life: u32,
    max_life: u32,
    size: i32,
}

struct Explosion {
    x: f32,
    y: f32,
    timer: u32,
    max_timer: u32,
    big: bool,
}

struct FloatingScore {
    x: f32,
    y: f32,
    text: String,
    color: u8,
    timer: u32,
}

pub struct Game {
    mode: GameMode,
    prev_mode: GameMode,
    pub settings: UserSettings,
    highscores: HighScores,
    rng: Rng,
    frame: u32,
    state_timer: u32,

    score: u32,
    next_bonus_score: u32,
    lives: u8,
    zone: u32,

    cam_x: f32,
    cam_y: f32,
    cam_vx: f32,
    cam_vy: f32,

    stars: Vec<Star>,
    player: Player,
    sinistar: Sinistar,
    planetoids: Vec<Planetoid>,
    crystals: Vec<Crystal>,
    workers: Vec<Worker>,
    warriors: Vec<Warrior>,
    shots: Vec<LaserShot>,
    sinibombs: Vec<Sinibomb>,
    particles: Vec<Particle>,
    explosions: Vec<Explosion>,
    floating_scores: Vec<FloatingScore>,

    options_cursor: usize,
    hs_initials: [u8; 3],
    hs_cursor: usize,
    banner_msg: Option<(String, u8, u32)>,
    gamepad_connected: bool,
}

impl Game {
    pub fn new(settings: UserSettings) -> Self {
        let mut rng = Rng::new(0x1983_51A7);
        let stars = Self::init_stars(&mut rng);
        let mut g = Self {
            mode: GameMode::Attract,
            prev_mode: GameMode::Attract,
            settings,
            highscores: HighScores::load(),
            rng,
            frame: 0,
            state_timer: 0,
            score: 0,
            next_bonus_score: 20_000,
            lives: 3,
            zone: 1,
            cam_x: WORLD_W * 0.5,
            cam_y: WORLD_H * 0.5,
            cam_vx: 0.0,
            cam_vy: 0.0,
            stars,
            player: Self::new_player(),
            sinistar: Self::new_sinistar(0),
            planetoids: Vec::new(),
            crystals: Vec::new(),
            workers: Vec::new(),
            warriors: Vec::new(),
            shots: Vec::new(),
            sinibombs: Vec::new(),
            particles: Vec::new(),
            explosions: Vec::new(),
            floating_scores: Vec::new(),
            options_cursor: 0,
            hs_initials: [b'A', b'A', b'A'],
            hs_cursor: 0,
            banner_msg: None,
            gamepad_connected: false,
        };
        g.setup_zone(1, false);
        g
    }

    fn init_stars(rng: &mut Rng) -> Vec<Star> {
        // Classic Williams deep-space starfield (muted blues, greys, whites, reds)
        let palette = [COL_WHITE, COL_GREY, COL_BLUE_GREY, COL_CREAM, COL_BLUE, COL_BURGUNDY];
        (0..44)
            .map(|i| Star {
                x: rng.range(0.0, SCREEN_W as f32),
                y: rng.range(0.0, PLAY_H as f32),
                color: palette[i % palette.len()],
                parallax: if i % 3 == 0 { 0.45 } else if i % 3 == 1 { 0.72 } else { 1.0 },
            })
            .collect()
    }

    fn new_player() -> Player {
        Player {
            x: WORLD_W * 0.5,
            y: WORLD_H * 0.5,
            vx: 0.0,
            vy: 0.0,
            angle: 0.0,
            alive: true,
            respawn_timer: 0,
            invuln_timer: 90,
            fire_cooldown: 0,
            bomb_cooldown: 0,
            thrusting: false,
            sinibombs: 0,
        }
    }

    fn new_sinistar(initial_pieces: usize) -> Sinistar {
        Sinistar {
            x: WORLD_W * 0.5,
            y: wrap_coord(WORLD_H * 0.5 - 380.0, WORLD_H),
            vx: 0.0,
            vy: 0.0,
            pieces: initial_pieces.min(SINISTAR_BUILD_PIECES),
            hp_hits: SINISTAR_KILL_HITS,
            alive: false,
            stun_timer: 0,
            flash_timer: 0,
            speech_cooldown: 120,
            roar_cooldown: 0,
            orbit_timer: 90,
            orbit_sign: 1.0,
            vib_timer: 0,
        }
    }

    pub fn is_menu(&self) -> bool {
        matches!(self.mode, GameMode::Options | GameMode::HighScoreEntry)
    }

    pub fn is_attract(&self) -> bool {
        self.mode == GameMode::Attract
    }

    pub fn open_options(&mut self) {
        if self.mode != GameMode::Options {
            self.prev_mode = self.mode;
            self.mode = GameMode::Options;
            self.options_cursor = 0;
        }
    }

    pub fn start_game(&mut self, start_zone: u32, audio: &AudioEngine) {
        self.score = 0;
        self.lives = self.settings.starting_lives;
        self.next_bonus_score = self.settings.bonus_life_score;
        self.zone = start_zone.clamp(1, 99);
        self.player = Self::new_player();
        self.setup_zone(self.zone, true);
        self.mode = GameMode::ZoneIntro;
        self.state_timer = 105;
        audio.play(SoundEffect::GameStart);
        audio.speak(SpeechPhrase::IAmSinistar);
    }

    /// Directly spawn Sinistar completed and chasing nearby (for `--sinistar` test / screenshot).
    pub fn force_sinistar_alive(&mut self, audio: &AudioEngine) {
        self.sinistar.pieces = SINISTAR_BUILD_PIECES;
        self.sinistar.hp_hits = SINISTAR_KILL_HITS;
        self.sinistar.alive = true;
        self.sinistar.x = wrap_coord(self.player.x + 68.0, WORLD_W);
        self.sinistar.y = wrap_coord(self.player.y - 54.0, WORLD_H);
        self.player.sinibombs = 10;
        self.mode = GameMode::Playing;
        audio.speak(SpeechPhrase::BewareILive);
    }

    fn setup_zone(&mut self, zone: u32, reset_player_pos: bool) {
        let kind = ZoneKind::from_zone(zone);
        let cycle = (zone.saturating_sub(1)) / 4;

        if reset_player_pos {
            self.player.x = WORLD_W * 0.5;
            self.player.y = WORLD_H * 0.5;
            self.player.vx = 0.0;
            self.player.vy = 0.0;
            self.player.angle = 0.0;
            self.player.alive = true;
            self.player.invuln_timer = 90;
            self.cam_x = self.player.x;
            self.cam_y = self.player.y;
            self.cam_vx = 0.0;
            self.cam_vy = 0.0;
        }

        // Sinistar starts across the sector from the player, partially constructed in later zones
        let initial_pieces = match zone {
            1 => 0,
            2 => 4,
            3 => 6,
            _ => (8 + cycle as usize * 2).min(14),
        };
        self.sinistar = Self::new_sinistar(initial_pieces);
        let s_ang = self.rng.range(0.0, TAU);
        self.sinistar.x = wrap_coord(self.player.x + s_ang.cos() * 410.0, WORLD_W);
        self.sinistar.y = wrap_coord(self.player.y + s_ang.sin() * 410.0, WORLD_H);

        self.planetoids.clear();
        self.crystals.clear();
        self.workers.clear();
        self.warriors.clear();
        self.shots.clear();
        self.sinibombs.clear();
        self.particles.clear();
        self.explosions.clear();
        self.floating_scores.clear();

        // Population counts inspired by Noah's zone tables in `FALS/N1ALL.ASM`
        let (n_planets, n_workers, n_warriors) = match kind {
            ZoneKind::Worker => (16, 12 + (cycle as usize).min(4), 4 + (cycle as usize).min(4)),
            ZoneKind::Warrior => (14, 9 + (cycle as usize).min(4), 8 + (cycle as usize).min(4)),
            ZoneKind::Planetoid => (24, 10 + (cycle as usize).min(4), 6 + (cycle as usize).min(4)),
            ZoneKind::Void => (8, 9 + (cycle as usize).min(4), 10 + (cycle as usize).min(5)),
        };

        for _ in 0..n_planets {
            let (px, py) = self.random_away_from_player(110.0);
            let pkind = self.rng.usize(5);
            let spr = &SPR_PLANETS[pkind];
            let radius = ((spr.w.min(spr.h)) as f32) * 0.45;
            let crystals_left = match pkind {
                4 => 5,
                0 | 3 => 4,
                1 => 3,
                _ => 2,
            };
            self.planetoids.push(Planetoid {
                x: px,
                y: py,
                vx: self.rng.range(-0.22, 0.22),
                vy: self.rng.range(-0.22, 0.22),
                kind: pkind,
                crystals_left,
                damage: 0,
                hp: crystals_left * 3 + 4,
                vib_timer: 0,
                radius,
            });
        }

        for _ in 0..n_workers {
            let (wx, wy) = self.random_away_from_player(160.0);
            self.workers.push(Worker {
                x: wx,
                y: wy,
                vx: self.rng.range(-0.45, 0.45),
                vy: self.rng.range(-0.45, 0.45),
                angle: self.rng.range(0.0, TAU),
                carrying: false,
                ai_timer: self.rng.usize(30) as u32,
                mine_cooldown: 40 + self.rng.usize(60) as u32,
            });
        }

        for _ in 0..n_warriors {
            let (wx, wy) = self.random_away_from_player(200.0);
            let sign = if self.rng.next_u32() & 1 == 0 { 1.0 } else { -1.0 };
            self.warriors.push(Warrior {
                x: wx,
                y: wy,
                vx: self.rng.range(-0.5, 0.5),
                vy: self.rng.range(-0.5, 0.5),
                turret_angle: self.rng.range(0.0, TAU),
                fire_cooldown: 75 + self.rng.usize(70) as u32,
                ai_timer: self.rng.usize(25) as u32,
                orbit_sign: sign,
            });
        }

        self.banner_msg = Some((format!("ENTERING {}", kind.name()), kind.color(), 130));
    }

    fn random_away_from_player(&mut self, min_dist: f32) -> (f32, f32) {
        for _ in 0..24 {
            let x = self.rng.range(0.0, WORLD_W);
            let y = self.rng.range(0.0, WORLD_H);
            let dx = toroidal_delta(self.player.x, x, WORLD_W);
            let dy = toroidal_delta(self.player.y, y, WORLD_H);
            if dx * dx + dy * dy >= min_dist * min_dist {
                return (x, y);
            }
        }
        (
            wrap_coord(self.player.x + min_dist, WORLD_W),
            wrap_coord(self.player.y + min_dist, WORLD_H),
        )
    }

    fn add_score(&mut self, pts: u32, wx: Option<f32>, wy: Option<f32>, color: u8, audio: &AudioEngine) {
        self.score = self.score.saturating_add(pts);
        if self.next_bonus_score > 0 && self.score >= self.next_bonus_score {
            self.lives = (self.lives + 1).min(9);
            if self.settings.bonus_life_score > 0 {
                self.next_bonus_score = self.next_bonus_score.saturating_add(self.settings.bonus_life_score);
            }
            audio.play(SoundEffect::ExtraShip);
            self.banner_msg = Some(("EXTRA SHIP!".into(), COL_YELLOW, 90));
        }
        if let (Some(x), Some(y)) = (wx, wy) {
            self.floating_scores.push(FloatingScore {
                x,
                y,
                text: pts.to_string(),
                color,
                timer: 38,
            });
        }
    }

    pub fn update(&mut self, input: FrameInput, audio: &AudioEngine) {
        self.frame = self.frame.wrapping_add(1);
        self.gamepad_connected = input.gamepad_connected;

        // Global hotkeys
        if input.toggle_mute {
            self.settings.muted = !self.settings.muted;
            audio.set_muted(self.settings.muted);
            self.settings.save();
        }
        if input.toggle_scanlines {
            self.settings.scanlines = !self.settings.scanlines;
            self.settings.save();
        }
        if input.toggle_fullscreen {
            self.settings.fullscreen = !self.settings.fullscreen;
            self.settings.save();
        }

        if let Some((_, _, ref mut t)) = self.banner_msg {
            if *t > 0 {
                *t -= 1;
            } else {
                self.banner_msg = None;
            }
        }

        match self.mode {
            GameMode::Attract => self.update_attract(input, audio),
            GameMode::ZoneIntro => {
                self.update_camera_and_stars(0.0, -0.4);
                if self.state_timer > 0 {
                    self.state_timer -= 1;
                } else {
                    self.mode = GameMode::Playing;
                }
            }
            GameMode::Playing => self.update_playing(input, audio),
            GameMode::SinistarDying => self.update_sinistar_dying(audio),
            GameMode::Warping => self.update_warping(audio),
            GameMode::Paused => {
                if input.pause || input.menu_back {
                    self.mode = GameMode::Playing;
                } else if input.open_options {
                    self.prev_mode = GameMode::Playing;
                    self.mode = GameMode::Options;
                    self.options_cursor = 0;
                }
            }
            GameMode::Options => self.update_options(input, audio),
            GameMode::HighScoreEntry => self.update_highscore_entry(input, audio),
            GameMode::GameOver => {
                self.update_particles_and_explosions();
                if self.state_timer > 0 {
                    self.state_timer -= 1;
                } else if self.highscores.qualifies(self.score) {
                    self.hs_initials = [b'A', b'A', b'A'];
                    self.hs_cursor = 0;
                    self.mode = GameMode::HighScoreEntry;
                } else {
                    self.mode = GameMode::Attract;
                    self.state_timer = 0;
                }
            }
        }
    }

    fn update_attract(&mut self, input: FrameInput, audio: &AudioEngine) {
        // Gentle starfield drift
        for s in &mut self.stars {
            s.y = (s.y + 0.35 * s.parallax).rem_euclid(PLAY_H as f32);
        }
        if input.start_1p || input.menu_confirm {
            self.start_game(1, audio);
            return;
        }
        if input.open_options {
            self.open_options();
        }
    }

    fn update_options(&mut self, input: FrameInput, audio: &AudioEngine) {
        const NUM_ITEMS: usize = 9;
        if input.menu_up {
            self.options_cursor = (self.options_cursor + NUM_ITEMS - 1) % NUM_ITEMS;
        }
        if input.menu_down {
            self.options_cursor = (self.options_cursor + 1) % NUM_ITEMS;
        }
        let dir = if input.menu_right || input.menu_confirm {
            1
        } else if input.menu_left {
            -1
        } else {
            0
        };

        if dir != 0 {
            match self.options_cursor {
                0 => {
                    let cur = self.settings.starting_lives as i32;
                    self.settings.starting_lives = (cur + dir).clamp(3, 5) as u8;
                }
                1 => {
                    let opts = [0u32, 10_000, 20_000, 30_000];
                    let idx = opts.iter().position(|&v| v == self.settings.bonus_life_score).unwrap_or(2);
                    let next = ((idx as i32) + dir).rem_euclid(opts.len() as i32) as usize;
                    self.settings.bonus_life_score = opts[next];
                }
                2 => {
                    self.settings.difficulty = if dir > 0 {
                        self.settings.difficulty.next()
                    } else {
                        self.settings.difficulty.prev()
                    };
                }
                3 => self.settings.thruster_tail = !self.settings.thruster_tail,
                4 => self.settings.scanlines = !self.settings.scanlines,
                5 => self.settings.fullscreen = !self.settings.fullscreen,
                6 => {
                    let v = (self.settings.audio_volume + dir as f32 * 0.1).clamp(0.0, 1.0);
                    self.settings.audio_volume = (v * 10.0).round() / 10.0;
                    audio.set_volume(self.settings.audio_volume);
                }
                7 => {
                    self.settings.muted = !self.settings.muted;
                    audio.set_muted(self.settings.muted);
                }
                8 => {
                    if input.menu_confirm {
                        self.settings.save();
                        self.mode = self.prev_mode;
                        return;
                    }
                }
                _ => {}
            }
            self.settings.save();
        }

        if input.menu_back || input.open_options {
            self.settings.save();
            self.mode = self.prev_mode;
        }
    }

    fn update_highscore_entry(&mut self, input: FrameInput, audio: &AudioEngine) {
        if input.menu_up {
            let c = self.hs_initials[self.hs_cursor];
            self.hs_initials[self.hs_cursor] = if c == b'Z' { b'A' } else { c + 1 };
        }
        if input.menu_down {
            let c = self.hs_initials[self.hs_cursor];
            self.hs_initials[self.hs_cursor] = if c == b'A' { b'Z' } else { c - 1 };
        }
        if input.menu_right {
            self.hs_cursor = (self.hs_cursor + 1).min(2);
        }
        if input.menu_left {
            self.hs_cursor = self.hs_cursor.saturating_sub(1);
        }
        if input.menu_confirm {
            if self.hs_cursor < 2 {
                self.hs_cursor += 1;
            } else {
                let initials = String::from_utf8_lossy(&self.hs_initials).to_string();
                self.highscores.insert(initials, self.score, self.zone);
                audio.play(SoundEffect::ExtraShip);
                self.mode = GameMode::Attract;
                self.state_timer = 0;
            }
        }
        if input.menu_back {
            let initials = String::from_utf8_lossy(&self.hs_initials).to_string();
            self.highscores.insert(initials, self.score, self.zone);
            self.mode = GameMode::Attract;
            self.state_timer = 0;
        }
    }

    fn update_playing(&mut self, input: FrameInput, audio: &AudioEngine) {
        if input.pause {
            self.mode = GameMode::Paused;
            return;
        }
        if input.open_options {
            self.open_options();
            return;
        }

        let speed_mult = self.settings.difficulty.speed_mult() * (1.0 + (self.zone.saturating_sub(1) as f32) * 0.04).min(1.35);

        // 1. Update player
        self.update_player(input, audio);

        // 2. Update camera & starfield
        self.update_camera_and_stars(self.player.vx, self.player.vy);

        // 3. Update planetoids
        self.update_planetoids();

        // 4. Update crystals
        self.update_crystals(audio);

        // 5. Update workers
        self.update_workers(speed_mult, audio);

        // 6. Update warriors
        self.update_warriors(speed_mult, audio);

        // 7. Update Sinistar
        self.update_sinistar(speed_mult, audio);

        // 8. Update shots & Sinibombs
        self.update_shots(audio);
        self.update_sinibombs(audio);

        // 9. Update particles, explosions, floating scores
        self.update_particles_and_explosions();

        // 10. Maintain minimum enemy reinforcement pressure (authentic Williams population manager)
        self.maintain_populations();
    }

    fn update_player(&mut self, input: FrameInput, audio: &AudioEngine) {
        if !self.player.alive {
            if self.player.respawn_timer > 0 {
                self.player.respawn_timer -= 1;
            } else if self.lives > 0 {
                self.player.alive = true;
                self.player.vx = 0.0;
                self.player.vy = 0.0;
                self.player.invuln_timer = 110;
                // Push Sinistar back if sitting right on top of spawn
                let dx = toroidal_delta(self.player.x, self.sinistar.x, WORLD_W);
                let dy = toroidal_delta(self.player.y, self.sinistar.y, WORLD_H);
                if dx * dx + dy * dy < 180.0 * 180.0 {
                    let ang = self.rng.range(0.0, TAU);
                    self.player.x = wrap_coord(self.sinistar.x + ang.cos() * 340.0, WORLD_W);
                    self.player.y = wrap_coord(self.sinistar.y + ang.sin() * 340.0, WORLD_H);
                    self.cam_x = self.player.x;
                    self.cam_y = self.player.y;
                }
            } else {
                self.mode = GameMode::GameOver;
                self.state_timer = 180;
            }
            return;
        }

        if self.player.invuln_timer > 0 {
            self.player.invuln_timer -= 1;
        }
        if self.player.fire_cooldown > 0 {
            self.player.fire_cooldown -= 1;
        }
        if self.player.bomb_cooldown > 0 {
            self.player.bomb_cooldown -= 1;
        }

        let mag = (input.move_x * input.move_x + input.move_y * input.move_y).sqrt();
        self.player.thrusting = mag > 0.08;

        if self.player.thrusting {
            let throttle = mag.clamp(0.0, 1.0);
            let target_ang = angle_from_vec(input.move_x, input.move_y);
            let diff = wrap_angle(target_ang - self.player.angle);
            // Smooth responsive turn (proportional to stick deflection, snapping cleanly when close)
            let turn = PLAYER_TURN_RATE * (0.55 + 0.45 * throttle);
            self.player.angle = (self.player.angle + diff * turn).rem_euclid(TAU);

            // Accelerate smoothly once within +-115 deg of desired direction;
            // analog stick radius controls cruise speed just like the original 49-way joystick!
            if diff.abs() < PI * 0.65 {
                let (ux, uy) = dir_from_angle(self.player.angle);
                let target_vx = ux * PLAYER_MAX_SPEED * throttle;
                let target_vy = uy * PLAYER_MAX_SPEED * throttle;
                // Slightly crisper braking when reversing direction so ship feels tight & responsive
                let dot = self.player.vx * ux + self.player.vy * uy;
                let accel = if dot < 0.0 {
                    PLAYER_ACCEL_FACTOR * 1.45
                } else {
                    PLAYER_ACCEL_FACTOR * (0.55 + 0.45 * throttle)
                };
                self.player.vx += (target_vx - self.player.vx) * accel;
                self.player.vy += (target_vy - self.player.vy) * accel;

                // Optional SAMTAIL jet exhaust flame particles
                if self.settings.thruster_tail && self.frame % 2 == 0 {
                    let tail_x = wrap_coord(self.player.x - ux * 6.0, WORLD_W);
                    let tail_y = wrap_coord(self.player.y - uy * 6.0, WORLD_H);
                    let col = if self.frame % 4 == 0 { COL_YELLOW } else { COL_RED };
                    self.particles.push(Particle {
                        x: tail_x,
                        y: tail_y,
                        vx: self.player.vx * 0.25 - ux * self.rng.range(0.8, 1.6) + self.rng.range(-0.25, 0.25),
                        vy: self.player.vy * 0.25 - uy * self.rng.range(0.8, 1.6) + self.rng.range(-0.25, 0.25),
                        color: col,
                        life: 10,
                        max_life: 10,
                        size: 2,
                    });
                }
            }
        } else {
            // Very gentle space damping so coasting stays controllable on keyboard
            self.player.vx *= 0.994;
            self.player.vy *= 0.994;
        }

        self.player.x = wrap_coord(self.player.x + self.player.vx, WORLD_W);
        self.player.y = wrap_coord(self.player.y + self.player.vy, WORLD_H);

        // Fire laser
        if (input.fire_held || input.fire_pressed) && self.player.fire_cooldown == 0 {
            let player_shots = self.shots.iter().filter(|s| s.from_player).count();
            if player_shots < 8 {
                let (ux, uy) = dir_from_angle(self.player.angle);
                self.shots.push(LaserShot {
                    x: wrap_coord(self.player.x + ux * 6.0, WORLD_W),
                    y: wrap_coord(self.player.y + uy * 6.0, WORLD_H),
                    vx: ux * PLAYER_LASER_SPEED + self.player.vx * 0.5,
                    vy: uy * PLAYER_LASER_SPEED + self.player.vy * 0.5,
                    angle: self.player.angle,
                    life: 36,
                    from_player: true,
                });
                self.player.fire_cooldown = PLAYER_FIRE_COOLDOWN;
                audio.play(SoundEffect::PlayerLaser);
            }
        }

        // Fire Sinibomb
        if (input.bomb_pressed || input.bomb_held) && self.player.bomb_cooldown == 0 && self.player.sinibombs > 0 {
            self.player.sinibombs -= 1;
            let (ux, uy) = dir_from_angle(self.player.angle);
            self.sinibombs.push(Sinibomb {
                x: wrap_coord(self.player.x + ux * 7.0, WORLD_W),
                y: wrap_coord(self.player.y + uy * 7.0, WORLD_H),
                vx: ux * 2.3 + self.player.vx * 0.45,
                vy: uy * 2.3 + self.player.vy * 0.45,
                life: 400,
            });
            self.player.bomb_cooldown = 20;
            audio.play(SoundEffect::SinibombFire);
        }
    }

    fn kill_player(&mut self, audio: &AudioEngine) {
        if !self.player.alive || self.player.invuln_timer > 0 {
            return;
        }
        self.player.alive = false;
        self.player.respawn_timer = 95;
        self.lives = self.lives.saturating_sub(1);
        audio.play(SoundEffect::PlayerDie);
        self.spawn_explosion(self.player.x, self.player.y, true, 24);
    }

    fn update_camera_and_stars(&mut self, _pvx: f32, _pvy: f32) {
        // Soft scrolling with directional look-ahead (matching SAM/EXECJNK.ASM)
        let (ux, uy) = dir_from_angle(self.player.angle);
        let desired_x = wrap_coord(self.player.x + ux * 22.0, WORLD_W);
        let desired_y = wrap_coord(self.player.y + uy * 22.0, WORLD_H);

        let dx = toroidal_delta(self.cam_x, desired_x, WORLD_W);
        let dy = toroidal_delta(self.cam_y, desired_y, WORLD_H);

        let old_x = self.cam_x;
        let old_y = self.cam_y;

        self.cam_vx = self.cam_vx * 0.80 + dx * 0.075;
        self.cam_vy = self.cam_vy * 0.80 + dy * 0.075;

        self.cam_x = wrap_coord(self.cam_x + self.cam_vx, WORLD_W);
        self.cam_y = wrap_coord(self.cam_y + self.cam_vy, WORLD_H);

        // Hard scroll clamp so player never nears screen edge
        let pdx = toroidal_delta(self.cam_x, self.player.x, WORLD_W);
        let pdy = toroidal_delta(self.cam_y, self.player.y, WORLD_H);
        let max_x = (SCREEN_W as f32) * 0.34;
        let max_y = (PLAY_H as f32) * 0.34;
        if pdx > max_x {
            self.cam_x = wrap_coord(self.cam_x + (pdx - max_x), WORLD_W);
        } else if pdx < -max_x {
            self.cam_x = wrap_coord(self.cam_x + (pdx + max_x), WORLD_W);
        }
        if pdy > max_y {
            self.cam_y = wrap_coord(self.cam_y + (pdy - max_y), WORLD_H);
        } else if pdy < -max_y {
            self.cam_y = wrap_coord(self.cam_y + (pdy + max_y), WORLD_H);
        }

        let scroll_dx = toroidal_delta(old_x, self.cam_x, WORLD_W);
        let scroll_dy = toroidal_delta(old_y, self.cam_y, WORLD_H);
        for s in &mut self.stars {
            s.x = (s.x - scroll_dx * s.parallax).rem_euclid(SCREEN_W as f32);
            s.y = (s.y - scroll_dy * s.parallax).rem_euclid(PLAY_H as f32);
        }
    }

    fn update_planetoids(&mut self) {
        let swarm = ZoneKind::from_zone(self.zone) == ZoneKind::Planetoid;
        for p in &mut self.planetoids {
            if swarm && self.player.alive {
                let dx = toroidal_delta(p.x, self.player.x, WORLD_W);
                let dy = toroidal_delta(p.y, self.player.y, WORLD_H);
                let d2 = dx * dx + dy * dy;
                if d2 > 36.0 && d2 < 320.0 * 320.0 {
                    let d = d2.sqrt();
                    p.vx = (p.vx + (dx / d) * 0.007).clamp(-0.70, 0.70);
                    p.vy = (p.vy + (dy / d) * 0.007).clamp(-0.70, 0.70);
                }
            }
            p.x = wrap_coord(p.x + p.vx, WORLD_W);
            p.y = wrap_coord(p.y + p.vy, WORLD_H);
            if p.vib_timer > 0 {
                p.vib_timer -= 1;
            }
        }

        // Player bounce off planetoids (authentic Sinistar bounce, doesn't kill player!)
        if self.player.alive {
            for p in &mut self.planetoids {
                let dx = toroidal_delta(p.x, self.player.x, WORLD_W);
                let dy = toroidal_delta(p.y, self.player.y, WORLD_H);
                let min_d = p.radius + 5.0;
                let d2 = dx * dx + dy * dy;
                if d2 < min_d * min_d && d2 > 0.01 {
                    let d = d2.sqrt();
                    let nx = dx / d;
                    let ny = dy / d;
                    self.player.x = wrap_coord(p.x + nx * (min_d + 1.0), WORLD_W);
                    self.player.y = wrap_coord(p.y + ny * (min_d + 1.0), WORLD_H);
                    let dot = self.player.vx * nx + self.player.vy * ny;
                    if dot < 0.0 {
                        self.player.vx -= 1.65 * dot * nx;
                        self.player.vy -= 1.65 * dot * ny;
                    }
                }
            }
        }
    }

    fn update_crystals(&mut self, audio: &AudioEngine) {
        let mut i = 0;
        while i < self.crystals.len() {
            self.crystals[i].x = wrap_coord(self.crystals[i].x + self.crystals[i].vx, WORLD_W);
            self.crystals[i].y = wrap_coord(self.crystals[i].y + self.crystals[i].vy, WORLD_H);
            self.crystals[i].vx *= 0.992;
            self.crystals[i].vy *= 0.992;
            if self.crystals[i].life > 0 {
                self.crystals[i].life -= 1;
            }

            // Player pickup
            let mut collected = false;
            if self.player.alive {
                let dx = toroidal_delta(self.player.x, self.crystals[i].x, WORLD_W);
                let dy = toroidal_delta(self.player.y, self.crystals[i].y, WORLD_H);
                if dx * dx + dy * dy < 13.0 * 13.0 {
                    if self.player.sinibombs < MAX_SINIBOMBS {
                        self.player.sinibombs += 1;
                    }
                    let cx = self.crystals[i].x;
                    let cy = self.crystals[i].y;
                    self.add_score(200, Some(cx), Some(cy), COL_CYAN, audio);
                    audio.play(SoundEffect::CrystalCollect);
                    collected = true;
                }
            }

            if collected || self.crystals[i].life == 0 {
                self.crystals.swap_remove(i);
            } else {
                i += 1;
            }
        }
    }

    fn update_workers(&mut self, speed_mult: f32, audio: &AudioEngine) {
        let max_spd = 1.10 * speed_mult;
        let mut spawned_crystals: Vec<(f32, f32, f32, f32)> = Vec::new();
        let mut delivered_pieces = 0usize;

        for w in &mut self.workers {
            if w.mine_cooldown > 0 {
                w.mine_cooldown -= 1;
            }
            if w.carrying {
                // Deliver crystal straight to Sinistar!
                let dx = toroidal_delta(w.x, self.sinistar.x, WORLD_W);
                let dy = toroidal_delta(w.y, self.sinistar.y, WORLD_H);
                let d = (dx * dx + dy * dy).sqrt().max(0.01);
                let tvx = (dx / d) * max_spd;
                let tvy = (dy / d) * max_spd;
                w.vx += (tvx - w.vx) * 0.035;
                w.vy += (tvy - w.vy) * 0.035;
                if d < 22.0 {
                    w.carrying = false;
                    delivered_pieces += 1;
                }
            } else {
                // 1. Look for nearest loose crystal
                let mut best_c: Option<(usize, f32, f32, f32)> = None;
                for (ci, c) in self.crystals.iter().enumerate() {
                    let dx = toroidal_delta(w.x, c.x, WORLD_W);
                    let dy = toroidal_delta(w.y, c.y, WORLD_H);
                    let d2 = dx * dx + dy * dy;
                    if d2 < 260.0 * 260.0 && best_c.map_or(true, |b| d2 < b.3) {
                        best_c = Some((ci, dx, dy, d2));
                    }
                }

                if let Some((ci, dx, dy, d2)) = best_c {
                    let d = d2.sqrt().max(0.01);
                    w.vx += ((dx / d) * max_spd - w.vx) * 0.04;
                    w.vy += ((dy / d) * max_spd - w.vy) * 0.04;
                    if d < 10.0 {
                        w.carrying = true;
                        self.crystals.swap_remove(ci);
                    }
                } else {
                    // 2. Orbit & mine nearest planetoid that still has crystals
                    let mut best_p: Option<(usize, f32, f32, f32)> = None;
                    for (pi, p) in self.planetoids.iter().enumerate() {
                        if p.crystals_left == 0 {
                            continue;
                        }
                        let dx = toroidal_delta(w.x, p.x, WORLD_W);
                        let dy = toroidal_delta(w.y, p.y, WORLD_H);
                        let d2 = dx * dx + dy * dy;
                        if best_p.map_or(true, |b| d2 < b.3) {
                            best_p = Some((pi, dx, dy, d2));
                        }
                    }
                    if let Some((pi, dx, dy, d2)) = best_p {
                        let d = d2.sqrt().max(0.01);
                        let nx = dx / d;
                        let ny = dy / d;
                        if d > 36.0 {
                            w.vx += (nx * max_spd - w.vx) * 0.032;
                            w.vy += (ny * max_spd - w.vy) * 0.032;
                        } else {
                            // Orbit planetoid and mine crystals
                            let tx = -ny * max_spd * 0.7;
                            let ty = nx * max_spd * 0.7;
                            w.vx += (tx - w.vx) * 0.04;
                            w.vy += (ty - w.vy) * 0.04;
                            if w.mine_cooldown == 0 {
                                w.mine_cooldown = 165;
                                let p = &mut self.planetoids[pi];
                                p.vib_timer = 14;
                                if p.crystals_left > 0 {
                                    p.crystals_left -= 1;
                                    spawned_crystals.push((p.x - nx * (p.radius + 4.0), p.y - ny * (p.radius + 4.0), -nx * 0.65, -ny * 0.65));
                                }
                            }
                        }
                    }
                }
            }

            w.x = wrap_coord(w.x + w.vx, WORLD_W);
            w.y = wrap_coord(w.y + w.vy, WORLD_H);
            if w.vx * w.vx + w.vy * w.vy > 0.04 {
                w.angle = angle_from_vec(w.vx, w.vy);
            }
        }

        for (cx, cy, cvx, cvy) in spawned_crystals {
            self.crystals.push(Crystal {
                x: wrap_coord(cx, WORLD_W),
                y: wrap_coord(cy, WORLD_H),
                vx: cvx,
                vy: cvy,
                life: 900,
            });
        }

        for _ in 0..delivered_pieces {
            self.add_sinistar_piece(audio);
        }
    }

    fn add_sinistar_piece(&mut self, audio: &AudioEngine) {
        if self.sinistar.alive {
            if self.sinistar.hp_hits < SINISTAR_KILL_HITS {
                self.sinistar.hp_hits += 1;
            }
            if self.sinistar.pieces < SINISTAR_BUILD_PIECES {
                self.sinistar.pieces += 1;
            }
            return;
        }
        self.sinistar.pieces = (self.sinistar.pieces + 1).min(SINISTAR_BUILD_PIECES);
        audio.play(SoundEffect::SinistarPieceAdd);

        if self.sinistar.pieces >= SINISTAR_BUILD_PIECES {
            self.sinistar.alive = true;
            self.sinistar.hp_hits = SINISTAR_KILL_HITS;
            self.sinistar.orbit_timer = 75;
            self.sinistar.speech_cooldown = 180;
            self.banner_msg = Some(("BEWARE, I LIVE!".into(), COL_RED, 130));
            audio.speak(SpeechPhrase::BewareILive);
        }
    }

    fn update_warriors(&mut self, speed_mult: f32, audio: &AudioEngine) {
        let max_spd = 1.45 * speed_mult;
        let mut new_shots: Vec<LaserShot> = Vec::new();
        let mut player_hit = false;

        for war in &mut self.warriors {
            if war.fire_cooldown > 0 {
                war.fire_cooldown -= 1;
            }

            let dx = toroidal_delta(war.x, self.player.x, WORLD_W);
            let dy = toroidal_delta(war.y, self.player.y, WORLD_H);
            let d = (dx * dx + dy * dy).sqrt().max(0.01);
            let nx = dx / d;
            let ny = dy / d;

            // Aim turret toward player
            war.turret_angle = angle_from_vec(dx, dy);

            // Chase when far, strafe/orbit when at medium range
            if d > 115.0 {
                war.vx += (nx * max_spd - war.vx) * 0.028;
                war.vy += (ny * max_spd - war.vy) * 0.028;
            } else {
                let tx = -ny * war.orbit_sign * max_spd * 0.85 + nx * 0.2;
                let ty = nx * war.orbit_sign * max_spd * 0.85 + ny * 0.2;
                war.vx += (tx - war.vx) * 0.032;
                war.vy += (ty - war.vy) * 0.032;
            }

            war.x = wrap_coord(war.x + war.vx, WORLD_W);
            war.y = wrap_coord(war.y + war.vy, WORLD_H);

            // Fire when on-screen / near player
            if self.player.alive && d < 165.0 && war.fire_cooldown == 0 {
                let shot_spd = 2.6 * speed_mult.min(1.2);
                new_shots.push(LaserShot {
                    x: wrap_coord(war.x + nx * 8.0, WORLD_W),
                    y: wrap_coord(war.y + ny * 8.0, WORLD_H),
                    vx: nx * shot_spd,
                    vy: ny * shot_spd,
                    angle: war.turret_angle,
                    life: 75,
                    from_player: false,
                });
                war.fire_cooldown = (108.0 / speed_mult) as u32 + self.rng.usize(55) as u32;
                audio.play(SoundEffect::WarriorShot);
            }

            // Collision with player
            if self.player.alive && d < 11.5 {
                player_hit = true;
            }
        }

        self.shots.extend(new_shots);
        if player_hit {
            self.kill_player(audio);
        }
    }

    fn update_sinistar(&mut self, speed_mult: f32, audio: &AudioEngine) {
        if self.sinistar.flash_timer > 0 {
            self.sinistar.flash_timer -= 1;
        }
        if self.sinistar.vib_timer > 0 {
            self.sinistar.vib_timer -= 1;
        }
        if !self.sinistar.alive {
            // Slowly drift at construction site
            self.sinistar.x = wrap_coord(self.sinistar.x + self.sinistar.vx, WORLD_W);
            self.sinistar.y = wrap_coord(self.sinistar.y + self.sinistar.vy, WORLD_H);
            self.sinistar.vx *= 0.96;
            self.sinistar.vy *= 0.96;
            return;
        }

        if self.sinistar.stun_timer > 0 {
            self.sinistar.stun_timer -= 1;
            self.sinistar.vx *= 0.85;
            self.sinistar.vy *= 0.85;
            self.sinistar.x = wrap_coord(self.sinistar.x + self.sinistar.vx, WORLD_W);
            self.sinistar.y = wrap_coord(self.sinistar.y + self.sinistar.vy, WORLD_H);
            return;
        }

        let dx = toroidal_delta(self.sinistar.x, self.player.x, WORLD_W);
        let dy = toroidal_delta(self.sinistar.y, self.player.y, WORLD_H);
        let dist = (dx * dx + dy * dy).sqrt().max(0.01);
        let nx = dx / dist;
        let ny = dy / dist;

        // Authentic STBLSinistar speed curve (WITT/STBLSINI.ASM on Task16):
        // Relentless pursuit across sector, heavy inertia & dodgeable up close
        let base_spd = if dist > 260.0 {
            2.40 * speed_mult
        } else if dist > 110.0 {
            2.05 * speed_mult
        } else {
            1.85 * speed_mult
        };

        if self.sinistar.orbit_timer > 0 && dist < 130.0 {
            self.sinistar.orbit_timer -= 1;
            let tx = -ny * self.sinistar.orbit_sign * base_spd * 0.7 + nx * base_spd * 0.5;
            let ty = nx * self.sinistar.orbit_sign * base_spd * 0.7 + ny * base_spd * 0.5;
            self.sinistar.vx += (tx - self.sinistar.vx) * 0.025;
            self.sinistar.vy += (ty - self.sinistar.vy) * 0.025;
        } else if self.player.alive {
            // Lead slightly toward player's velocity (like `chase` in WITT/VELOCITY.ASM)
            let tvx = nx * base_spd + self.player.vx * 0.12;
            let tvy = ny * base_spd + self.player.vy * 0.12;
            let mag = (tvx * tvx + tvy * tvy).sqrt().max(0.01);
            let capped = mag.min(base_spd * 1.05);
            self.sinistar.vx += ((tvx / mag) * capped - self.sinistar.vx) * 0.026;
            self.sinistar.vy += ((tvy / mag) * capped - self.sinistar.vy) * 0.026;
        } else {
            // Player dead — slow ominous patrol
            self.sinistar.vx *= 0.96;
            self.sinistar.vy *= 0.96;
        }

        self.sinistar.x = wrap_coord(self.sinistar.x + self.sinistar.vx, WORLD_W);
        self.sinistar.y = wrap_coord(self.sinistar.y + self.sinistar.vy, WORLD_H);

        // Authentic Sinistar CVSD speech & ROAR!
        if self.sinistar.roar_cooldown > 0 {
            self.sinistar.roar_cooldown -= 1;
        }
        if self.sinistar.speech_cooldown > 0 {
            self.sinistar.speech_cooldown -= 1;
        }
        if self.player.alive && dist < 115.0 && self.sinistar.roar_cooldown == 0 && !audio.is_speaking() {
            audio.speak(SpeechPhrase::Roar);
            self.sinistar.roar_cooldown = 210;
            self.sinistar.speech_cooldown = 150;
        } else if self.player.alive && self.sinistar.speech_cooldown == 0 && !audio.is_speaking() {
            let phrases = [
                SpeechPhrase::IHunger,
                SpeechPhrase::RunCoward,
                SpeechPhrase::BewareCoward,
                SpeechPhrase::IAmSinistar,
                SpeechPhrase::RunRunRun,
                SpeechPhrase::IHungerCoward,
            ];
            let p = phrases[self.rng.usize(phrases.len())];
            audio.speak(p);
            self.sinistar.speech_cooldown = 220 + self.rng.usize(140) as u32;
        }

        // Sinistar eats player on contact!
        if self.player.alive && dist < 24.0 {
            self.kill_player(audio);
            audio.speak(SpeechPhrase::Roar);
        }
    }

    fn update_shots(&mut self, audio: &AudioEngine) {
        let mut i = 0;
        while i < self.shots.len() {
            self.shots[i].x = wrap_coord(self.shots[i].x + self.shots[i].vx, WORLD_W);
            self.shots[i].y = wrap_coord(self.shots[i].y + self.shots[i].vy, WORLD_H);
            if self.shots[i].life > 0 {
                self.shots[i].life -= 1;
            }

            let sx = self.shots[i].x;
            let sy = self.shots[i].y;
            let from_player = self.shots[i].from_player;
            let mut hit = false;

            if from_player {
                // Check workers
                for wi in 0..self.workers.len() {
                    let dx = toroidal_delta(sx, self.workers[wi].x, WORLD_W);
                    let dy = toroidal_delta(sy, self.workers[wi].y, WORLD_H);
                    if dx * dx + dy * dy < 9.5 * 9.5 {
                        let w = self.workers.swap_remove(wi);
                        let pts = if w.carrying { 250 } else { 150 };
                        if w.carrying {
                            self.crystals.push(Crystal {
                                x: w.x,
                                y: w.y,
                                vx: self.rng.range(-0.6, 0.6),
                                vy: self.rng.range(-0.6, 0.6),
                                life: 900,
                            });
                        }
                        self.add_score(pts, Some(w.x), Some(w.y), COL_BLUE, audio);
                        self.spawn_explosion(w.x, w.y, false, 10);
                        audio.play(SoundEffect::WorkerDie);
                        hit = true;
                        break;
                    }
                }

                // Check warriors
                if !hit {
                    for wi in 0..self.warriors.len() {
                        let dx = toroidal_delta(sx, self.warriors[wi].x, WORLD_W);
                        let dy = toroidal_delta(sy, self.warriors[wi].y, WORLD_H);
                        if dx * dx + dy * dy < 11.5 * 11.5 {
                            let w = self.warriors.swap_remove(wi);
                            self.add_score(500, Some(w.x), Some(w.y), COL_RED, audio);
                            self.spawn_explosion(w.x, w.y, false, 14);
                            audio.play(SoundEffect::WarriorDie);
                            hit = true;
                            break;
                        }
                    }
                }

                // Check planetoids (mine crystals & vibrate!)
                if !hit {
                    for pi in 0..self.planetoids.len() {
                        let dx = toroidal_delta(sx, self.planetoids[pi].x, WORLD_W);
                        let dy = toroidal_delta(sy, self.planetoids[pi].y, WORLD_H);
                        let r = self.planetoids[pi].radius + 2.0;
                        if dx * dx + dy * dy < r * r {
                            self.planetoids[pi].vib_timer = 14;
                            self.planetoids[pi].damage += 1;
                            self.planetoids[pi].hp = self.planetoids[pi].hp.saturating_sub(1);
                            audio.play(SoundEffect::PlanetoidHit);

                            // Spawn rock sparks
                            for _ in 0..4 {
                                self.particles.push(Particle {
                                    x: sx,
                                    y: sy,
                                    vx: self.rng.range(-1.8, 1.8),
                                    vy: self.rng.range(-1.8, 1.8),
                                    color: COL_TAN,
                                    life: 14,
                                    max_life: 14,
                                    size: 1,
                                });
                            }

                            // Eject crystal every 2 hits while crystals remain!
                            if self.planetoids[pi].damage % 2 == 0 && self.planetoids[pi].crystals_left > 0 {
                                self.planetoids[pi].crystals_left -= 1;
                                let ang = self.rng.range(0.0, TAU);
                                let px = self.planetoids[pi].x;
                                let py = self.planetoids[pi].y;
                                let rad = self.planetoids[pi].radius + 5.0;
                                self.crystals.push(Crystal {
                                    x: wrap_coord(px + ang.cos() * rad, WORLD_W),
                                    y: wrap_coord(py + ang.sin() * rad, WORLD_H),
                                    vx: ang.cos() * 1.15,
                                    vy: ang.sin() * 1.15,
                                    life: 900,
                                });
                            }

                            // Shatter planetoid if HP depleted
                            if self.planetoids[pi].hp == 0 {
                                let p = self.planetoids.swap_remove(pi);
                                for _ in 0..p.crystals_left {
                                    let ang = self.rng.range(0.0, TAU);
                                    self.crystals.push(Crystal {
                                        x: wrap_coord(p.x + ang.cos() * 6.0, WORLD_W),
                                        y: wrap_coord(p.y + ang.sin() * 6.0, WORLD_H),
                                        vx: ang.cos() * 1.3,
                                        vy: ang.sin() * 1.3,
                                        life: 900,
                                    });
                                }
                                self.add_score(5, Some(p.x), Some(p.y), COL_GREY, audio);
                                self.spawn_explosion(p.x, p.y, false, 16);
                                audio.play(SoundEffect::PlanetoidShatter);
                            }
                            hit = true;
                            break;
                        }
                    }
                }

                // Check Sinistar (lasers bounce off harmlessly with sparks)
                if !hit && self.sinistar.pieces > 0 {
                    let dx = toroidal_delta(sx, self.sinistar.x, WORLD_W);
                    let dy = toroidal_delta(sy, self.sinistar.y, WORLD_H);
                    if dx * dx + dy * dy < 23.0 * 23.0 {
                        for _ in 0..3 {
                            self.particles.push(Particle {
                                x: sx,
                                y: sy,
                                vx: self.rng.range(-2.0, 2.0),
                                vy: self.rng.range(-2.0, 2.0),
                                color: COL_YELLOW,
                                life: 10,
                                max_life: 10,
                                size: 1,
                            });
                        }
                        hit = true;
                    }
                }
            } else if self.player.alive {
                // Enemy warrior shot vs player
                let dx = toroidal_delta(sx, self.player.x, WORLD_W);
                let dy = toroidal_delta(sy, self.player.y, WORLD_H);
                if dx * dx + dy * dy < 7.5 * 7.5 {
                    self.kill_player(audio);
                    hit = true;
                }
            }

            if hit || self.shots[i].life == 0 {
                self.shots.swap_remove(i);
            } else {
                i += 1;
            }
        }
    }

    fn update_sinibombs(&mut self, audio: &AudioEngine) {
        let mut i = 0;
        while i < self.sinibombs.len() {
            // Home in on Sinistar if he has at least 1 piece
            if self.sinistar.pieces > 0 {
                let dx = toroidal_delta(self.sinibombs[i].x, self.sinistar.x, WORLD_W);
                let dy = toroidal_delta(self.sinibombs[i].y, self.sinistar.y, WORLD_H);
                let d = (dx * dx + dy * dy).sqrt().max(0.01);
                let spd = 3.2;
                self.sinibombs[i].vx += ((dx / d) * spd - self.sinibombs[i].vx) * 0.065;
                self.sinibombs[i].vy += ((dy / d) * spd - self.sinibombs[i].vy) * 0.065;
            }

            self.sinibombs[i].x = wrap_coord(self.sinibombs[i].x + self.sinibombs[i].vx, WORLD_W);
            self.sinibombs[i].y = wrap_coord(self.sinibombs[i].y + self.sinibombs[i].vy, WORLD_H);
            if self.sinibombs[i].life > 0 {
                self.sinibombs[i].life -= 1;
            }

            let bx = self.sinibombs[i].x;
            let by = self.sinibombs[i].y;
            let mut detonated = false;

            // Check collision with Sinistar
            if self.sinistar.pieces > 0 {
                let dx = toroidal_delta(bx, self.sinistar.x, WORLD_W);
                let dy = toroidal_delta(by, self.sinistar.y, WORLD_H);
                if dx * dx + dy * dy < 25.0 * 25.0 {
                    detonated = true;
                    self.sinistar.flash_timer = 8;
                    self.sinistar.vib_timer = 16;
                    self.sinistar.stun_timer = 16;
                    self.spawn_explosion(bx, by, false, 16);
                    audio.play(SoundEffect::SinistarHit);
                    self.add_score(500, Some(bx), Some(by), COL_YELLOW, audio);

                    if self.sinistar.pieces > 0 {
                        self.sinistar.pieces -= 1;
                    }
                    if self.sinistar.alive {
                        self.sinistar.hp_hits = self.sinistar.hp_hits.saturating_sub(1);
                        if self.sinistar.hp_hits == 0 {
                            // SINISTAR DESTROYED!!
                            self.sinistar.alive = false;
                            self.sinistar.pieces = 0;
                            self.add_score(15_000, Some(self.sinistar.x), Some(self.sinistar.y), COL_YELLOW, audio);
                            self.banner_msg = Some(("SINISTAR DESTROYED! +15000".into(), COL_YELLOW, 160));
                            audio.play(SoundEffect::SinistarDie);
                            self.mode = GameMode::SinistarDying;
                            self.state_timer = 135;
                        }
                    }
                }
            }

            // Sinibombs also blast through workers & warriors!
            if !detonated {
                for wi in 0..self.workers.len() {
                    let dx = toroidal_delta(bx, self.workers[wi].x, WORLD_W);
                    let dy = toroidal_delta(by, self.workers[wi].y, WORLD_H);
                    if dx * dx + dy * dy < 11.0 * 11.0 {
                        let w = self.workers.swap_remove(wi);
                        self.add_score(150, Some(w.x), Some(w.y), COL_BLUE, audio);
                        self.spawn_explosion(w.x, w.y, false, 10);
                        audio.play(SoundEffect::WorkerDie);
                        detonated = true;
                        break;
                    }
                }
            }
            if !detonated {
                for wi in 0..self.warriors.len() {
                    let dx = toroidal_delta(bx, self.warriors[wi].x, WORLD_W);
                    let dy = toroidal_delta(by, self.warriors[wi].y, WORLD_H);
                    if dx * dx + dy * dy < 12.0 * 12.0 {
                        let w = self.warriors.swap_remove(wi);
                        self.add_score(500, Some(w.x), Some(w.y), COL_RED, audio);
                        self.spawn_explosion(w.x, w.y, false, 12);
                        audio.play(SoundEffect::WarriorDie);
                        detonated = true;
                        break;
                    }
                }
            }

            if detonated || self.sinibombs[i].life == 0 {
                self.sinibombs.swap_remove(i);
            } else {
                i += 1;
            }
        }
    }

    fn update_sinistar_dying(&mut self, audio: &AudioEngine) {
        if self.state_timer % 7 == 0 {
            let ex = wrap_coord(self.sinistar.x + self.rng.range(-26.0, 26.0), WORLD_W);
            let ey = wrap_coord(self.sinistar.y + self.rng.range(-26.0, 26.0), WORLD_H);
            self.spawn_explosion(ex, ey, true, 18);
        }
        self.update_particles_and_explosions();
        if self.state_timer > 0 {
            self.state_timer -= 1;
        } else {
            self.mode = GameMode::Warping;
            self.state_timer = 85;
            audio.play(SoundEffect::Warp);
        }
    }

    fn update_warping(&mut self, _audio: &AudioEngine) {
        // Hyperdrive starfield streak
        for s in &mut self.stars {
            s.y = (s.y + 4.8 * s.parallax).rem_euclid(PLAY_H as f32);
        }
        self.update_particles_and_explosions();
        if self.state_timer > 0 {
            self.state_timer -= 1;
        } else {
            self.zone += 1;
            self.setup_zone(self.zone, true);
            self.mode = GameMode::ZoneIntro;
            self.state_timer = 100;
        }
    }

    fn maintain_populations(&mut self) {
        if self.frame % 180 != 0 {
            return;
        }
        let kind = ZoneKind::from_zone(self.zone);
        let min_workers = match kind {
            ZoneKind::Worker => 8,
            _ => 5,
        };
        let min_warriors = match kind {
            ZoneKind::Warrior | ZoneKind::Void => 6,
            _ => 3,
        };
        if self.workers.len() < min_workers {
            let (x, y) = self.random_away_from_player(280.0);
            self.workers.push(Worker {
                x,
                y,
                vx: 0.0,
                vy: 0.0,
                angle: 0.0,
                carrying: false,
                ai_timer: 10,
                mine_cooldown: 40,
            });
        }
        if self.warriors.len() < min_warriors {
            let (x, y) = self.random_away_from_player(300.0);
            self.warriors.push(Warrior {
                x,
                y,
                vx: 0.0,
                vy: 0.0,
                turret_angle: 0.0,
                fire_cooldown: 60,
                ai_timer: 10,
                orbit_sign: if self.rng.next_u32() & 1 == 0 { 1.0 } else { -1.0 },
            });
        }
    }

    fn spawn_explosion(&mut self, x: f32, y: f32, big: bool, n_particles: usize) {
        self.explosions.push(Explosion {
            x,
            y,
            timer: if big { 24 } else { 16 },
            max_timer: if big { 24 } else { 16 },
            big,
        });
        let cols = [COL_WHITE, COL_YELLOW, COL_ORANGE, COL_RED];
        for i in 0..n_particles {
            let ang = self.rng.range(0.0, TAU);
            let spd = self.rng.range(0.6, if big { 4.2 } else { 2.8 });
            self.particles.push(Particle {
                x,
                y,
                vx: ang.cos() * spd,
                vy: ang.sin() * spd,
                color: cols[i % cols.len()],
                life: 16 + self.rng.usize(20) as u32,
                max_life: 36,
                size: if big && i % 3 == 0 { 2 } else { 1 },
            });
        }
    }

    fn update_particles_and_explosions(&mut self) {
        let mut i = 0;
        while i < self.particles.len() {
            self.particles[i].x = wrap_coord(self.particles[i].x + self.particles[i].vx, WORLD_W);
            self.particles[i].y = wrap_coord(self.particles[i].y + self.particles[i].vy, WORLD_H);
            self.particles[i].vx *= 0.96;
            self.particles[i].vy *= 0.96;
            if self.particles[i].life > 0 {
                self.particles[i].life -= 1;
                i += 1;
            } else {
                self.particles.swap_remove(i);
            }
        }

        let mut i = 0;
        while i < self.explosions.len() {
            if self.explosions[i].timer > 0 {
                self.explosions[i].timer -= 1;
                i += 1;
            } else {
                self.explosions.swap_remove(i);
            }
        }

        let mut i = 0;
        while i < self.floating_scores.len() {
            self.floating_scores[i].y = wrap_coord(self.floating_scores[i].y - 0.35, WORLD_H);
            if self.floating_scores[i].timer > 0 {
                self.floating_scores[i].timer -= 1;
                i += 1;
            } else {
                self.floating_scores.swap_remove(i);
            }
        }
    }

    /// Project a toroidal world coordinate to screen pixel coordinates (if near screen).
    fn world_to_screen(&self, wx: f32, wy: f32) -> Option<(i32, i32)> {
        let dx = toroidal_delta(self.cam_x, wx, WORLD_W);
        let dy = toroidal_delta(self.cam_y, wy, WORLD_H);
        let sx = (SCREEN_W as f32) * 0.5 + dx;
        let sy = (HUD_H as f32) + (PLAY_H as f32) * 0.5 + dy;
        if sx >= -40.0 && sx <= (SCREEN_W as f32) + 40.0 && sy >= (HUD_H as f32) - 40.0 && sy <= (SCREEN_H as f32) + 40.0 {
            Some((sx.round() as i32, sy.round() as i32))
        } else {
            None
        }
    }

    pub fn render(&self, fb: &mut Framebuffer, audio: &AudioEngine) {
        fb.set_game_palette();
        fb.clear(COL_BLACK);

        match self.mode {
            GameMode::Attract => self.render_attract(fb),
            GameMode::Options => self.render_options(fb),
            GameMode::HighScoreEntry => self.render_highscore_entry(fb),
            _ => {
                self.render_playfield(fb, audio);
                self.render_hud(fb);
                if self.mode == GameMode::Paused {
                    self.render_pause_overlay(fb);
                } else if self.mode == GameMode::GameOver {
                    fb.fill_rect(54, 152, 132, 30, COL_BLACK);
                    fb.draw_rect_outline(54, 152, 132, 30, COL_RED);
                    fb.draw_text_centered("GAME OVER", 164, COL_RED);
                } else if self.mode == GameMode::Warping {
                    fb.draw_text_centered("WARPING TO NEXT ZONE", 160, COL_CYAN);
                }
            }
        }
    }

    fn render_attract(&self, fb: &mut Framebuffer) {
        // Deep-space starfield
        for s in &self.stars {
            fb.set_pixel(s.x as i32, (s.y as i32) + 10, s.color);
        }

        // Authentic Ken Lantz / Mike Metz SINISTAR marquee logo
        fb.draw_marquee_logo(self.frame, 12);

        fb.draw_text_centered("1983 WILLIAMS ELECTRONICS", 84, COL_SALMON);

        // Cycle between Title Showcase and Hall of Fame every ~7 seconds
        let page = (self.frame / 420) % 2;
        if page == 0 {
            // Animated Sinistar skull right in the center!
            let mouth = ((self.frame / 12) % 3) as usize;
            fb.draw_sinistar(SCREEN_W as i32 / 2, 130, SINISTAR_PIECES.len(), true, mouth, false, false);

            fb.draw_text_centered("BEWARE, I LIVE!", 166, COL_RED);

            // Controls & scoring summary
            if self.gamepad_connected {
                fb.draw_text_centered("GAMEPAD CONNECTED", 180, COL_CYAN);
                fb.draw_text_centered("PAD/STICK : STEER", 192, COL_CREAM);
                fb.draw_text_centered("B/Y/L: LASER  A/X/R: BOMB", 203, COL_CREAM);
                fb.draw_text_centered("START: PAUSE  SEL: OPT", 214, COL_GREY);
            } else {
                fb.draw_text_centered("ARROWS / WASD : STEER", 184, COL_CREAM);
                fb.draw_text_centered("SPACE / Z     : LASER", 195, COL_CREAM);
                fb.draw_text_centered("SHIFT / X     : SINIBOMB", 206, COL_CYAN);
            }

            fb.draw_text_centered("MINE CRYSTALS -> BUILD BOMBS", 228, COL_YELLOW);
            fb.draw_text_centered("13 SINIBOMBS DESTROY SINISTAR", 239, COL_SALMON);
        } else {
            fb.draw_text_centered("HALL OF FAME", 104, COL_YELLOW);
            fb.fill_rect(26, 114, 188, 1, COL_RED);
            for (i, e) in self.highscores.entries.iter().take(8).enumerate() {
                let y = 122 + (i as i32) * 14;
                let col = if i == 0 { COL_YELLOW } else if i < 3 { COL_SALMON } else { COL_CREAM };
                let line = format!("{}. {}  {:>7}  Z{}", i + 1, e.initials, e.score, e.zone);
                fb.draw_text_centered(&line, y, col);
            }
        }

        if (self.frame / 22) % 2 == 0 {
            if self.gamepad_connected {
                fb.draw_text_centered("PRESS START OR FIRE TO PLAY", 264, COL_YELLOW);
            } else {
                fb.draw_text_centered("PRESS 1 OR SPACE TO PLAY", 264, COL_YELLOW);
            }
        }
        fb.draw_text_centered("O: OPTIONS   F11: FULLSCREEN", 282, COL_GREY);
    }

    fn render_playfield(&self, fb: &mut Framebuffer, audio: &AudioEngine) {
        // Stars
        for s in &self.stars {
            let sx = s.x as i32;
            let sy = (HUD_H as i32) + (s.y as i32);
            fb.set_play_pixel(sx, sy, s.color);
            if self.mode == GameMode::Warping {
                fb.set_play_pixel(sx, sy - 1, COL_WHITE);
                fb.set_play_pixel(sx, sy - 2, COL_CYAN);
                fb.set_play_pixel(sx, sy - 3, COL_BLUE);
            }
        }

        // Planetoids
        for p in &self.planetoids {
            if let Some((mut sx, mut sy)) = self.world_to_screen(p.x, p.y) {
                if p.vib_timer > 0 {
                    sx += if (self.frame & 1) == 0 { 1 } else { -1 };
                    sy += if (self.frame & 2) == 0 { 1 } else { -1 };
                }
                fb.draw_play_sprite_centered(&SPR_PLANETS[p.kind], sx, sy);
            }
        }

        // Crystals (sparkling color cycle!)
        let cry_cols = [COL_WHITE, COL_YELLOW, COL_CYAN, COL_CREAM];
        let cry_col = cry_cols[((self.frame / 3) as usize) % cry_cols.len()];
        for c in &self.crystals {
            if let Some((sx, sy)) = self.world_to_screen(c.x, c.y) {
                fb.draw_play_sprite_tinted(&SPR_CRYSTAL, sx, sy, cry_col);
            }
        }

        // Sinistar
        if self.sinistar.pieces > 0 {
            if let Some((mut sx, mut sy)) = self.world_to_screen(self.sinistar.x, self.sinistar.y) {
                if self.sinistar.vib_timer > 0 {
                    sx += if (self.frame & 1) == 0 { 2 } else { -2 };
                    sy += if (self.frame & 2) == 0 { 1 } else { -1 };
                }
                let mouth = if audio.is_speaking() {
                    audio.speech_mouth_frame()
                } else if self.sinistar.alive {
                    // Subtle menacing chomp when chasing closely
                    ((self.frame / 14) % 2) as usize
                } else {
                    0
                };
                fb.draw_sinistar(
                    sx,
                    sy,
                    self.sinistar.pieces,
                    self.sinistar.alive,
                    mouth,
                    self.sinistar.flash_timer > 0,
                    true,
                );
            }
        }

        // Workers
        for w in &self.workers {
            if let Some((sx, sy)) = self.world_to_screen(w.x, w.y) {
                let idx = sprite_idx_16(w.angle) % SPR_WORKER.len();
                fb.draw_play_sprite_centered(&SPR_WORKER[idx], sx, sy);
                if w.carrying {
                    fb.draw_play_sprite_tinted(&SPR_CRYSTAL, sx, sy, cry_col);
                }
            }
        }

        // Warriors + rotating turret
        for w in &self.warriors {
            if let Some((sx, sy)) = self.world_to_screen(w.x, w.y) {
                fb.draw_play_sprite_centered(&SPR_WARRIOR, sx, sy);
                let tidx = ((w.turret_angle.rem_euclid(TAU) / TAU * SPR_TURRET.len() as f32).round() as usize) % SPR_TURRET.len();
                fb.draw_play_sprite_centered(&SPR_TURRET[tidx], sx, sy);
            }
        }

        // Sinibombs (pulsing 3-frame animation)
        let bframe = ((self.frame / 4) as usize) % SPR_SINIBOMB.len();
        for b in &self.sinibombs {
            if let Some((sx, sy)) = self.world_to_screen(b.x, b.y) {
                fb.draw_play_sprite_centered(&SPR_SINIBOMB[bframe], sx, sy);
            }
        }

        // Laser shots (`IPLSHOT` has 16 symmetric orientations spanning 0..180 deg, matching `SAM/PLSHOOT.ASM`)
        for s in &self.shots {
            if let Some((sx, sy)) = self.world_to_screen(s.x, s.y) {
                if s.from_player {
                    let idx = sprite_idx_32(s.angle) % SPR_PLSHOT.len();
                    fb.draw_play_sprite_centered(&SPR_PLSHOT[idx], sx, sy);
                } else {
                    let idx = ((self.frame / 2) as usize) % SPR_WARRSHOT.len();
                    fb.draw_play_sprite_centered(&SPR_WARRSHOT[idx], sx, sy);
                }
            }
        }

        // Player ship
        if self.player.alive {
            let blink = self.player.invuln_timer > 0 && (self.frame / 4) % 2 == 0;
            if !blink {
                if let Some((sx, sy)) = self.world_to_screen(self.player.x, self.player.y) {
                    let idx = sprite_idx_32(self.player.angle) % SPR_PLAYER.len();
                    fb.draw_play_sprite_centered(&SPR_PLAYER[idx], sx, sy);
                }
            }
        }

        // Explosions
        for ex in &self.explosions {
            if let Some((sx, sy)) = self.world_to_screen(ex.x, ex.y) {
                let prog = 1.0 - (ex.timer as f32 / ex.max_timer.max(1) as f32);
                let idx = ((prog * SPR_EXPLO.len() as f32) as usize).min(SPR_EXPLO.len() - 1);
                fb.draw_play_sprite_centered(&SPR_EXPLO[idx], sx, sy);
                if ex.big && ex.timer % 3 == 0 {
                    let fidx = (ex.timer as usize) % SPR_PLANFRAG.len();
                    fb.draw_play_sprite_centered(&SPR_PLANFRAG[fidx], sx + 4, sy - 3);
                }
            }
        }

        // Particles
        for pt in &self.particles {
            if let Some((sx, sy)) = self.world_to_screen(pt.x, pt.y) {
                if pt.size <= 1 {
                    fb.set_play_pixel(sx, sy, pt.color);
                } else {
                    for dy in 0..pt.size {
                        for dx in 0..pt.size {
                            fb.set_play_pixel(sx + dx, sy + dy, pt.color);
                        }
                    }
                }
            }
        }

        // Floating scores
        for fs in &self.floating_scores {
            if let Some((sx, sy)) = self.world_to_screen(fs.x, fs.y) {
                if sy >= HUD_H as i32 + 2 {
                    fb.draw_text(&fs.text, sx - 8, sy, fs.color);
                }
            }
        }

        // Active zone/event banner
        if let Some((ref msg, col, _)) = self.banner_msg {
            fb.draw_text_centered(msg, HUD_H as i32 + 18, col);
        }
    }

    fn render_hud(&self, fb: &mut Framebuffer) {
        let zkind = ZoneKind::from_zone(self.zone);
        let zcol = zkind.color();

        // Top HUD panel background
        fb.fill_rect(0, 0, SCREEN_W as i32, HUD_H as i32, COL_BLACK);
        // Bottom HUD divider line
        fb.fill_rect(0, HUD_H as i32 - 2, SCREEN_W as i32, 2, zcol);

        // Iconic Williams Sinistar scanner side fins!
        for i in 0..6 {
            let fy = 10 + i * 9;
            let len = 9 - i;
            fb.fill_rect(76 - len, fy, len, 2, COL_BLUE_GREY);
            fb.fill_rect(164, fy, len, 2, COL_BLUE_GREY);
        }

        // Scanner box (center: x=80..160, y=6..66 -> 80x60)
        let sc_x = 80i32;
        let sc_y = 6i32;
        let sc_w = 80i32;
        let sc_h = 60i32;
        fb.draw_rect_outline(sc_x - 1, sc_y - 1, sc_w + 2, sc_h + 2, zcol);

        // Helper to map world position relative to player into scanner box
        let map_scan = |wx: f32, wy: f32| -> (i32, i32) {
            let dx = toroidal_delta(self.player.x, wx, WORLD_W);
            let dy = toroidal_delta(self.player.y, wy, WORLD_H);
            let sx = sc_x + sc_w / 2 + ((dx / WORLD_W) * sc_w as f32).round() as i32;
            let sy = sc_y + sc_h / 2 + ((dy / WORLD_H) * sc_h as f32).round() as i32;
            (sx.clamp(sc_x, sc_x + sc_w - 1), sy.clamp(sc_y, sc_y + sc_h - 1))
        };

        // Scanner viewport rectangle (current visible screen)
        let vw = ((SCREEN_W as f32 / WORLD_W) * sc_w as f32).round() as i32;
        let vh = ((PLAY_H as f32 / WORLD_H) * sc_h as f32).round() as i32;
        let (vcx, vcy) = map_scan(self.cam_x, self.cam_y);
        fb.draw_rect_outline(
            (vcx - vw / 2).clamp(sc_x, sc_x + sc_w - vw),
            (vcy - vh / 2).clamp(sc_y, sc_y + sc_h - vh),
            vw,
            vh,
            COL_DARK_GREY,
        );

        // Scanner blips: planetoids, crystals, workers, warriors, sinibombs, Sinistar, player
        for p in &self.planetoids {
            let (sx, sy) = map_scan(p.x, p.y);
            fb.fill_rect(sx, sy, 2, 2, COL_TAN);
        }
        for c in &self.crystals {
            let (sx, sy) = map_scan(c.x, c.y);
            fb.set_pixel(sx, sy, if (self.frame & 4) == 0 { COL_YELLOW } else { COL_CYAN });
        }
        for w in &self.workers {
            let (sx, sy) = map_scan(w.x, w.y);
            fb.set_pixel(sx, sy, if w.carrying { COL_YELLOW } else { COL_BLUE });
        }
        for w in &self.warriors {
            let (sx, sy) = map_scan(w.x, w.y);
            fb.set_pixel(sx, sy, COL_RED);
        }
        for b in &self.sinibombs {
            let (sx, sy) = map_scan(b.x, b.y);
            fb.set_pixel(sx, sy, COL_WHITE);
        }
        // Sinistar blip (pulsing red/yellow crosshair)
        if self.sinistar.pieces > 0 {
            let (sx, sy) = map_scan(self.sinistar.x, self.sinistar.y);
            let scol = if self.sinistar.alive {
                if (self.frame / 4) % 2 == 0 { COL_RED } else { COL_YELLOW }
            } else {
                COL_SALMON
            };
            fb.fill_rect(sx - 1, sy - 1, 3, 3, scol);
        }
        // Player blip in center
        fb.fill_rect(sc_x + sc_w / 2, sc_y + sc_h / 2, 2, 2, COL_WHITE);

        // Left HUD: Score, Lives, Sinibombs
        fb.draw_text(&format!("{:>7}", self.score), 4, 7, COL_YELLOW);

        // Lives icons
        let shown_lives = (self.lives as usize).min(5);
        for i in 0..shown_lives {
            fb.draw_sprite(&SPR_PLAYER[0], 6 + (i as i32) * 11, 22);
        }

        // Sinibomb count
        fb.draw_sprite(&SPR_SINIBOMB[0], 6, 44);
        fb.draw_text(&format!("BOMBS {:02}", self.player.sinibombs), 15, 44, COL_CYAN);
        // Sinibomb bar
        let bar_w = (self.player.sinibombs as i32 * 52) / (MAX_SINIBOMBS as i32);
        fb.draw_rect_outline(6, 56, 54, 6, COL_BLUE);
        if bar_w > 0 {
            fb.fill_rect(7, 57, bar_w, 4, COL_CYAN);
        }

        // Right HUD: High score, Zone, Sinistar status
        let hi = self.highscores.top_score().max(self.score);
        fb.draw_text("HI", 174, 7, COL_GREY);
        fb.draw_text(&format!("{:>7}", hi), 188, 7, COL_CREAM);

        fb.draw_text(&format!("ZONE {}", self.zone), 174, 22, zcol);
        fb.draw_text(zkind.short_name(), 174, 32, COL_SALMON);

        if self.sinistar.alive {
            let col = if (self.frame / 6) % 2 == 0 { COL_RED } else { COL_YELLOW };
            fb.draw_text("SINISTAR!", 174, 45, col);
            let hp_w = (self.sinistar.hp_hits as i32 * 56) / (SINISTAR_KILL_HITS as i32);
            fb.draw_rect_outline(174, 56, 58, 6, COL_RED);
            if hp_w > 0 {
                fb.fill_rect(175, 57, hp_w, 4, COL_RED);
            }
        } else {
            fb.draw_text(&format!("BUILD {:02}", self.sinistar.pieces), 174, 45, COL_SALMON);
            let b_w = (self.sinistar.pieces as i32 * 56) / (SINISTAR_BUILD_PIECES as i32);
            fb.draw_rect_outline(174, 56, 58, 6, COL_BURGUNDY);
            if b_w > 0 {
                fb.fill_rect(175, 57, b_w, 4, COL_SALMON);
            }
        }
    }

    fn render_pause_overlay(&self, fb: &mut Framebuffer) {
        fb.fill_rect(42, 134, 156, 58, COL_BLACK);
        fb.draw_rect_outline(42, 134, 156, 58, COL_YELLOW);
        fb.draw_text_centered("PAUSED", 146, COL_YELLOW);
        fb.draw_text_centered("P / ESC : RESUME", 162, COL_CREAM);
        fb.draw_text_centered("O / TAB : OPTIONS", 174, COL_CYAN);
    }

    fn render_options(&self, fb: &mut Framebuffer) {
        fb.draw_text_centered("SINISTAR OPTIONS", 24, COL_YELLOW);
        fb.fill_rect(22, 36, 196, 1, COL_RED);

        let bonus_str = if self.settings.bonus_life_score == 0 {
            "NONE".to_string()
        } else {
            format!("{}", self.settings.bonus_life_score)
        };
        let items: [(&str, String); 9] = [
            ("SHIPS", format!("{}", self.settings.starting_lives)),
            ("BONUS SHIP", bonus_str),
            ("DIFFICULTY", self.settings.difficulty.label().to_string()),
            ("THRUSTER FLAME", if self.settings.thruster_tail { "ON" } else { "OFF" }.to_string()),
            ("CRT SCANLINES", if self.settings.scanlines { "ON" } else { "OFF" }.to_string()),
            ("FULLSCREEN", if self.settings.fullscreen { "ON" } else { "OFF" }.to_string()),
            ("VOLUME", format!("{}%", (self.settings.audio_volume * 100.0).round() as i32)),
            ("AUDIO", if self.settings.muted { "MUTED" } else { "ON" }.to_string()),
            ("RETURN", "".to_string()),
        ];

        for (i, (label, val)) in items.iter().enumerate() {
            let y = 54 + (i as i32) * 20;
            let sel = i == self.options_cursor;
            if sel {
                fb.fill_rect(18, y - 3, 204, 13, COL_BURGUNDY);
            }
            let lcol = if sel { COL_YELLOW } else { COL_CREAM };
            let vcol = if sel { COL_WHITE } else { COL_CYAN };
            if sel {
                fb.draw_text(">", 22, y, COL_YELLOW);
            }
            fb.draw_text(label, 32, y, lcol);
            if !val.is_empty() {
                let vw = Framebuffer::measure_text(val);
                fb.draw_text(val, 214 - vw, y, vcol);
            }
        }

        fb.draw_text_centered("UP/DOWN: SELECT  L/R: CHANGE", 252, COL_GREY);
        fb.draw_text_centered("ESC / O: SAVE AND RETURN", 266, COL_SALMON);
        let accent = williams_color(0o067);
        fb.draw_text_centered_rgb("SETTINGS SAVED AUTOMATICALLY", 282, accent);
    }

    fn render_highscore_entry(&self, fb: &mut Framebuffer) {
        fb.draw_text_centered("NEW HIGH SCORE!", 42, COL_YELLOW);
        fb.draw_text_centered(&format!("SCORE: {}", self.score), 64, COL_CREAM);
        fb.draw_text_centered(&format!("ZONE {}", self.zone), 80, COL_SALMON);

        fb.draw_text_centered("ENTER YOUR INITIALS", 118, COL_CYAN);

        for i in 0..3 {
            let x = 90 + (i as i32) * 24;
            let y = 148;
            let sel = i == self.hs_cursor;
            fb.draw_rect_outline(x - 4, y - 5, 16, 17, if sel { COL_YELLOW } else { COL_GREY });
            let ch = self.hs_initials[i] as char;
            fb.draw_text(&ch.to_string(), x + 1, y, if sel { COL_WHITE } else { COL_CREAM });
        }

        fb.draw_text_centered("UP/DOWN: LETTER", 200, COL_GREY);
        fb.draw_text_centered("ENTER / SPACE: CONFIRM", 214, COL_YELLOW);
    }
}
