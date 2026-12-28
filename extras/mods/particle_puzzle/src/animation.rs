//! Three-stage cinematic sky jigsaw animation:
//! 1) Gathering: glowing particles & golden waterfall streams converge into each luminous piece.
//! 2) Floating & Snapping: pieces hover in staggered 3D depth/tilt, then arc smoothly into their
//!    interlocking slots with a starburst flash on snap.
//! 3) Completed showcase (+ optional night-sky golden fireworks & drifting warm lanterns) and
//!    optional/on-demand stardust dissolve.

use crate::config::ProjectorConfig;
use crate::jigsaw::{BakedPuzzle, PIECE_PAD};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShowPhase {
    Assembling,
    Completed,
    Dissolving,
}

#[derive(Clone, Debug)]
struct PieceTrack {
    piece_idx: usize,
    /// Target offset from the canvas center `(right, up)` in blocks.
    target_right: f32,
    target_up: f32,
    /// Staggered floating staging pose before snapping into the final picture.
    stage_pos: [f64; 3],
    stage_rot: [f32; 3], // pitch, yaw, roll in radians
    /// Timing windows (seconds from show start).
    t_gather_start: f32,
    t_gather_end: f32,
    t_fly_start: f32,
    t_fly_end: f32,
    /// Has this piece already emitted its snap starburst?
    snapped_burst: bool,
    /// Pre-seeded start offsets for stage-1 particle convergence (1 per sample).
    particle_seeds: Vec<[f32; 3]>,
}

/// Live animated particle (golden waterfall sparks, snap bursts, fireworks, lanterns, dissolve).
#[derive(Clone, Copy, Debug)]
pub struct LiveParticle {
    pub pos: [f64; 3],
    pub vel: [f32; 3],
    pub gravity: f32,
    pub drag: f32,
    pub age: f32,
    pub max_age: f32,
    pub size: f32,
    pub rgb: u32,
    pub kind: ParticleKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParticleKind {
    Spark,
    GoldWaterfall,
    FireworkStreak,
    Lantern,
}

/// Extracted frame-ready pose of one jigsaw piece for `renderer.rs`.
#[derive(Clone, Copy, Debug)]
pub struct PiecePose {
    pub piece_idx: usize,
    pub center: [f64; 3],
    pub right_axis: [f32; 3],
    pub up_axis: [f32; 3],
    pub half_w: f32,
    pub half_h: f32,
    pub alpha: f32,
    /// Extra white-cyan glow factor (high right as a piece condenses or snaps).
    pub flash: f32,
}

/// One active sky puzzle show owned by the client renderer.
pub struct ActiveShow {
    pub dimension: String,
    pub origin: [f64; 3],
    pub canvas_center: [f64; 3],
    pub right_vec: [f32; 2],
    pub forward_vec: [f32; 2],
    pub cell_w: f32,
    pub cell_h: f32,
    pub puzzle: BakedPuzzle,
    pub fireworks: bool,
    pub auto_dissolve: bool,
    pub phase: ShowPhase,
    pub elapsed: f32,
    pub completed_at: f32,
    pub dissolve_start: f32,
    tracks: Vec<PieceTrack>,
    pub particles: Vec<LiveParticle>,
    rng: u64,
    firework_cooldown: f32,
    lantern_cooldown: f32,
    waterfall_accum: f32,
    /// Monotonically increasing revision so the renderer knows when to upload the dynamic atlas.
    pub texture_revision: u64,
}

impl ActiveShow {
    pub fn start(
        dimension: String,
        projector_pos: [i32; 3],
        cfg: &ProjectorConfig,
        fallback_yaw_deg: f32,
        puzzle: BakedPuzzle,
        texture_revision: u64,
    ) -> Self {
        let origin = [
            f64::from(projector_pos[0]) + 0.5,
            f64::from(projector_pos[1]) + 1.0,
            f64::from(projector_pos[2]) + 0.5,
        ];
        let (right_vec, forward_vec) = cfg.facing.basis(fallback_yaw_deg);
        let canvas_center = [
            origin[0] + f64::from(forward_vec[0] * cfg.forward_offset),
            origin[1] + f64::from(cfg.height_offset),
            origin[2] + f64::from(forward_vec[1] * cfg.forward_offset),
        ];

        let total_w = cfg.width_blocks;
        let total_h = (total_w / puzzle.aspect).clamp(4.0, 48.0);
        let cell_w = total_w / f32::from(puzzle.cols);
        let cell_h = total_h / f32::from(puzzle.rows);

        let n = puzzle.pieces.len().max(1);
        let total_dur = cfg.duration.assembly_seconds();

        // Build bottom-up / center-out pleasing reveal order (like pieces building upward into the sky).
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&a, &b| {
            let pa = &puzzle.pieces[a];
            let pb = &puzzle.pieces[b];
            // Bottom rows appear first, then weave left-right for dramatic assembly.
            let score_a = i32::from(puzzle.rows - 1 - pa.row) * 10
                + ((i32::from(pa.col) * 2 - i32::from(puzzle.cols)).abs());
            let score_b = i32::from(puzzle.rows - 1 - pb.row) * 10
                + ((i32::from(pb.col) * 2 - i32::from(puzzle.cols)).abs());
            score_a.cmp(&score_b).then_with(|| a.cmp(&b))
        });

