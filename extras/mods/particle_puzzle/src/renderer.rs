//! World-space 3D rendering for the Particle Puzzle Projector:
//! - Primary path: custom optional `RenderPipeline` sampling our baked RGBA jigsaw atlas
//!   (`TextureSource::DynamicTexture`), drawing double-sided luminous jigsaw pieces at crisp image
//!   resolution.
//! - Particle & ambient layer: `WorldDrawContext::quads` draws converging stage-1 particles,
//!   golden cascading waterfall sparks, snap starbursts, sky fireworks streaks, and warm drifting
//!   orange lanterns (plus automatic mosaic fallback if the custom pipeline is ever unavailable).

use crate::animation::{ActiveShow, ParticleKind, PiecePose};
use mod_api::{
    ClientHost, DrawBindings, Identifier, MeshDraw, PipelineBlend, RegisterRenderPipelinesEvent,
    RenderPipeline, RenderPipelineRef, Sampler, SamplerAddress, SamplerFilter, TextureSource,
    WorldDepth, WorldDrawContext, WorldQuad, WorldRenderView,
};

pub const PIPELINE_ID: &str = "particle_puzzle:jigsaw_piece";
pub const SHADER_ID: &str = "particle_puzzle:core/puzzle_piece";
pub const ATLAS_TEX_ID: &str = "particle_puzzle:dynamic/atlas";

/// Register the optional translucent double-sided jigsaw piece pipeline.
pub fn register_pipelines(event: &mut RegisterRenderPipelinesEvent<'_>) {
    let Ok(id) = Identifier::parse(PIPELINE_ID) else {
        return;
    };
    let Ok(shader) = Identifier::parse(SHADER_ID) else {
        return;
    };
    let Ok(vsh) = Identifier::parse("minecraft:core/position_tex_color") else {
        return;
    };
    event.register(
        RenderPipeline::new(id, shader, PipelineBlend::Translucent, WorldDepth::Tested)
            .vertex_shader(vsh)
            .cull(false)
            .sampler(
                "PuzzleTex",
                Sampler::new(SamplerFilter::Linear, SamplerAddress::ClampToEdge),
            )
            .optional(),
    );
}

#[derive(Default)]
pub struct RenderState {
    pub pipeline: Option<RenderPipelineRef>,
    uploaded_revision: u64,
    uploaded_size: (u32, u32),
    /// Reusable per-frame scratch buffers to avoid allocations on the hot render path.
    vertex_bytes: Vec<u8>,
    world_quads: Vec<WorldQuad>,
    gather_scratch: Vec<([f64; 3], f32, u32)>,
}

impl RenderState {
    pub fn refresh_pipeline(&mut self, render_assets: &dyn mod_api::RenderAssets) {
        self.pipeline = Identifier::parse(PIPELINE_ID)
            .ok()
            .and_then(|id| render_assets.render_pipeline(&id).ok());
    }

    /// Upload or update the dynamic RGBA jigsaw atlas on the client thread whenever the active
    /// show changes image or grid dimensions.
    pub fn ensure_atlas_uploaded(&mut self, host: &mut dyn ClientHost, show: &ActiveShow) {
        if self.uploaded_revision == show.texture_revision {
            return;
        }
        let Ok(id) = Identifier::parse(ATLAS_TEX_ID) else {
            return;
        };
        let (w, h) = (show.puzzle.atlas_w, show.puzzle.atlas_h);
        let result = if self.uploaded_revision != 0 {
            host.update_dynamic_texture(&id, w, h, &show.puzzle.atlas_rgba)
        } else {
            host.create_dynamic_texture(&id, w, h, 1, &show.puzzle.atlas_rgba)
        };
        match result {
            Ok(()) => {
                self.uploaded_revision = show.texture_revision;
                self.uploaded_size = (w, h);
            }
            Err(err) => {
                // Retry with fresh creation if update failed after a resource reload.
                if host
                    .create_dynamic_texture(&id, w, h, 1, &show.puzzle.atlas_rgba)
                    .is_ok()
                {
                    self.uploaded_revision = show.texture_revision;
                    self.uploaded_size = (w, h);
                } else {
                    log::warn!("particle_puzzle: dynamic atlas upload failed: {err:?}");
                }
            }
        }
    }

