//! Particle Puzzle Projector (`particle_puzzle`) — built-in toggleable mod for Starling/Sunrise.
//!
//! Adds the `particle_puzzle:puzzle_projector` block:
//! - Right-click the block to open its Chinese settings screen (pick any photo from `Starling/puzzles/`,
//!   configure jigsaw grid, sky width/height/distance, facing, duration, fireworks & lanterns, or
//!   press the built-in Trigger button).
//! - Sneak-right-click to attach a vanilla Button / Lever or wire redstone to the block; powering it
//!   triggers the configured 3-stage cinematic sky jigsaw particle show automatically!
//! - Also provides `/puzzle` client helper commands (`/puzzle play`, `/puzzle list`, `/puzzle dissolve`,
//!   `/puzzle stop`).

pub mod animation;
pub mod config;
pub mod jigsaw;
pub mod renderer;
pub mod ui;

use animation::ActiveShow;
use config::{ProjectorConfig, ProjectorStore, projector_key};
use mod_api::{
    BlockPart, ClientHost, ClientReloadHost, ClientResourcesReloadedEvent, ClientSetupContext,
    ClientSetupEvent, Command, CommandArgumentValue, Hooks, HostSide, InteractionResult,
    LevelWriteHost, NeighborChangedEvent, RegisterClientCommandsEvent,
    RegisterRenderPipelinesEvent, Registrar, RegistrationContext, RenderFramePreEvent,
    ScreenInitPostEvent, ScreenRenderPostEvent, SubmitCustomGeometryEvent, Text,
    UseWithoutItemEvent,
};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

/// Built-in mod identifier (matches `id` in `sunrise-mod.toml`).
pub const MOD_ID: &str = "particle_puzzle";
/// Block identifier declared in `data/particle_puzzle/sunrise/block/puzzle_projector.json`.
pub const PROJECTOR_BLOCK_ID: &str = "particle_puzzle:puzzle_projector";
/// Embedded manifest for built-in mod registration.
pub const MANIFEST_TOML: &str = include_str!("../sunrise-mod.toml");

#[derive(Clone, Debug)]
struct RedstoneTrigger {
    dimension: String,
    pos: [i32; 3],
}

pub(crate) struct SharedState {
    pub config_dir: Option<PathBuf>,
    pub store: ProjectorStore,
    pub editing: ui::EditingSession,
    pub active_show: Option<ActiveShow>,
    pub render: renderer::RenderState,
    /// Last observed camera yaw & dimension (used when `FacingMode::AutoPlayer` triggers via redstone).
    pub last_camera_yaw: f32,
    pub last_camera_pos: [f64; 3],
    pub last_dimension: String,
    /// Per-projector previous redstone powered state to detect rising edges (`false -> true`).
    redstone_powered: HashMap<String, bool>,
    /// Queue of redstone triggers fired on the server thread, drained on the client frame.
    pending_triggers: VecDeque<RedstoneTrigger>,
    texture_revision: u64,
}

impl Default for SharedState {
    fn default() -> Self {
        Self {
            config_dir: None,
            store: ProjectorStore::default(),
            editing: ui::EditingSession::default(),
            active_show: None,
            render: renderer::RenderState::default(),
            last_camera_yaw: 0.0,
            last_camera_pos: [0.0, 64.0, 0.0],
            last_dimension: "minecraft:overworld".to_owned(),
            redstone_powered: HashMap::new(),
            pending_triggers: VecDeque::new(),
            texture_revision: 0,
        }
    }
}

impl SharedState {
    fn ensure_store_loaded(&mut self, config_dir: &Path) {
        if self.config_dir.is_none() {
            self.store = ProjectorStore::load(config_dir);
            self.config_dir = Some(config_dir.to_path_buf());
        }
    }

    pub fn save_editing(&mut self, config_dir: &Path) {
        self.ensure_store_loaded(config_dir);
        let dim = self.editing.dimension.clone();
        let pos = self.editing.pos;
        let cfg = self.editing.config.clone();
        self.store.set(&dim, pos, cfg, config_dir);
    }