        let mut rng = 0x9E37_79B9_7F4A_7C15_u64
            ^ ((projector_pos[0] as u64).wrapping_mul(73_856_093))
            ^ ((projector_pos[2] as u64).wrapping_mul(19_349_663))
            ^ (texture_revision.wrapping_mul(0x517C_C1B7_2722_0A95));

        let gather_len = (total_dur * 0.22).clamp(1.8, 4.5);
        let float_len = (total_dur * 0.14).clamp(1.0, 2.8);
        let fly_len = (total_dur * 0.18).clamp(1.4, 3.2);
        let stagger_span = (total_dur - gather_len - float_len - fly_len).max(1.5);

        let mut tracks = Vec::with_capacity(n);
        let mut max_end = 0.0_f32;

        for (rank, &piece_idx) in order.iter().enumerate() {
            let p = &puzzle.pieces[piece_idx];
            let target_right = (f32::from(p.col) + 0.5 - f32::from(puzzle.cols) * 0.5) * cell_w;
            let target_up = (f32::from(puzzle.rows) * 0.5 - (f32::from(p.row) + 0.5)) * cell_h;

            let frac = if n > 1 {
                rank as f32 / (n - 1) as f32
            } else {
                0.0
            };
            // Group into subtle waves so several pieces condense & hover together before merging!
            let wave = (frac * 3.0).floor() / 3.0;
            let t_gather_start = frac * stagger_span * 0.72 + wave * stagger_span * 0.28;
            let t_gather_end = t_gather_start + gather_len;
            let t_fly_start = t_gather_end + float_len;
            let t_fly_end = t_fly_start + fly_len;
            max_end = max_end.max(t_fly_end);

            // Staggered sky hover position (spread wider, slightly higher/lower & in depth).
            let spread_x = (next_f32(&mut rng) - 0.5) * total_w * 1.45;
            let spread_y = (next_f32(&mut rng) - 0.35) * total_h * 1.15 + 3.5;
            let spread_z = (next_f32(&mut rng) - 0.5) * 10.0;
            let stage_pos = [
                canvas_center[0]
                    + f64::from(right_vec[0] * (target_right * 0.7 + spread_x))
                    + f64::from(forward_vec[0] * spread_z),
                canvas_center[1] + f64::from(target_up * 0.65 + spread_y),
                canvas_center[2]
                    + f64::from(right_vec[1] * (target_right * 0.7 + spread_x))
                    + f64::from(forward_vec[1] * spread_z),
            ];
            let stage_rot = [
                (next_f32(&mut rng) - 0.5) * 0.45,
                (next_f32(&mut rng) - 0.5) * 0.75,
                (next_f32(&mut rng) - 0.5) * 0.55,
            ];

            // Pre-generate swirl starting vectors for each piece's convergence particles.
            let mut particle_seeds = Vec::with_capacity(p.samples.len());
            for _ in 0..p.samples.len() {
                let ang = next_f32(&mut rng) * std::f32::consts::TAU;
                let rad = 2.5 + next_f32(&mut rng) * (total_w * 0.45).clamp(4.0, 12.0);
                let dy = -3.0 - next_f32(&mut rng) * 10.0;
                particle_seeds.push([ang.cos() * rad, dy, ang.sin() * rad]);
            }

            tracks.push(PieceTrack {
                piece_idx,
                target_right,
                target_up,
                stage_pos,
                stage_rot,
                t_gather_start,
                t_gather_end,
                t_fly_start,
                t_fly_end,
                snapped_burst: false,
                particle_seeds,
            });
        }

