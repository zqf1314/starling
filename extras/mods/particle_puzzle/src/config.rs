//! Per-projector persistent configuration and puzzle image folder discovery.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Special sentinel image name meaning "use the built-in starry crowned fox illustration".
pub const BUILTIN_IMAGE: &str = "";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FacingMode {
    #[default]
    AutoPlayer,
    North,
    South,
    East,
    West,
}

impl FacingMode {
    pub fn next(self) -> Self {
        match self {
            Self::AutoPlayer => Self::North,
            Self::North => Self::East,
            Self::East => Self::South,
            Self::South => Self::West,
            Self::West => Self::AutoPlayer,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::AutoPlayer => "面向玩家",
            Self::North => "朝北 (-Z)",
            Self::South => "朝南 (+Z)",
            Self::East => "朝东 (+X)",
            Self::West => "朝西 (-X)",
        }
    }

    /// Returns horizontal `(right_x, right_z, forward_x, forward_z)` unit vectors in world space.
    /// `forward` points from the projector toward where the sky canvas is placed; the canvas
    /// faces back toward the projector/player.
    pub fn basis(self, fallback_yaw_deg: f32) -> ([f32; 2], [f32; 2]) {
        let yaw_rad = match self {
            Self::AutoPlayer => fallback_yaw_deg.to_radians(),
            Self::South => 0.0_f32,
            Self::West => 90.0_f32.to_radians(),
            Self::North => 180.0_f32.to_radians(),
            Self::East => 270.0_f32.to_radians(),
        };
        // Minecraft yaw: 0 = +Z (South), 90 = -X (West), 180 = -Z (North), 270 = +X (East).
        let fwd_x = -yaw_rad.sin();
        let fwd_z = yaw_rad.cos();
        // Right vector when looking along `fwd` (so image is left-to-right for the viewer).
        let right_x = -fwd_z;
        let right_z = fwd_x;
        ([right_x, right_z], [fwd_x, fwd_z])
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DurationPreset {
    Fast,
    #[default]
    Standard,
    Cinematic,
}

impl DurationPreset {
    pub fn next(self) -> Self {
        match self {
            Self::Fast => Self::Standard,
            Self::Standard => Self::Cinematic,
            Self::Cinematic => Self::Fast,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Fast => "紧凑 (12秒)",
            Self::Standard => "标准 (20秒)",
            Self::Cinematic => "电影 (30秒)",
        }
    }

    /// Total seconds from start until the last piece snaps into place.
    pub fn assembly_seconds(self) -> f32 {
        match self {
            Self::Fast => 12.0,
            Self::Standard => 20.0,
            Self::Cinematic => 30.0,
        }
    }
}

/// Grid division presets `(cols, rows)`.
pub const GRID_PRESETS: &[(u8, u8)] = &[
    (2, 2),
    (3, 2),
    (3, 3),
    (4, 3),
    (4, 4),
    (5, 3),
    (5, 4),
    (6, 4),
];

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectorConfig {
    /// File name inside `puzzles/` folder, or empty string for the built-in starry art.
    pub image_name: String,
    pub cols: u8,
    pub rows: u8,
    /// Width of the assembled sky image in blocks.
    pub width_blocks: f32,
    /// Center elevation above the projector block in blocks.
    pub height_offset: f32,
    /// Horizontal distance in front of the projector block in blocks.
    pub forward_offset: f32,
    pub facing: FacingMode,
    pub duration: DurationPreset,
    /// Launch golden fireworks & floating warm lanterns in the night sky.
    pub fireworks: bool,
    /// Automatically dissolve into stardust after holding the completed picture.
    pub auto_dissolve: bool,
    /// Add luminous highlights along each jigsaw piece contour.
    pub glow_border: bool,
}

impl Default for ProjectorConfig {
    fn default() -> Self {
        Self {
            image_name: String::new(),
            cols: 4,
            rows: 3,
            width_blocks: 18.0,
            height_offset: 18.0,
            forward_offset: 14.0,
            facing: FacingMode::AutoPlayer,
            duration: DurationPreset::Standard,
            fireworks: true,
            auto_dissolve: false,
            glow_border: true,
        }
    }
}

impl ProjectorConfig {
    pub fn cycle_grid(&mut self) {
        let cur = (self.cols, self.rows);
        let idx = GRID_PRESETS
            .iter()
            .position(|&p| p == cur)
            .map_or(0, |i| (i + 1) % GRID_PRESETS.len());
        let (c, r) = GRID_PRESETS[idx];
        self.cols = c;
        self.rows = r;
    }

    pub fn grid_label(&self) -> String {
        format!(
            "{}×{} ({}块)",
            self.cols,
            self.rows,
            u16::from(self.cols) * u16::from(self.rows)
        )
    }

    pub fn adjust_width(&mut self, delta: f32) {
        self.width_blocks = (self.width_blocks + delta).clamp(6.0, 48.0);
    }

    pub fn adjust_height(&mut self, delta: f32) {
        self.height_offset = (self.height_offset + delta).clamp(4.0, 60.0);
    }

    pub fn adjust_distance(&mut self, delta: f32) {
        self.forward_offset = (self.forward_offset + delta).clamp(0.0, 40.0);
    }
}

/// Discovered image entry selectable in the projector UI.
#[derive(Clone, Debug)]
pub struct ImageEntry {
    /// Stored into `ProjectorConfig::image_name` (empty = built-in).
    pub key: String,
    /// Human-readable display label.
    pub display: String,
    /// Full path on disk (`None` for the built-in illustration).
    pub path: Option<PathBuf>,
}

/// Canonical key for a block position inside a dimension.
pub fn projector_key(dimension: &str, pos: [i32; 3]) -> String {
    format!("{dimension}@{},{},{}", pos[0], pos[1], pos[2])
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ProjectorStore {
    pub entries: BTreeMap<String, ProjectorConfig>,
}

impl ProjectorStore {
    fn store_file(config_dir: &Path) -> PathBuf {
        config_dir.join("particle_puzzle").join("projectors.json")
    }

    pub fn load(config_dir: &Path) -> Self {
        let path = Self::store_file(config_dir);
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self, config_dir: &Path) {
        let path = Self::store_file(config_dir);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(&path, json);
        }
    }

    pub fn get(&self, dimension: &str, pos: [i32; 3]) -> ProjectorConfig {
        self.entries
            .get(&projector_key(dimension, pos))
            .cloned()
            .unwrap_or_default()
    }

    pub fn set(&mut self, dimension: &str, pos: [i32; 3], cfg: ProjectorConfig, config_dir: &Path) {
        self.entries.insert(projector_key(dimension, pos), cfg);
        self.save(config_dir);
    }
}

/// Candidate folders searched for player puzzle images (`Starling/puzzles`, etc.).
pub fn puzzle_directories(config_dir: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    // Primary: `<game_dir>/puzzles` (on Android this is `Starling/puzzles`!)
    if let Some(game_dir) = config_dir.parent() {
        dirs.push(game_dir.join("puzzles"));
    }
    // Secondary: `<config_dir>/particle_puzzle/puzzles`
    dirs.push(config_dir.join("particle_puzzle").join("puzzles"));
    // Android shared storage fallback if game is still in app-private files
    #[cfg(target_os = "android")]
    {
        for shared in [
            "/sdcard/Starling/puzzles",
            "/storage/emulated/0/Starling/puzzles",
        ] {
            let p = PathBuf::from(shared);
            if !dirs.contains(&p) {
                dirs.push(p);
            }
        }
    }
    dirs
}

/// Ensure the primary puzzles directory exists and return a friendly display path.
pub fn primary_puzzle_dir_hint(config_dir: &Path) -> String {
    let dirs = puzzle_directories(config_dir);
    if let Some(first) = dirs.first() {
        let _ = std::fs::create_dir_all(first);
        // Shorten long Android paths for compact UI display.
        let s = first.to_string_lossy();
        if let Some(idx) = s.find("Starling/") {
            return s[idx..].to_owned();
        }
        return s.into_owned();
    }
    "Starling/puzzles".to_owned()
}

fn is_supported_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp"
            )
        })
}

/// Scan all puzzle directories and return available images (always starting with the built-in art).
pub fn scan_images(config_dir: &Path) -> Vec<ImageEntry> {
    let mut out = vec![ImageEntry {
        key: BUILTIN_IMAGE.to_owned(),
        display: "内置示例：星空皇冠狐".to_owned(),
        path: None,
    }];
    let mut seen = std::collections::BTreeSet::new();
    let dirs = puzzle_directories(config_dir);
    if let Some(first) = dirs.first() {
        let _ = std::fs::create_dir_all(first);
    }
    for dir in dirs {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = read
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && is_supported_image(p))
            .collect();
        files.sort();
        for file in files {
            let Some(name) = file.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if seen.insert(name.to_owned()) {
                out.push(ImageEntry {
                    key: name.to_owned(),
                    display: name.to_owned(),
                    path: Some(file),
                });
            }
        }
    }
    out
}

/// Resolve an `image_name` to a disk path if it exists.
pub fn resolve_image_path(config_dir: &Path, image_name: &str) -> Option<PathBuf> {
    if image_name.is_empty() {
        return None;
    }
    for dir in puzzle_directories(config_dir) {
        let candidate = dir.join(image_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}
