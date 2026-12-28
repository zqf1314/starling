//! Native Chinese settings screen for the Particle Puzzle Projector block (`mod_api::client::widgets`).

use crate::config::{ImageEntry, ProjectorConfig};
use crate::{MOD_ID, SHARED};
use mod_api::client::widgets::Button;
use mod_api::{
    ClientHost, ScreenInitPostEvent, ScreenRenderPostEvent, Text, TextAlign, TextLayoutSpec,
};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default)]
pub struct EditingSession {
    pub dimension: String,
    pub pos: [i32; 3],
    pub config: ProjectorConfig,
    pub images: Vec<ImageEntry>,
    pub folder_hint: String,
    pub status_line: String,
}

impl EditingSession {
    pub fn current_image_index(&self) -> usize {
        self.images
            .iter()
            .position(|img| img.key == self.config.image_name)
            .unwrap_or(0)
    }

    pub fn current_image_label(&self) -> String {
        self.images
            .get(self.current_image_index())
            .map(|e| e.display.clone())
            .unwrap_or_else(|| "内置示例：星空皇冠狐".to_owned())
    }

    pub fn step_image(&mut self, delta: isize) {
        if self.images.is_empty() {
            return;
        }
        let len = self.images.len() as isize;
        let cur = self.current_image_index() as isize;
        let next = (cur + delta).rem_euclid(len) as usize;
        self.config.image_name = self.images[next].key.clone();
    }
}