        let mut show = Self {
            dimension,
            origin,
            canvas_center,
            right_vec,
            forward_vec,
            cell_w,
            cell_h,
            puzzle,
            fireworks: cfg.fireworks,
            auto_dissolve: cfg.auto_dissolve,
            phase: ShowPhase::Assembling,
            elapsed: 0.0,
            completed_at: max_end,
            dissolve_start: 0.0,
            tracks,
            particles: Vec::with_capacity(2048),
            rng,
            firework_cooldown: 1.2,
            lantern_cooldown: 0.25,
            waterfall_accum: 0.0,
            texture_revision,
        };

        // Pre-seed a few warm drifting night lanterns if atmosphere is enabled.
        if show.fireworks {
            for _ in 0..14 {
                show.spawn_lantern(true);
            }
        }
        show
    }

    /// Begin dissolving the completed picture into drifting starry dust.
    pub fn begin_dissolve(&mut self) {
        if self.phase == ShowPhase::Dissolving {
            return;
        }
        self.phase = ShowPhase::Dissolving;
        self.dissolve_start = self.elapsed;

        // Turn every piece's sampled pixels into glowing drifting stardust!
        let poses = self.piece_poses();
        for pose in poses {
            let piece = &self.puzzle.pieces[pose.piece_idx];
            for sample in &piece.samples {
                let sx = sample.local_x * self.cell_w;
                let sy = -sample.local_y * self.cell_h;
                let wx = pose.center[0] + f64::from(pose.right_axis[0] * sx + pose.up_axis[0] * sy);
                let wy = pose.center[1] + f64::from(pose.right_axis[1] * sx + pose.up_axis[1] * sy);
                let wz = pose.center[2] + f64::from(pose.right_axis[2] * sx + pose.up_axis[2] * sy);
                let vx = (next_f32(&mut self.rng) - 0.5) * 2.4;
                let vy = 0.6 + next_f32(&mut self.rng) * 2.6;
                let vz = (next_f32(&mut self.rng) - 0.5) * 2.4;
                let life = 2.6 + next_f32(&mut self.rng) * 2.4;
                self.particles.push(LiveParticle {
                    pos: [wx, wy, wz],
                    vel: [vx, vy, vz],
                    gravity: -0.15,
                    drag: 0.985,
                    age: 0.0,
                    max_age: life,
                    size: (self.cell_w * 0.075).clamp(0.14, 0.42),
                    rgb: sample.rgb,
                    kind: ParticleKind::Spark,
                });
            }
        }
    }