    pub fn open_editor_for(&mut self, host: &mut dyn ClientHost, dimension: &str, pos: [i32; 3]) {
        let dir = host.config_dir().to_path_buf();
        self.ensure_store_loaded(&dir);
        let cfg = self.store.get(dimension, pos);
        let images = config::scan_images(&dir);
        let folder_hint = config::primary_puzzle_dir_hint(&dir);
        self.editing = ui::EditingSession {
            dimension: dimension.to_owned(),
            pos,
            config: cfg,
            images,
            folder_hint,
            status_line: String::new(),
        };
        host.mod_screen_open(MOD_ID);
    }

    pub fn trigger_show(
        &mut self,
        host: &mut dyn ClientHost,
        dimension: &str,
        pos: [i32; 3],
        cfg: &ProjectorConfig,
    ) -> Result<String, String> {
        let dir = host.config_dir().to_path_buf();
        self.ensure_store_loaded(&dir);
        let resolved = config::resolve_image_path(&dir, &cfg.image_name);
        if !cfg.image_name.is_empty() && resolved.is_none() {
            return Err(format!(
                "找不到图片 {}，请确认它放在 {} 目录中",
                cfg.image_name,
                config::primary_puzzle_dir_hint(&dir)
            ));
        }
        let (src_w, src_h, src_rgba) = jigsaw::load_source_rgba(resolved.as_deref())?;
        let baked =
            jigsaw::bake_puzzle(src_w, src_h, &src_rgba, cfg.cols, cfg.rows, cfg.glow_border);
        self.texture_revision = self.texture_revision.wrapping_add(1).max(1);
        let show = ActiveShow::start(
            dimension.to_owned(),
            pos,
            cfg,
            self.last_camera_yaw,
            baked,
            self.texture_revision,
        );
        self.render.ensure_atlas_uploaded(host, &show);
        self.active_show = Some(show);
        let title = if cfg.image_name.is_empty() {
            "内置示例：星空皇冠狐"
        } else {
            cfg.image_name.as_str()
        };
        Ok(format!(
            "§e[粒子拼图]§r 已触发「{title}」（{}×{} 块，仰望夜空欣赏演出！）",
            cfg.cols, cfg.rows
        ))
    }
}

pub(crate) static SHARED: LazyLock<Mutex<SharedState>> =
    LazyLock::new(|| Mutex::new(SharedState::default()));

struct ProjectorBlockPart;

#[mod_api::sunrise_part]
impl BlockPart for ProjectorBlockPart {
    fn use_without_item(
        &self,
        host: HostSide<'_>,
        event: &mut UseWithoutItemEvent<'_>,
    ) -> Option<InteractionResult> {
        // Right-clicking the projector block (without sneaking to attach a button/lever)
        // opens the projector's configuration screen on the client.
        if let HostSide::Client(client) = host {
            let dim = event.click.dimension.key().id().to_owned();
            let pos = event.click.pos;
            if let Ok(mut sh) = SHARED.lock() {
                sh.open_editor_for(client, &dim, pos);
            }
            return Some(InteractionResult::Success);
        }
        Some(InteractionResult::Success)
    }

    fn neighbor_changed(&self, level: &mut dyn LevelWriteHost, event: &mut NeighborChangedEvent) {
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        let powered = level.has_neighbor_signal(pos).unwrap_or(false);
        let dim = event.dimension.key().id().to_owned();
        let key = projector_key(&dim, pos);
        if let Ok(mut sh) = SHARED.lock() {
            let was_powered = sh.redstone_powered.insert(key, powered).unwrap_or(false);
            if powered && !was_powered {
                sh.pending_triggers.push_back(RedstoneTrigger {
                    dimension: dim,
                    pos,
                });
            }
        }
    }
}

#[derive(Default)]
pub struct ParticlePuzzleMod;

/// Entry point discovered by `sunrise-official/build.rs` and `sunrise-android`.
pub fn mod_hooks() -> Box<dyn Hooks> {
    Box::new(ParticlePuzzleMod)
}