    /// Submit all glowing jigsaw pieces, converging particles, golden waterfalls, fireworks and
    /// drifting lanterns for the current frame.
    pub fn submit(
        &mut self,
        view: &WorldRenderView<'_>,
        draw: &mut dyn WorldDrawContext,
        show: &ActiveShow,
    ) {
        if view.camera.dimension != show.dimension {
            return;
        }
        let cam = view.camera.position;
        let (cam_right, cam_up) = camera_billboard_axes(view.camera.yaw, view.camera.pitch);

        let poses = show.piece_poses();
        let mut drew_textured = false;

        // 1. Textured glowing jigsaw pieces via our custom RenderPipeline + DynamicTexture.
        if let Some(pipeline) = self.pipeline
            && self.uploaded_revision == show.texture_revision
            && !poses.is_empty()
            && let Ok(tex_id) = Identifier::parse(ATLAS_TEX_ID)
        {
            self.vertex_bytes.clear();
            self.vertex_bytes.reserve(poses.len() * 4 * 24);
            for pose in &poses {
                let piece = &show.puzzle.pieces[pose.piece_idx];
                push_piece_quad_vertices(&mut self.vertex_bytes, cam, pose, piece.uv);
            }
            let vert_count = (self.vertex_bytes.len() / 24) as u32;
            if vert_count >= 4 {
                let bindings = DrawBindings::default()
                    .texture("PuzzleTex", TextureSource::DynamicTexture(&tex_id));
                if draw
                    .draw_vertices(
                        pipeline,
                        &[&self.vertex_bytes],
                        None,
                        MeshDraw::vertices(0..vert_count),
                        &bindings,
                    )
                    .is_ok()
                {
                    drew_textured = true;
                }
            }
        }

        // 2. Build unlit WorldQuads for particles, golden waterfalls, fireworks, lanterns
        //    (and fallback mosaic pieces if custom pipeline was unavailable).
        self.world_quads.clear();

        if !drew_textured {
            for pose in &poses {
                push_fallback_mosaic_piece(&mut self.world_quads, show, pose);
            }
        }

        // Stage-1 converging particles
        self.gather_scratch.clear();
        show.gathering_particles(&mut self.gather_scratch);
        for &(pos, size, argb) in &self.gather_scratch {
            push_billboard(
                &mut self.world_quads,
                pos,
                cam_right,
                cam_up,
                size,
                size,
                argb,
            );
        }

        // Live physics particles (golden waterfall, snap bursts, fireworks, warm lanterns)
        for p in &show.particles {
            let life_t = (p.age / p.max_age).clamp(0.0, 1.0);
            match p.kind {
                ParticleKind::Lantern => {
                    // Warm glowing sky lantern: fade in and out gently, upright glowing cylinder + inner core.
                    let fade = if life_t < 0.12 {
                        life_t / 0.12
                    } else if life_t > 0.85 {
                        (1.0 - life_t) / 0.15
                    } else {
                        1.0
                    };
                    let a_outer = (fade * 210.0).round() as u32;
                    let a_core = (fade * 255.0).round() as u32;
                    if a_outer > 6 {
                        // Outer warm amber body (taller than wide, like a Kongming lantern)
                        push_billboard(
                            &mut self.world_quads,
                            p.pos,
                            cam_right,
                            [0.0, 1.0, 0.0],
                            p.size * 0.72,
                            p.size * 1.18,
                            (a_outer << 24) | 0xFF_7A26,
                        );
                        // Bright incandescent bottom flame core
                        push_billboard(
                            &mut self.world_quads,
                            [p.pos[0], p.pos[1] - f64::from(p.size * 0.18), p.pos[2]],
                            cam_right,
                            [0.0, 1.0, 0.0],
                            p.size * 0.38,
                            p.size * 0.48,
                            (a_core << 24) | 0xFF_F2B2,
                        );
                    }
                }
                ParticleKind::FireworkStreak => {
                    // Elongated glowing streak along velocity vector!
                    let fade = (1.0 - life_t * life_t).clamp(0.0, 1.0);
                    let a8 = (fade * 250.0).round() as u32;
                    if a8 > 8 {
                        let speed =
                            (p.vel[0] * p.vel[0] + p.vel[1] * p.vel[1] + p.vel[2] * p.vel[2])
                                .sqrt()
                                .max(0.1);
                        let dir = [p.vel[0] / speed, p.vel[1] / speed, p.vel[2] / speed];
                        let tail_len = (speed * 0.14).clamp(0.35, 1.45);
                        let view_dir = [
                            (cam[0] - p.pos[0]) as f32,
                            (cam[1] - p.pos[1]) as f32,
                            (cam[2] - p.pos[2]) as f32,
                        ];
                        let side = normalize_or(cross(dir, view_dir), cam_right);
                        let hw = p.size * 0.36;
                        let head = p.pos;
                        let tail = [
                            p.pos[0] - f64::from(dir[0] * tail_len),
                            p.pos[1] - f64::from(dir[1] * tail_len),
                            p.pos[2] - f64::from(dir[2] * tail_len),
                        ];
                        let corners = [
                            [
                                head[0] - f64::from(side[0] * hw),
                                head[1] - f64::from(side[1] * hw),
                                head[2] - f64::from(side[2] * hw),
                            ],
                            [
                                tail[0] - f64::from(side[0] * hw * 0.4),
                                tail[1] - f64::from(side[1] * hw * 0.4),
                                tail[2] - f64::from(side[2] * hw * 0.4),
                            ],
                            [
                                tail[0] + f64::from(side[0] * hw * 0.4),
                                tail[1] + f64::from(side[1] * hw * 0.4),
                                tail[2] + f64::from(side[2] * hw * 0.4),
                            ],
                            [
                                head[0] + f64::from(side[0] * hw),
                                head[1] + f64::from(side[1] * hw),
                                head[2] + f64::from(side[2] * hw),
                            ],
                        ];
                        self.world_quads.push(WorldQuad::new(
                            corners,
                            (a8 << 24) | p.rgb,
                            WorldDepth::Tested,
                        ));
                    }
                }
                ParticleKind::GoldWaterfall | ParticleKind::Spark => {
                    let fade = (1.0 - life_t).clamp(0.0, 1.0);
                    let a8 = (fade * 245.0).round() as u32;
                    if a8 > 8 {
                        let sz = p.size * (0.55 + 0.55 * fade);
                        push_billboard(
                            &mut self.world_quads,
                            p.pos,
                            cam_right,
                            cam_up,
                            sz,
                            sz,
                            (a8 << 24) | p.rgb,
                        );
                    }
                }
            }
        }

        if !self.world_quads.is_empty() {
            let _ = draw.quads(&self.world_quads);
        }
    }
}