    /// Advance animation by `dt` seconds. Returns `false` once completely finished & dissolved.
    pub fn tick(&mut self, dt: f32) -> bool {
        let dt = dt.clamp(0.0, 0.1);
        self.elapsed += dt;

        // Transition assembling -> completed.
        if self.phase == ShowPhase::Assembling && self.elapsed >= self.completed_at {
            self.phase = ShowPhase::Completed;
            if self.fireworks {
                self.spawn_firework();
                self.spawn_firework();
            }
        }

        // Optional auto-dissolve 12 seconds after completion.
        if self.phase == ShowPhase::Completed
            && self.auto_dissolve
            && self.elapsed >= self.completed_at + 12.0
        {
            self.begin_dissolve();
        }

        // Emit snap starbursts when pieces click into place + golden waterfall sparks from active pieces.
        self.waterfall_accum += dt;
        let emit_waterfall = self.waterfall_accum >= 0.045;
        if emit_waterfall {
            self.waterfall_accum = 0.0;
        }

        let mut snap_events: Vec<([f64; 3], u32)> = Vec::new();
        let mut waterfall_sources: Vec<([f64; 3], u32)> = Vec::new();

        for track in &mut self.tracks {
            if self.elapsed >= track.t_fly_end && !track.snapped_burst {
                track.snapped_burst = true;
                let target = [
                    self.canvas_center[0] + f64::from(self.right_vec[0] * track.target_right),
                    self.canvas_center[1] + f64::from(track.target_up),
                    self.canvas_center[2] + f64::from(self.right_vec[1] * track.target_right),
                ];
                snap_events.push((target, self.puzzle.pieces[track.piece_idx].accent_rgb));
            }
            if emit_waterfall
                && self.phase != ShowPhase::Dissolving
                && self.elapsed >= track.t_gather_start
                && self.elapsed <= track.t_fly_end + 1.2
            {
                let pose = compute_track_pose(
                    track,
                    self.elapsed,
                    self.canvas_center,
                    self.right_vec,
                    self.forward_vec,
                    self.cell_w,
                    self.cell_h,
                );
                waterfall_sources
                    .push((pose.center, self.puzzle.pieces[track.piece_idx].accent_rgb));
            }
        }

        for (pos, rgb) in snap_events {
            self.spawn_snap_burst(pos, rgb);
        }
        for (center, rgb) in waterfall_sources {
            if self.particles.len() < 3600 {
                // Golden sparkling cascade pouring underneath assembling pieces!
                for _ in 0..3 {
                    let ox = (next_f32(&mut self.rng) - 0.5) * self.cell_w * 0.9;
                    let oy = (next_f32(&mut self.rng) - 0.5) * self.cell_h * 0.5;
                    let oz = (next_f32(&mut self.rng) - 0.5) * 0.6;
                    let is_gold = next_f32(&mut self.rng) < 0.72;
                    let color = if is_gold { 0xFF_E68A } else { rgb };
                    self.particles.push(LiveParticle {
                        pos: [
                            center[0]
                                + f64::from(self.right_vec[0] * ox + self.forward_vec[0] * oz),
                            center[1] + f64::from(oy - self.cell_h * 0.25),
                            center[2]
                                + f64::from(self.right_vec[1] * ox + self.forward_vec[1] * oz),
                        ],
                        vel: [
                            (next_f32(&mut self.rng) - 0.5) * 1.1,
                            -1.4 - next_f32(&mut self.rng) * 2.2,
                            (next_f32(&mut self.rng) - 0.5) * 1.1,
                        ],
                        gravity: -2.2,
                        drag: 0.985,
                        age: 0.0,
                        max_age: 1.1 + next_f32(&mut self.rng) * 1.4,
                        size: (self.cell_w * 0.048).clamp(0.11, 0.28),
                        rgb: color,
                        kind: ParticleKind::GoldWaterfall,
                    });
                }
            }
        }

        // Ambient night-sky fireworks & drifting warm orange lanterns.
        if self.fireworks && self.phase != ShowPhase::Dissolving {
            self.firework_cooldown -= dt;
            if self.firework_cooldown <= 0.0 {
                self.firework_cooldown = 2.6 + next_f32(&mut self.rng) * 2.8;
                self.spawn_firework();
            }
            self.lantern_cooldown -= dt;
            if self.lantern_cooldown <= 0.0 && self.particles.len() < 3800 {
                self.lantern_cooldown = 0.65 + next_f32(&mut self.rng) * 0.7;
                self.spawn_lantern(false);
            }
        }

        // Integrate live particles.
        let mut i = 0;
        while i < self.particles.len() {
            let p = &mut self.particles[i];
            p.age += dt;
            if p.age >= p.max_age {
                self.particles.swap_remove(i);
                continue;
            }
            let drag_factor = p.drag.powf(dt * 60.0);
            p.vel[0] *= drag_factor;
            p.vel[1] = p.vel[1] * drag_factor + p.gravity * dt;
            p.vel[2] *= drag_factor;
            if p.kind == ParticleKind::Lantern {
                let sway = (self.elapsed * 0.9 + (i as f32) * 0.7).sin() * 0.25;
                p.pos[0] += f64::from((p.vel[0] + sway) * dt);
            } else {
                p.pos[0] += f64::from(p.vel[0] * dt);
            }
            p.pos[1] += f64::from(p.vel[1] * dt);
            p.pos[2] += f64::from(p.vel[2] * dt);
            i += 1;
        }

        if self.phase == ShowPhase::Dissolving {
            let since = self.elapsed - self.dissolve_start;
            return since < 5.5 && !self.particles.is_empty();
        }
        true
    }