#[mod_api::sunrise_mod]
impl Hooks for ParticlePuzzleMod {
    fn register(&self, registrar: &mut dyn Registrar, _context: &RegistrationContext) {
        let projector = registrar.block_key(PROJECTOR_BLOCK_ID);
        registrar.block_part(projector, ProjectorBlockPart);
    }

    fn register_render_pipelines(
        &self,
        _context: &RegistrationContext,
        event: &mut RegisterRenderPipelinesEvent<'_>,
    ) {
        renderer::register_pipelines(event);
    }

    fn client_setup(&self, host: &mut dyn ClientSetupContext, _event: &mut ClientSetupEvent) {
        if let Ok(mut sh) = SHARED.lock() {
            let dir = host.config_dir().to_path_buf();
            sh.ensure_store_loaded(&dir);
            let _ = config::primary_puzzle_dir_hint(&dir);
            sh.render.refresh_pipeline(host.render_assets());
        }
    }

    fn client_resources_reloaded(
        &self,
        host: &dyn ClientReloadHost,
        _event: &mut ClientResourcesReloadedEvent,
    ) {
        if let Ok(mut sh) = SHARED.lock() {
            sh.render.refresh_pipeline(host.render_assets());
            // Force dynamic texture re-upload on next frame after resource reload.
            if sh.active_show.is_some() {
                let next_rev = sh.texture_revision.wrapping_add(1).max(1);
                sh.texture_revision = next_rev;
                if let Some(show) = &mut sh.active_show {
                    show.texture_revision = next_rev;
                }
            }
        }
    }

    fn register_client_commands(
        &self,
        _host: &mut dyn ClientHost,
        event: &mut RegisterClientCommandsEvent<'_>,
    ) {
        let help = "§e[粒子拼图]§r 用法：/puzzle play [图片名] | /puzzle list | /puzzle dissolve | /puzzle stop | /puzzle open";
        event
            .commands
            .push(Command::new("puzzle").executes_client(move |host, _| {
                let _ = host.chat_line(Text::literal(help));
                Some(1)
            }));
        event
            .commands
            .push(
                Command::new("puzzle <args:text>").executes_client(move |host, inv| {
                    let raw = match inv.argument("args") {
                        Some(CommandArgumentValue::String(s)) => s.as_str(),
                        _ => "",
                    };
                    let words: Vec<&str> = raw.split_whitespace().collect();
                    let reply = run_command(host, &words);
                    let _ = host.chat_line(Text::literal(reply));
                    Some(1)
                }),
            );
    }

    fn render_frame_pre(&self, host: &mut dyn ClientHost, event: &mut RenderFramePreEvent) {
        let Ok(mut sh) = SHARED.lock() else {
            return;
        };
        let dir = host.config_dir().to_path_buf();
        sh.ensure_store_loaded(&dir);

        // Drain any redstone rising-edge trigger queued from the server thread.
        while let Some(trig) = sh.pending_triggers.pop_front() {
            let cfg = sh.store.get(&trig.dimension, trig.pos);
            match sh.trigger_show(host, &trig.dimension, trig.pos, &cfg) {
                Ok(msg) => {
                    let _ = host.chat_line(Text::literal(msg));
                }
                Err(err) => {
                    let _ = host.chat_line(Text::literal(format!("§c[粒子拼图] {err}")));
                }
            }
        }

        // Advance active sky puzzle show & make sure its dynamic texture is uploaded.
        if let Some(show) = &mut sh.active_show {
            let alive = show.tick(event.elapsed.as_secs_f32());
            if !alive {
                sh.active_show = None;
            }
        }
        if let Some(show) = sh.active_show.as_ref() {
            // Re-upload if a resource reload bumped revision while playing.
            let rev = show.texture_revision;
            if sh.render.pipeline.is_none() {
                sh.render.refresh_pipeline(host.render_assets());
            }
            // Temporarily detach `active_show` to satisfy disjoint borrows cleanly.
            if let Some(taken) = sh.active_show.take() {
                if taken.texture_revision == rev {
                    sh.render.ensure_atlas_uploaded(host, &taken);
                }
                sh.active_show = Some(taken);
            }
        }
    }