/// Append 4 `VertexFormat::position_tex_color` vertices (24 bytes each, camera-relative positions)
/// representing one jigsaw piece quad (top-left, bottom-left, bottom-right, top-right).
fn push_piece_quad_vertices(buf: &mut Vec<u8>, cam: [f64; 3], pose: &PiecePose, uv: [f32; 4]) {
    let rx = f64::from(pose.right_axis[0] * pose.half_w);
    let ry = f64::from(pose.right_axis[1] * pose.half_w);
    let rz = f64::from(pose.right_axis[2] * pose.half_w);
    let ux = f64::from(pose.up_axis[0] * pose.half_h);
    let uy = f64::from(pose.up_axis[1] * pose.half_h);
    let uz = f64::from(pose.up_axis[2] * pose.half_h);

    let cx = pose.center[0] - cam[0];
    let cy = pose.center[1] - cam[1];
    let cz = pose.center[2] - cam[2];

    let [u0, v0, u1, v1] = uv;
    // Slight cool-white brightness boost when condensing or snapping into place.
    let tint_r = 255u8;
    let tint_g = 255u8;
    let tint_b = 255u8;
    let tint_a = (pose.alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    let color = [tint_r, tint_g, tint_b, tint_a];

    // Quad corner order: top-left, bottom-left, bottom-right, top-right.
    let verts: [([f32; 3], [f32; 2]); 4] = [
        (
            [
                (cx - rx + ux) as f32,
                (cy - ry + uy) as f32,
                (cz - rz + uz) as f32,
            ],
            [u0, v0],
        ),
        (
            [
                (cx - rx - ux) as f32,
                (cy - ry - uy) as f32,
                (cz - rz - uz) as f32,
            ],
            [u0, v1],
        ),
        (
            [
                (cx + rx - ux) as f32,
                (cy + ry - uy) as f32,
                (cz + rz - uz) as f32,
            ],
            [u1, v1],
        ),
        (
            [
                (cx + rx + ux) as f32,
                (cy + ry + uy) as f32,
                (cz + rz + uz) as f32,
            ],
            [u1, v0],
        ),
    ];

    for (pos, tex) in verts {
        buf.extend_from_slice(&pos[0].to_le_bytes());
        buf.extend_from_slice(&pos[1].to_le_bytes());
        buf.extend_from_slice(&pos[2].to_le_bytes());
        buf.extend_from_slice(&tex[0].to_le_bytes());
        buf.extend_from_slice(&tex[1].to_le_bytes());
        buf.extend_from_slice(&color);
    }

    // If `flash > 0.05`, overlay a subtle extra luminous glow pass slightly offset toward viewer.
    if pose.flash > 0.05 {
        let glow_a = ((pose.flash * pose.alpha).clamp(0.0, 0.75) * 180.0).round() as u8;
        if glow_a > 6 {
            let glow_color = [220u8, 245u8, 255u8, glow_a];
            for (pos, tex) in verts {
                buf.extend_from_slice(&pos[0].to_le_bytes());
                buf.extend_from_slice(&pos[1].to_le_bytes());
                buf.extend_from_slice(&pos[2].to_le_bytes());
                buf.extend_from_slice(&tex[0].to_le_bytes());
                buf.extend_from_slice(&tex[1].to_le_bytes());
                buf.extend_from_slice(&glow_color);
            }
        }
    }
}

/// Fallback mosaic renderer using pure `WorldQuad`s if a GPU cannot compile the custom pipeline.
fn push_fallback_mosaic_piece(out: &mut Vec<WorldQuad>, show: &ActiveShow, pose: &PiecePose) {
    let piece = &show.puzzle.pieces[pose.piece_idx];
    let a8 = (pose.alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    if a8 < 8 {
        return;
    }
    let scale = pose.half_w / ((0.5 + crate::jigsaw::PIECE_PAD) * show.cell_w).max(0.001);
    let cw = show.cell_w * scale;
    let ch = show.cell_h * scale;
    for cell in &piece.fallback_cells {
        let sx = cell.local_x * cw;
        let sy = -cell.local_y * ch;
        let hw = cell.half_w * cw;
        let hh = cell.half_h * ch;
        let cx = pose.center[0] + f64::from(pose.right_axis[0] * sx + pose.up_axis[0] * sy);
        let cy = pose.center[1] + f64::from(pose.right_axis[1] * sx + pose.up_axis[1] * sy);
        let cz = pose.center[2] + f64::from(pose.right_axis[2] * sx + pose.up_axis[2] * sy);
        let rx = f64::from(pose.right_axis[0] * hw);
        let ry = f64::from(pose.right_axis[1] * hw);
        let rz = f64::from(pose.right_axis[2] * hw);
        let ux = f64::from(pose.up_axis[0] * hh);
        let uy = f64::from(pose.up_axis[1] * hh);
        let uz = f64::from(pose.up_axis[2] * hh);
        let corners = [
            [cx - rx + ux, cy - ry + uy, cz - rz + uz],
            [cx - rx - ux, cy - ry - uy, cz - rz - uz],
            [cx + rx - ux, cy + ry - uy, cz + rz - uz],
            [cx + rx + ux, cy + ry + uy, cz + rz + uz],
        ];
        out.push(WorldQuad::new(
            corners,
            (a8 << 24) | cell.rgb,
            WorldDepth::Tested,
        ));
    }
}

fn push_billboard(
    out: &mut Vec<WorldQuad>,
    center: [f64; 3],
    right: [f32; 3],
    up: [f32; 3],
    half_w: f32,
    half_h: f32,
    argb: u32,
) {
    let rx = f64::from(right[0] * half_w);
    let ry = f64::from(right[1] * half_w);
    let rz = f64::from(right[2] * half_w);
    let ux = f64::from(up[0] * half_h);
    let uy = f64::from(up[1] * half_h);
    let uz = f64::from(up[2] * half_h);
    let corners = [
        [
            center[0] - rx + ux,
            center[1] - ry + uy,
            center[2] - rz + uz,
        ],
        [
            center[0] - rx - ux,
            center[1] - ry - uy,
            center[2] - rz - uz,
        ],
        [
            center[0] + rx - ux,
            center[1] + ry - uy,
            center[2] + rz - uz,
        ],
        [
            center[0] + rx + ux,
            center[1] + ry + uy,
            center[2] + rz + uz,
        ],
    ];
    out.push(WorldQuad::new(corners, argb, WorldDepth::Tested));
}

fn camera_billboard_axes(yaw_deg: f32, pitch_deg: f32) -> ([f32; 3], [f32; 3]) {
    let yaw = yaw_deg.to_radians();
    let pitch = pitch_deg.to_radians();
    let right = [-yaw.cos(), 0.0, -yaw.sin()];
    let up = [
        -yaw.sin() * pitch.sin(),
        pitch.cos(),
        yaw.cos() * pitch.sin(),
    ];
    (right, up)
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize_or(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 1e-4 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        fallback
    }
}