    fn spawn_snap_burst(&mut self, center: [f64; 3], accent_rgb: u32) {
        if self.particles.len() > 3800 {
            return;
        }
        for k in 0..38 {
            let theta = (k as f32 / 38.0) * std::f32::consts::TAU + next_f32(&mut self.rng) * 0.2;
            let elev = (next_f32(&mut self.rng) - 0.5) * 1.1;
            let speed = 2.5 + next_f32(&mut self.rng) * 4.5;
            let vx = theta.cos() * elev.cos() * speed;
            let vy = elev.sin() * speed;
            let vz = theta.sin() * elev.cos() * speed;
            let rgb = if k % 3 == 0 { 0xFF_F3B0 } else { accent_rgb };
            self.particles.push(LiveParticle {
                pos: center,
                vel: [vx, vy, vz],
                gravity: -1.8,
                drag: 0.95,
                age: 0.0,
                max_age: 0.8 + next_f32(&mut self.rng) * 0.9,
                size: (self.cell_w * 0.055).clamp(0.12, 0.30),
                rgb,
                kind: ParticleKind::Spark,
            });
        }
    }

    fn spawn_firework(&mut self) {
        if self.particles.len() > 3600 {
            return;
        }
        let total_w = self.cell_w * f32::from(self.puzzle.cols);
        let total_h = self.cell_h * f32::from(self.puzzle.rows);
        // Place fireworks flanking the upper-left and upper-right night sky around the puzzle!
        let side = if next_f32(&mut self.rng) < 0.5 {
            -1.0
        } else {
            1.0
        };
        let offset_r = side * (total_w * 0.62 + next_f32(&mut self.rng) * (total_w * 0.45));
        let offset_u = total_h * 0.25 + next_f32(&mut self.rng) * (total_h * 0.55);
        let offset_f = 3.0 + next_f32(&mut self.rng) * 8.0;
        let center = [
            self.canvas_center[0]
                + f64::from(self.right_vec[0] * offset_r + self.forward_vec[0] * offset_f),
            self.canvas_center[1] + f64::from(offset_u),
            self.canvas_center[2]
                + f64::from(self.right_vec[1] * offset_r + self.forward_vec[1] * offset_f),
        ];
        // Golden burst or cyan-emerald burst like the reference screenshot.
        let palette = [0xFF_E47A, 0xFF_C857, 0x7E_F9FF, 0xA8_FF9E, 0xFF_A3D8];
        let base_rgb = palette[(next_u32(&mut self.rng) as usize) % palette.len()];

        for _ in 0..72 {
            let z = next_f32(&mut self.rng) * 2.0 - 1.0;
            let phi = next_f32(&mut self.rng) * std::f32::consts::TAU;
            let r_xy = (1.0 - z * z).max(0.0).sqrt();
            let speed = 4.5 + next_f32(&mut self.rng) * 5.0;
            self.particles.push(LiveParticle {
                pos: center,
                vel: [
                    r_xy * phi.cos() * speed,
                    z * speed,
                    r_xy * phi.sin() * speed,
                ],
                gravity: -2.4,
                drag: 0.945,
                age: 0.0,
                max_age: 1.5 + next_f32(&mut self.rng) * 1.1,
                size: 0.22,
                rgb: base_rgb,
                kind: ParticleKind::FireworkStreak,
            });
        }
    }