/// Mount all touch-friendly projector configuration widgets when our ModScreen initializes.
pub fn init_screen(host: &dyn ClientHost, event: &mut ScreenInitPostEvent<'_>) {
    if host.mod_screen() != Some(MOD_ID) {
        return;
    }

    let [sw, sh] = [event.screen.rect[2], event.screen.rect[3]];
    let panel_w = (sw - 24.0).clamp(260.0, 344.0);
    let x0 = ((sw - panel_w) * 0.5).floor();
    let y0 = ((sh - 216.0) * 0.5).max(16.0).floor();
    let half_w = ((panel_w - 6.0) * 0.5).floor();
    let row_h = 20.0;
    let gap = 24.0;

    let snap = SHARED.lock().map(|s| s.editing.clone()).unwrap_or_default();
    let cfg = snap.config.clone();

    // Shared handle to refresh image label button from prev/next/reload buttons is not needed:
    // tapping prev/next updates `SHARED.editing` and re-opens the screen to refresh all labels cleanly.
    let reopen = |host: &mut dyn ClientHost| {
        host.mod_screen_open(MOD_ID);
    };

    // Row 1: Image selector [◀] [Image Name] [▶] [刷新]
    let y1 = y0 + 30.0;
    let arrow_w = 24.0;
    let refresh_w = 42.0;
    let img_w = (panel_w - arrow_w * 2.0 - refresh_w - 12.0).max(90.0);

    event.widgets.add_button(Button::new(
        [x0, y1, arrow_w, row_h],
        Text::literal("◀"),
        move |_state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.editing.step_image(-1);
                sh.save_editing(host.config_dir());
            }
            reopen(host);
        },
    ));

    event.widgets.add_button(Button::new(
        [x0 + arrow_w + 4.0, y1, img_w, row_h],
        Text::literal(format!("图片：{}", snap.current_image_label())),
        move |_state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.editing.step_image(1);
                sh.save_editing(host.config_dir());
            }
            reopen(host);
        },
    ));

    event.widgets.add_button(Button::new(
        [x0 + arrow_w + img_w + 8.0, y1, arrow_w, row_h],
        Text::literal("▶"),
        move |_state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.editing.step_image(1);
                sh.save_editing(host.config_dir());
            }
            reopen(host);
        },
    ));

    event.widgets.add_button(Button::new(
        [x0 + arrow_w * 2.0 + img_w + 12.0, y1, refresh_w, row_h],
        Text::literal("刷新"),
        move |_state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                let dir = host.config_dir().to_path_buf();
                sh.editing.images = crate::config::scan_images(&dir);
                sh.editing.folder_hint = crate::config::primary_puzzle_dir_hint(&dir);
                let found = sh.editing.images.len().saturating_sub(1);
                sh.editing.status_line = format!("已扫描到 {found} 张自定义图片");
            }
            reopen(host);
        },
    ));

    // Row 2: Grid division & Width
    let y2 = y1 + gap;
    event.widgets.add_button(Button::new(
        [x0, y2, half_w, row_h],
        Text::literal(format!("切分网格：{}", cfg.grid_label())),
        move |state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.editing.config.cycle_grid();
                let label = sh.editing.config.grid_label();
                sh.save_editing(host.config_dir());
                state.message = Text::literal(format!("切分网格：{label}"));
            }
        },
    ));

    let stepper_btn = 24.0;
    let val_w = (half_w - stepper_btn * 2.0 - 4.0).max(52.0);
    let rx = x0 + half_w + 6.0;
    let width_val = Arc::new(Mutex::new(cfg.width_blocks));
    event.widgets.add_button(Button::new(
        [rx, y2, stepper_btn, row_h],
        Text::literal("-"),
        {
            let width_val = Arc::clone(&width_val);
            move |_state, host| {
                if let Ok(mut sh) = SHARED.lock() {
                    sh.editing.config.adjust_width(-2.0);
                    if let Ok(mut v) = width_val.lock() {
                        *v = sh.editing.config.width_blocks;
                    }
                    sh.save_editing(host.config_dir());
                }
                reopen(host);
            }
        },
    ));
    event.widgets.add_button(Button::new(
        [rx + stepper_btn + 2.0, y2, val_w, row_h],
        Text::literal(format!("宽度：{:.0}格", cfg.width_blocks)),
        move |state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.editing.config.width_blocks = 18.0;
                sh.save_editing(host.config_dir());
                state.message = Text::literal("宽度：18格");
            }
        },
    ));
    event.widgets.add_button(Button::new(
        [rx + stepper_btn + val_w + 4.0, y2, stepper_btn, row_h],
        Text::literal("+"),
        move |_state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.editing.config.adjust_width(2.0);
                sh.save_editing(host.config_dir());
            }
            reopen(host);
        },
    ));

    // Row 3: Height offset & Forward distance
    let y3 = y2 + gap;
    event.widgets.add_button(Button::new(
        [x0, y3, stepper_btn, row_h],
        Text::literal("-"),
        move |_state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.editing.config.adjust_height(-2.0);
                sh.save_editing(host.config_dir());
            }
            reopen(host);
        },
    ));
    event.widgets.add_button(Button::new(
        [x0 + stepper_btn + 2.0, y3, val_w, row_h],
        Text::literal(format!("升空：{:.0}格", cfg.height_offset)),
        move |state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.editing.config.height_offset = 18.0;
                sh.save_editing(host.config_dir());
                state.message = Text::literal("升空：18格");
            }
        },
    ));
    event.widgets.add_button(Button::new(
        [x0 + stepper_btn + val_w + 4.0, y3, stepper_btn, row_h],
        Text::literal("+"),
        move |_state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.editing.config.adjust_height(2.0);
                sh.save_editing(host.config_dir());
            }
            reopen(host);
        },
    ));

    event.widgets.add_button(Button::new(
        [rx, y3, stepper_btn, row_h],
        Text::literal("-"),
        move |_state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.editing.config.adjust_distance(-2.0);
                sh.save_editing(host.config_dir());
            }
            reopen(host);
        },
    ));
    event.widgets.add_button(Button::new(
        [rx + stepper_btn + 2.0, y3, val_w, row_h],
        Text::literal(format!("距离：{:.0}格", cfg.forward_offset)),
        move |state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.editing.config.forward_offset = 14.0;
                sh.save_editing(host.config_dir());
                state.message = Text::literal("距离：14格");
            }
        },
    ));
    event.widgets.add_button(Button::new(
        [rx + stepper_btn + val_w + 4.0, y3, stepper_btn, row_h],
        Text::literal("+"),
        move |_state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.editing.config.adjust_distance(2.0);
                sh.save_editing(host.config_dir());
            }
            reopen(host);
        },
    ));

    // Row 4: Facing direction & Duration preset
    let y4 = y3 + gap;
    event.widgets.add_button(Button::new(
        [x0, y4, half_w, row_h],
        Text::literal(format!("朝向：{}", cfg.facing.label())),
        move |state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.editing.config.facing = sh.editing.config.facing.next();
                let lbl = sh.editing.config.facing.label();
                sh.save_editing(host.config_dir());
                state.message = Text::literal(format!("朝向：{lbl}"));
            }
        },
    ));
    event.widgets.add_button(Button::new(
        [rx, y4, half_w, row_h],
        Text::literal(format!("节奏：{}", cfg.duration.label())),
        move |state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.editing.config.duration = sh.editing.config.duration.next();
                let lbl = sh.editing.config.duration.label();
                sh.save_editing(host.config_dir());
                state.message = Text::literal(format!("节奏：{lbl}"));
            }
        },
    ));

    // Row 5: Fireworks & Lanterns toggle + Auto-dissolve toggle
    let y5 = y4 + gap;
    event.widgets.add_button(Button::new(
        [x0, y5, half_w, row_h],
        Text::literal(format!(
            "烟花与孔明灯：{}",
            if cfg.fireworks { "开启" } else { "关闭" }
        )),
        move |state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.editing.config.fireworks = !sh.editing.config.fireworks;
                let on = sh.editing.config.fireworks;
                sh.save_editing(host.config_dir());
                state.message = Text::literal(format!(
                    "烟花与孔明灯：{}",
                    if on { "开启" } else { "关闭" }
                ));
            }
        },
    ));
    event.widgets.add_button(Button::new(
        [rx, y5, half_w, row_h],
        Text::literal(format!(
            "拼完状态：{}",
            if cfg.auto_dissolve {
                "自动消散"
            } else {
                "停留展示"
            }
        )),
        move |state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.editing.config.auto_dissolve = !sh.editing.config.auto_dissolve;
                let on = sh.editing.config.auto_dissolve;
                sh.save_editing(host.config_dir());
                state.message = Text::literal(format!(
                    "拼完状态：{}",
                    if on { "自动消散" } else { "停留展示" }
                ));
            }
        },
    ));

    // Row 6: Primary action bar [▶ 触发演出] [✦ 消散] [■ 停止] [完成]
    let y6 = y5 + gap + 4.0;
    let trigger_w = (panel_w * 0.38).floor();
    let act_w = ((panel_w - trigger_w - 12.0) / 3.0).floor();

    event.widgets.add_button(Button::new(
        [x0, y6, trigger_w, row_h],
        Text::literal("▶ 触发拼图演出"),
        move |_state, host| {
            let result = if let Ok(mut sh) = SHARED.lock() {
                let dir = host.config_dir().to_path_buf();
                sh.save_editing(&dir);
                let dim = sh.editing.dimension.clone();
                let pos = sh.editing.pos;
                let cfg = sh.editing.config.clone();
                sh.trigger_show(host, &dim, pos, &cfg)
            } else {
                Err("内部状态锁定失败".to_owned())
            };
            match result {
                Ok(msg) => {
                    let _ = host.chat_line(Text::literal(msg));
                    host.close_screen();
                }
                Err(err) => {
                    let _ = host.chat_line(Text::literal(format!("§c[粒子拼图] {err}")));
                }
            }
        },
    ));

    event.widgets.add_button(Button::new(
        [x0 + trigger_w + 4.0, y6, act_w, row_h],
        Text::literal("✦ 消散"),
        move |_state, host| {
            if let Ok(mut sh) = SHARED.lock()
                && let Some(show) = &mut sh.active_show
            {
                show.begin_dissolve();
            }
            host.close_screen();
        },
    ));

    event.widgets.add_button(Button::new(
        [x0 + trigger_w + act_w + 8.0, y6, act_w, row_h],
        Text::literal("■ 停止"),
        move |_state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.active_show = None;
            }
            host.close_screen();
        },
    ));

    event.widgets.add_button(Button::new(
        [x0 + trigger_w + act_w * 2.0 + 12.0, y6, act_w, row_h],
        Text::literal("保存关闭"),
        move |_state, host| {
            if let Ok(mut sh) = SHARED.lock() {
                sh.save_editing(host.config_dir());
            }
            host.close_screen();
        },
    ));
}