    fn submit_custom_geometry(
        &self,
        _host: &dyn ClientHost,
        event: &mut SubmitCustomGeometryEvent<'_>,
    ) {
        let Ok(mut sh) = SHARED.lock() else {
            return;
        };
        sh.last_camera_yaw = event.view.camera.yaw;
        sh.last_camera_pos = event.view.camera.position;
        if sh.last_dimension != event.view.camera.dimension {
            sh.last_dimension = event.view.camera.dimension.clone();
        }
        if let Some(taken) = sh.active_show.take() {
            sh.render.submit(event.view, event.draw, &taken);
            sh.active_show = Some(taken);
        }
    }

    fn screen_init_post(&self, host: &dyn ClientHost, event: &mut ScreenInitPostEvent<'_>) {
        ui::init_screen(host, event);
    }

    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        ui::render_screen(host, event);
    }
}

fn run_command(host: &mut dyn ClientHost, words: &[&str]) -> String {
    let dir = host.config_dir().to_path_buf();
    match words.first().copied().unwrap_or("") {
        "list" => {
            let imgs = config::scan_images(&dir);
            let hint = config::primary_puzzle_dir_hint(&dir);
            if imgs.len() <= 1 {
                format!("§e[粒子拼图]§r 目录 {hint} 暂无自定义图片，当前可使用内置示例图。放入 PNG/JPG/WebP 后即可选用。")
            } else {
                let names: Vec<&str> = imgs.iter().skip(1).map(|i| i.display.as_str()).collect();
                format!("§e[粒子拼图]§r 目录 {hint} 中的图片（{}张）：{}", names.len(), names.join("、"))
            }
        }
        "play" => {
            let image_name = words.get(1).copied().unwrap_or("").to_owned();
            if let Ok(mut sh) = SHARED.lock() {
                sh.ensure_store_loaded(&dir);
                let dim = sh.last_dimension.clone();
                let pos = [
                    sh.last_camera_pos[0].floor() as i32,
                    sh.last_camera_pos[1].floor() as i32,
                    sh.last_camera_pos[2].floor() as i32,
                ];
                let cfg = ProjectorConfig {
                    image_name,
                    ..Default::default()
                };
                match sh.trigger_show(host, &dim, pos, &cfg) {
                    Ok(msg) => msg,
                    Err(err) => format!("§c[粒子拼图] {err}"),
                }
            } else {
                "§c[粒子拼图] 状态锁定失败".to_owned()
            }
        }
        "dissolve" => {
            if let Ok(mut sh) = SHARED.lock()
                && let Some(show) = &mut sh.active_show
            {
                show.begin_dissolve();
                return "§e[粒子拼图]§r 拼图已化作星尘消散。".to_owned();
            }
            "§7[粒子拼图] 当前没有正在播放的拼图演出。".to_owned()
        }
        "stop" => {
            if let Ok(mut sh) = SHARED.lock() {
                sh.active_show = None;
            }
            "§e[粒子拼图]§r 已停止当前演出。".to_owned()
        }
        "open" => {
            if let Ok(mut sh) = SHARED.lock() {
                let dim = sh.last_dimension.clone();
                let pos = [
                    sh.last_camera_pos[0].floor() as i32,
                    sh.last_camera_pos[1].floor() as i32,
                    sh.last_camera_pos[2].floor() as i32,
                ];
                sh.open_editor_for(host, &dim, pos);
                return "§e[粒子拼图]§r 已打开投影仪设置界面。".to_owned();
            }
            "§c[粒子拼图] 无法打开设置界面".to_owned()
        }
        _ => "§e[粒子拼图]§r 用法：/puzzle play [图片名] | /puzzle list | /puzzle dissolve | /puzzle stop | /puzzle open".to_owned(),
    }
}