    fn spawn_lantern(&mut self, pre_warm: bool) {
        let total_w = self.cell_w * f32::from(self.puzzle.cols);
        let total_h = self.cell_h * f32::from(self.puzzle.rows);
        let offset_r = (next_f32(&mut self.rng) - 0.5) * total_w * 2.3;
        let offset_f = (next_f32(&mut self.rng) - 0.4) * 16.0;
        let start_y = if pre_warm {
            self.canvas_center[1] + f64::from((next_f32(&mut self.rng) - 0.5) * total_h * 1.6)
        } else {
            self.canvas_center[1] - f64::from(total_h * 0.85)
        };
        let pos = [
            self.canvas_center[0]
                + f64::from(self.right_vec[0] * offset_r + self.forward_vec[0] * offset_f),
            start_y,
            self.canvas_center[2]
                + f64::from(self.right_vec[1] * offset_r + self.forward_vec[1] * offset_f),
        ];
        let max_age = 11.0 + next_f32(&mut self.rng) * 9.0;
        self.particles.push(LiveParticle {
            pos,
            vel: [0.0, 0.75 + next_f32(&mut self.rng) * 0.65, 0.0],
            gravity: 0.0,
            drag: 1.0,
            age: if pre_warm {
                next_f32(&mut self.rng) * max_age * 0.5
            } else {
                0.0
            },
            max_age,
            size: 0.42 + next_f32(&mut self.rng) * 0.22,
            rgb: 0xFF_8638,
            kind: ParticleKind::Lantern,
        });
    }

    /// Current frame's visible jigsaw piece poses (used by `renderer.rs`).
    pub fn piece_poses(&self) -> Vec<PiecePose> {
        if self.phase == ShowPhase::Dissolving {
            let fade = (1.0 - (self.elapsed - self.dissolve_start) / 0.55).clamp(0.0, 1.0);
            if fade <= 0.01 {
                return Vec::new();
            }
            return self
                .tracks
                .iter()
                .map(|tr| {
                    let mut p = compute_track_pose(
                        tr,
                        self.completed_at,
                        self.canvas_center,
                        self.right_vec,
                        self.forward_vec,
                        self.cell_w,
                        self.cell_h,
                    );
                    p.alpha *= fade;
                    p
                })
                .collect();
        }
        let mut out = Vec::with_capacity(self.tracks.len());
        for tr in &self.tracks {
            if self.elapsed < tr.t_gather_start {
                continue;
            }
            let pose = compute_track_pose(
                tr,
                self.elapsed,
                self.canvas_center,
                self.right_vec,
                self.forward_vec,
                self.cell_w,
                self.cell_h,
            );
            if pose.alpha > 0.01 {
                out.push(pose);
            }
        }
        out
    }