/// Draw the backdrop plate, title and folder/redstone tips behind the mounted widgets.
pub fn render_screen(host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
    if host.mod_screen() != Some(MOD_ID) {
        return;
    }
    let [sw, sh] = event.draw.size();
    let panel_w = (sw - 24.0).clamp(260.0, 344.0);
    let panel_h = 202.0;
    let x0 = ((sw - panel_w) * 0.5).floor();
    let y0 = ((sh - 216.0) * 0.5).max(16.0).floor();

    // Translucent dark cosmic glass backdrop with glowing violet border.
    event.draw.fill(
        [x0 - 10.0, y0 - 8.0, panel_w + 20.0, panel_h + 24.0],
        0xCC12_1022,
    );
    event
        .draw
        .fill([x0 - 10.0, y0 - 8.0, panel_w + 20.0, 2.0], 0xFF9A_7BFF);

    let (title, subtitle, footer) = if let Ok(sh) = SHARED.lock() {
        let [bx, by, bz] = sh.editing.pos;
        let title = format!("粒子拼图投影仪  ({bx}, {by}, {bz})");
        let sub = if sh.editing.status_line.is_empty() {
            format!(
                "自定义图片目录：{}（支持 PNG/JPG/WebP）",
                sh.editing.folder_hint
            )
        } else {
            sh.editing.status_line.clone()
        };
        let footer = "提示：潜行右键可在方块表面贴按钮，按下或接入红石即可自动触发演出".to_owned();
        (title, sub, footer)
    } else {
        ("粒子拼图投影仪".to_owned(), String::new(), String::new())
    };

    let _ = event.draw.draw_gui(&mut |canvas| {
        canvas.text_with_word_wrap(
            &Text::literal(&title),
            [x0 + panel_w * 0.5, y0 + 2.0],
            TextLayoutSpec {
                max_width: panel_w,
                align: TextAlign::Centre,
                scale: 1.0,
            },
            0xFFFF_E48A,
            true,
        )?;
        canvas.text_with_word_wrap(
            &Text::literal(&subtitle),
            [x0 + panel_w * 0.5, y0 + 15.0],
            TextLayoutSpec {
                max_width: panel_w,
                align: TextAlign::Centre,
                scale: 0.78,
            },
            0xFFB8_C4FF,
            false,
        )?;
        canvas.text_with_word_wrap(
            &Text::literal(&footer),
            [x0 + panel_w * 0.5, y0 + panel_h + 2.0],
            TextLayoutSpec {
                max_width: panel_w + 8.0,
                align: TextAlign::Centre,
                scale: 0.74,
            },
            0xFF9E_A8C8,
            false,
        )?;
        Ok(())
    });
}