    /// Stage-1 converging particles for pieces currently in their `Gathering` window.
    /// Emitted directly as `(world_pos, size, argb)` to avoid huge particle buffer churn.
    pub fn gathering_particles(&self, out: &mut Vec<([f64; 3], f32, u32)>) {
        if self.phase == ShowPhase::Dissolving {
            return;
        }
        let base_size = (self.cell_w * 0.068).clamp(0.12, 0.34);
        for tr in &self.tracks {
            if self.elapsed < tr.t_gather_start || self.elapsed > tr.t_gather_end + 0.15 {
                continue;
            }
            let raw_t = ((self.elapsed - tr.t_gather_start)
                / (tr.t_gather_end - tr.t_gather_start))
                .clamp(0.0, 1.0);
            let ease = ease_out_cubic(raw_t);
            let pose = compute_track_pose(
                tr,
                self.elapsed,
                self.canvas_center,
                self.right_vec,
                self.forward_vec,
                self.cell_w,
                self.cell_h,
            );
            let piece = &self.puzzle.pieces[tr.piece_idx];
            // Fade individual particles smoothly as the solid glowing piece materializes.
            let alpha_f = if raw_t < 0.15 {
                raw_t / 0.15
            } else if raw_t > 0.82 {
                (1.0 - (raw_t - 0.82) / 0.18).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let a8 = (alpha_f * 245.0).round() as u32;
            if a8 < 8 {
                continue;
            }
            let swirl = (1.0 - ease) * 3.8;
            let (sin_s, cos_s) = swirl.sin_cos();

            for (sample, seed) in piece.samples.iter().zip(&tr.particle_seeds) {
                let sx = sample.local_x * self.cell_w;
                let sy = -sample.local_y * self.cell_h;
                let dest_x =
                    pose.center[0] + f64::from(pose.right_axis[0] * sx + pose.up_axis[0] * sy);
                let dest_y =
                    pose.center[1] + f64::from(pose.right_axis[1] * sx + pose.up_axis[1] * sy);
                let dest_z =
                    pose.center[2] + f64::from(pose.right_axis[2] * sx + pose.up_axis[2] * sy);

                let rem = 1.0 - ease;
                let rx = seed[0] * cos_s - seed[2] * sin_s;
                let rz = seed[0] * sin_s + seed[2] * cos_s;
                let px = dest_x + f64::from(rx * rem);
                let py = dest_y + f64::from(seed[1] * rem * rem);
                let pz = dest_z + f64::from(rz * rem);

                // Mix bright golden/cyan shimmer early, then reveal true image pixel colors!
                let rgb = if raw_t < 0.35 {
                    blend_rgb(0xFF_EA94, sample.rgb, raw_t / 0.35)
                } else {
                    sample.rgb
                };
                out.push((
                    [px, py, pz],
                    base_size * (0.75 + 0.55 * rem),
                    (a8 << 24) | rgb,
                ));
            }
        }
    }
}

fn compute_track_pose(
    tr: &PieceTrack,
    elapsed: f32,
    canvas_center: [f64; 3],
    right_vec: [f32; 2],
    forward_vec: [f32; 2],
    cell_w: f32,
    cell_h: f32,
) -> PiecePose {
    let target = [
        canvas_center[0] + f64::from(right_vec[0] * tr.target_right),
        canvas_center[1] + f64::from(tr.target_up),
        canvas_center[2] + f64::from(right_vec[1] * tr.target_right),
    ];

    let (center, rot, alpha, scale, flash) = if elapsed < tr.t_gather_end {
        // Stage 1: piece condenses in place at its sky hover point with glowing cyan-white flash.
        let t =
            ((elapsed - tr.t_gather_start) / (tr.t_gather_end - tr.t_gather_start)).clamp(0.0, 1.0);
        let alpha = ((t - 0.38) / 0.62).clamp(0.0, 1.0);
        let bob = (elapsed * 1.8 + tr.piece_idx as f32).sin() * 0.35;
        let mut c = tr.stage_pos;
        c[1] += f64::from(bob);
        let flash = (1.0 - alpha) * 0.85;
        (
            c,
            tr.stage_rot,
            alpha,
            0.85 + 0.15 * ease_out_cubic(t),
            flash,
        )
    } else if elapsed < tr.t_fly_start {
        // Stage 2a: floating & gently swaying in the night sky before merging.
        let bob = (elapsed * 1.8 + tr.piece_idx as f32).sin() * 0.4;
        let mut c = tr.stage_pos;
        c[1] += f64::from(bob);
        let mut r = tr.stage_rot;
        r[1] += (elapsed - tr.t_gather_end) * 0.25;
        let post_condense_glow = (1.0 - (elapsed - tr.t_gather_end) / 0.9).clamp(0.0, 1.0) * 0.45;
        (c, r, 1.0, 1.0, post_condense_glow)
    } else if elapsed < tr.t_fly_end {
        // Stage 2b: graceful curved arc into interlocking target slot.
        let u = ((elapsed - tr.t_fly_start) / (tr.t_fly_end - tr.t_fly_start)).clamp(0.0, 1.0);
        let e = ease_in_out_cubic(u);
        let arc_h = (u * std::f32::consts::PI).sin() * 2.2;
        let c = [
            tr.stage_pos[0] + (target[0] - tr.stage_pos[0]) * f64::from(e),
            tr.stage_pos[1] + (target[1] - tr.stage_pos[1]) * f64::from(e) + f64::from(arc_h),
            tr.stage_pos[2] + (target[2] - tr.stage_pos[2]) * f64::from(e),
        ];
        let rem = 1.0 - e;
        let r = [
            tr.stage_rot[0] * rem,
            tr.stage_rot[1] * rem,
            tr.stage_rot[2] * rem,
        ];
        (c, r, 1.0, 1.0, 0.12 * (1.0 - u))
    } else {
        // Stage 3: locked seamlessly into the completed picture with a snap flash!
        let since_snap = elapsed - tr.t_fly_end;
        let flash = (1.0 - since_snap / 0.55).clamp(0.0, 1.0) * 0.65;
        (target, [0.0, 0.0, 0.0], 1.0, 1.0, flash)
    };

    // Build orthonormal basis for the piece in world space, then apply local pitch/yaw/roll.
    let base_right = [right_vec[0], 0.0, right_vec[1]];
    let base_up = [0.0, 1.0, 0.0];
    let base_fwd = [forward_vec[0], 0.0, forward_vec[1]];

    let (right_axis, up_axis) = rotate_basis(base_right, base_up, base_fwd, rot[0], rot[1], rot[2]);
    let pad_scale = (1.0 + 2.0 * PIECE_PAD) * 0.5 * scale;
    PiecePose {
        piece_idx: tr.piece_idx,
        center,
        right_axis,
        up_axis,
        half_w: cell_w * pad_scale,
        half_h: cell_h * pad_scale,
        alpha,
        flash,
    }
}

fn rotate_basis(
    r: [f32; 3],
    u: [f32; 3],
    f: [f32; 3],
    pitch: f32,
    yaw: f32,
    roll: f32,
) -> ([f32; 3], [f32; 3]) {
    let (sr, cr) = roll.sin_cos();
    let (sy, cy) = yaw.sin_cos();
    let (sp, cp) = pitch.sin_cos();

    // Rotate local (1,0,0) and (0,1,0) by R_y(yaw) * R_x(pitch) * R_z(roll).
    let lx = [cy * cr + sy * sp * sr, cp * sr, -sy * cr + cy * sp * sr];
    let ly = [-cy * sr + sy * sp * cr, cp * cr, sy * sr + cy * sp * cr];

    let map = |v: [f32; 3]| -> [f32; 3] {
        [
            r[0] * v[0] + u[0] * v[1] + f[0] * v[2],
            r[1] * v[0] + u[1] * v[1] + f[1] * v[2],
            r[2] * v[0] + u[2] * v[1] + f[2] * v[2],
        ]
    };
    (map(lx), map(ly))
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t;
    1.0 - u * u * u
}

fn ease_in_out_cubic(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) * 0.5
    }
}

fn blend_rgb(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |ca: u32, cb: u32| -> u32 {
        (ca as f32 + (cb as f32 - ca as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u32
    };
    let r = mix((a >> 16) & 0xFF, (b >> 16) & 0xFF);
    let g = mix((a >> 8) & 0xFF, (b >> 8) & 0xFF);
    let bl = mix(a & 0xFF, b & 0xFF);
    (r << 16) | (g << 8) | bl
}

fn next_u32(state: &mut u64) -> u32 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    (*state >> 32) as u32
}

fn next_f32(state: &mut u64) -> f32 {
    (next_u32(state) as f32) / (u32::MAX as f32)
}
