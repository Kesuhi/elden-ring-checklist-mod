//! Draws the panel: a small box with the stats, which opens into a list of regions and bosses.

use crate::app::{Action, App};
use crate::config::{BIGGEST, Config, Corner, SMALLEST};
use crate::keys::{Hotkey, Presses, game_has_focus};
use crate::pointer::{Mouse, Pointer};
use hudhook::imgui::{
    Condition, Context, FontConfig, FontGlyphRanges, FontId, FontSource, StyleColor, StyleVar, TextureId, Ui,
    WindowFlags,
};
use hudhook::{ImguiRenderLoop, RenderContext};
use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};
use tracing::error;

type Color = [f32; 4];
const TEXT: Color = [0.953, 0.933, 0.906, 0.97];
const DIM: Color = [0.953, 0.933, 0.906, 0.60];
const BACKGROUND: [f32; 3] = [0.047, 0.051, 0.063];
const ACCENT: Color = [0.937, 0.341, 0.149, 0.71];
const ACCENT_TEXT: Color = [1.0, 0.52, 0.32, 1.0];
const HOVER: Color = [0.937, 0.341, 0.149, 0.35];
const BOX: Color = [0.18, 0.18, 0.21, 0.9];
const CHECK: Color = [0.337, 0.722, 0.580, 1.0];
const NIGHT: Color = [0.72, 0.70, 0.96, 1.0];

static FONT: &[u8] = include_bytes!("../assets/OpenSans-Regular.ttf");

/// All in pixels on a 1080p screen, at scale 1.
const TEXT_SIZE: f32 = 22.0;
const SMALL_SIZE: f32 = 17.0;
const MARGIN: f32 = 8.0;
const PADDING: f32 = 7.0;
const INDENT: f32 = 21.0;
/// The collapsed box grows with its text up to here.
const BOX_TEXT_WIDTH: f32 = 235.0;
const OPEN_WIDTH: f32 = 400.0;
/// The open panel, as a part of the screen.
const OPEN_HEIGHT: f32 = 0.92;

const SCALE_STEP: f32 = 0.1;
/// How long the size has to stay the same before the text is drawn anew for it.
const SETTLE: Duration = Duration::from_millis(500);
/// hudhook starts with room for this many textures. To make more room it frees memory that the
/// graphics card may still be reading, so we never ask for more.
const MAX_TEXTURES: usize = 8;

struct Fonts {
    text: FontId,
    small: FontId,
}

// SAFETY: a FontId is only a handle. hudhook calls the render loop from one thread at a time, and
// `initialize` replaces the handles whenever the font atlas behind them is rebuilt.
unsafe impl Send for Fonts {}
unsafe impl Sync for Fonts {}

pub struct Overlay {
    app: App,
    config: Config,
    presses: Presses,
    mouse: Mouse,
    pointer: Pointer,
    fonts: Option<Fonts>,
    scale: f32,
    /// The scale the fonts were drawn for. Until the size settles they are stretched to `scale`.
    font_scale: f32,
    /// When the size last changed, if the fonts do not match it yet.
    resized: Option<Instant>,
    scale_unsaved: bool,
    /// The font textures so far, by text height in pixels.
    textures: HashMap<[u32; 2], TextureId>,
    open_stages: Vec<bool>,
    /// The boss whose region was last opened on its own.
    revealed: Option<usize>,
    scroll: Scroll,
    broken: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Scroll {
    Stay,
    ToTarget,
    ToRegion(usize),
    By(f32),
}

impl Overlay {
    pub fn new(app: App, config: Config) -> Self {
        Self {
            open_stages: vec![false; app.route.stages.len()],
            app,
            config,
            presses: Presses::default(),
            mouse: Mouse::default(),
            pointer: Pointer::default(),
            fonts: None,
            scale: 1.0,
            font_scale: 1.0,
            resized: None,
            scale_unsaved: false,
            textures: HashMap::new(),
            revealed: None,
            scroll: Scroll::Stay,
            broken: false,
        }
    }

    fn read_input(&mut self, ui: &Ui, now: Instant) {
        let k = &self.config.keys;
        let actions = [
            (k.toggle_panel, Action::ToggleHud),
            (k.toggle_list, Action::ToggleList),
            (k.next_target, Action::NextTarget),
            (k.reset_target, Action::ResetTarget),
            (k.unlock_map, Action::UnlockMap),
        ];
        let mut hotkeys: Vec<Hotkey> = actions.iter().map(|(h, _)| *h).collect();
        hotkeys.extend([k.click, k.list_up, k.list_down, k.bigger, k.smaller]);
        let focused = game_has_focus();
        let pressed = self.presses.poll(focused, &hotkeys);
        for ((_, action), _) in actions.iter().zip(&pressed).filter(|(_, p)| **p) {
            self.app.act(*action, now);
        }
        let screen = ui.io().display_size;
        let [click, up, down, bigger, smaller] = pressed[actions.len()..] else { return };
        self.pointer = self.mouse.poll(focused, click, screen);
        let page = screen[1] * 0.7;
        match (up, down) {
            (true, _) => self.scroll = Scroll::By(-page),
            (_, true) => self.scroll = Scroll::By(page),
            _ => {}
        }
        match (bigger, smaller) {
            (true, _) => self.change_scale(SCALE_STEP, now),
            (_, true) => self.change_scale(-SCALE_STEP, now),
            _ => {}
        }
    }

    fn change_scale(&mut self, by: f32, now: Instant) {
        let scale = &mut self.config.overlay.scale;
        *scale = next_scale(*scale, by);
        self.app.say(&format!("Size {:.0} %", *scale * 100.0), now);
        self.scale_unsaved = true;
    }

    fn wanted_scale(&self, ctx: &Context) -> f32 {
        let height = ctx.io().display_size[1];
        let screen = if height > 0.0 { height / 1080.0 } else { 1.0 };
        screen * self.config.overlay.scale
    }

    /// Follows a new size, from the keys or from the game's resolution.
    fn resize(&mut self, ctx: &mut Context, render_context: &mut dyn RenderContext, now: Instant) {
        let scale = self.wanted_scale(ctx);
        if scale != self.scale {
            self.scale = scale;
            self.resized = Some(now);
        }
        if self.resized.is_some_and(|t| now - t >= SETTLE) {
            self.resized = None;
            self.redraw_fonts(ctx, render_context);
            if std::mem::take(&mut self.scale_unsaved) {
                self.config.save_scale();
            }
        }
        ctx.io_mut().font_global_scale = self.scale / self.font_scale;
    }

    fn redraw_fonts(&mut self, ctx: &mut Context, render_context: &mut dyn RenderContext) {
        let atlas = ctx.fonts();
        self.textures.insert(font_heights(self.font_scale), atlas.tex_id);
        let known = self.textures.get(&font_heights(self.scale)).copied();
        if known.is_none() && self.textures.len() >= MAX_TEXTURES {
            return; // The text stays stretched until the next start of the game.
        }
        atlas.clear();
        self.fonts = Some(add_fonts(ctx, self.scale));
        self.font_scale = self.scale;
        // ImGui needs this call even if the picture is already on the graphics card.
        let image = ctx.fonts().build_rgba32_texture();
        let texture = known.map_or_else(|| render_context.load_texture(image.data, image.width, image.height), Ok);
        match texture {
            Ok(texture) => ctx.fonts().tex_id = texture,
            Err(e) => {
                error!("could not load the font, the overlay has been turned off: {e:?}");
                self.broken = true;
            }
        }
    }

    fn frame(&mut self, ui: &Ui) {
        let now = Instant::now();
        self.read_input(ui, now);
        self.app.tick(now);
        if !self.app.in_world(now) {
            return;
        }
        let message = self.app.message(now).map(str::to_owned);
        if !self.app.show_hud && message.is_none() {
            return;
        }
        let quiet = self.config.overlay.only_stats_in_boss_fights && self.app.in_boss_fight(now);
        let open = self.app.show_list && self.app.show_hud && !quiet;
        // Opens the region of the current target, once per target, so it can be closed again.
        if open && self.revealed != self.app.target {
            self.revealed = self.app.target;
            if let Some(target) = self.app.target {
                self.open_stages[self.app.route.bosses[target].stage] = true;
                self.scroll = Scroll::ToTarget;
            }
        }
        if !open {
            self.revealed = None;
        }

        let s = self.scale;
        let [r, g, b] = BACKGROUND;
        let _colors = [
            ui.push_style_color(StyleColor::Text, TEXT),
            ui.push_style_color(StyleColor::WindowBg, [r, g, b, self.config.overlay.opacity]),
            ui.push_style_color(StyleColor::Border, ACCENT),
            ui.push_style_color(StyleColor::ScrollbarBg, [r, g, b, 0.6]),
            ui.push_style_color(StyleColor::ScrollbarGrab, ACCENT),
        ];
        let _styles = [
            ui.push_style_var(StyleVar::WindowRounding(3.0 * s)),
            ui.push_style_var(StyleVar::WindowBorderSize((1.5 * s).max(1.0))),
            ui.push_style_var(StyleVar::WindowPadding([PADDING * s, PADDING * s * 0.6])),
            ui.push_style_var(StyleVar::ItemSpacing([6.0 * s, 1.5 * s])),
            ui.push_style_var(StyleVar::ScrollbarSize(6.0 * s)),
        ];
        let _font = self.fonts.as_ref().map(|f| ui.push_font(f.text));

        let [w, h] = ui.io().display_size;
        let (position, pivot) = self.anchor([w, h]);
        let size = if open { [(OPEN_WIDTH * s).min(w - 2.0 * MARGIN * s), h * OPEN_HEIGHT] } else { [0.0, 0.0] };
        let resize = if open { WindowFlags::empty() } else { WindowFlags::ALWAYS_AUTO_RESIZE };
        ui.window("##boss_route")
            .flags(passive() | WindowFlags::NO_DECORATION | resize)
            .position(position, Condition::Always)
            .position_pivot(pivot)
            .size(size, Condition::Always)
            .build(|| {
                if self.app.show_hud {
                    self.draw_stats(ui, open);
                    if !quiet && !open {
                        self.draw_target_line(ui);
                    }
                }
                if let Some(message) = &message {
                    self.small(ui, || self.wrapped(ui, ACCENT_TEXT, message, open));
                }
                if open {
                    let ([x, y], [w, h]) = (ui.window_pos(), ui.window_size());
                    if self.pointer.by_key && !self.pointer.is_over([x, y], [x + w, y + h]) {
                        self.open_next_region();
                    }
                    ui.child_window("##regions").flags(passive()).build(|| self.draw_regions(ui));
                }
            });
        self.draw_cursor(ui, open);
    }

    /// The stat lines. A click on them opens or closes the list.
    fn draw_stats(&mut self, ui: &Ui, open: bool) {
        let (dead, total) = self.app.count(|_| true);
        let [x, y] = ui.cursor_screen_pos();
        ui.text(format!("IGT: {}", play_time(self.app.stats.play_time_ms, self.config.overlay.days_in_time)));
        ui.text(format!("Bosses: {dead}/{total}"));
        ui.text(format!("Deaths: {}", self.app.stats.deaths));
        let width = if open { ui.content_region_avail()[0] } else { ui.window_size()[0] - 2.0 * PADDING * self.scale };
        if self.pointer.clicked && self.pointer.is_over([x, y], [x + width, ui.cursor_screen_pos()[1]]) {
            self.app.act(Action::ToggleList, Instant::now());
        }
    }

    fn draw_target_line(&self, ui: &Ui) {
        self.small(ui, || {
            let Some(target) = self.app.target else {
                return ui.text_colored(CHECK, "Every boss defeated");
            };
            let boss = &self.app.route.bosses[target];
            self.wrapped(ui, ACCENT_TEXT, &format!("Next: {}", boss.name), false);
            self.wrapped(ui, DIM, boss.place, false);
            self.draw_tags(ui, target);
            self.draw_marker_problem(ui, false);
        });
    }

    fn draw_marker_problem(&self, ui: &Ui, open: bool) {
        if !self.app.marker_works {
            self.wrapped(ui, ACCENT_TEXT, "Map marker not available, see boss_route.log", open);
        }
    }

    /// Closes every region but the next one. During play the game holds the mouse in the middle of
    /// the screen, so this is how the list is browsed there.
    fn open_next_region(&mut self) {
        let filled: Vec<bool> = (0..self.open_stages.len())
            .map(|stage| self.app.count(|i| self.app.route.bosses[i].stage == stage).1 > 0)
            .collect();
        if let Some(next) = next_region(&self.open_stages, &filled) {
            self.open_stages.fill(false);
            self.open_stages[next] = true;
            self.scroll = Scroll::ToRegion(next);
        }
    }

    fn draw_regions(&mut self, ui: &Ui) {
        let wheel = if self.pointer.visible { ui.io().mouse_wheel } else { 0.0 };
        let scroll = std::mem::replace(&mut self.scroll, Scroll::Stay);
        let by = if let Scroll::By(by) = scroll { by } else { -wheel * 3.0 * TEXT_SIZE * self.scale };
        if by != 0.0 {
            ui.set_scroll_y((ui.scroll_y() + by).clamp(0.0, ui.scroll_max_y()));
        }
        // Only what is inside the list can be clicked, not rows scrolled out under the stats.
        let min = ui.window_pos();
        let max = [min[0] + ui.window_size()[0], min[1] + ui.window_size()[1]];
        let in_list = self.pointer.is_over(min, max);

        for stage in 0..self.app.route.stages.len() {
            self.draw_checkpoints(ui, stage);
            let (dead, total) = self.app.count(|i| self.app.route.bosses[i].stage == stage);
            if total == 0 {
                continue;
            }
            if scroll == Scroll::ToRegion(stage) {
                ui.set_scroll_here_y_with_ratio(0.0);
            }
            let name = self.app.route.stages[stage].name;
            let color = if dead == total { CHECK } else { TEXT };
            if self.draw_region_row(ui, self.open_stages[stage], color, &format!("{name} ({dead}/{total})"), in_list) {
                self.open_stages[stage] ^= true;
            }
            if self.open_stages[stage] {
                self.draw_bosses(ui, stage, scroll == Scroll::ToTarget);
            }
        }
    }

    /// A row with an arrow. Returns whether it was clicked.
    fn draw_region_row(&self, ui: &Ui, open: bool, color: Color, label: &str, in_list: bool) -> bool {
        let s = self.scale;
        let [x, y] = ui.cursor_screen_pos();
        let max = [x + ui.content_region_avail()[0], y + ui.text_line_height()];
        let hovered = in_list && self.pointer.is_over([x, y], max);
        let draw = ui.get_window_draw_list();
        if hovered {
            draw.add_rect([x, y], max, HOVER).filled(true).rounding(3.0 * s).build();
        }
        let (cx, cy, r) = (x + 9.0 * s, y + ui.text_line_height() * 0.52, 5.0 * s);
        let points = if open {
            [[cx - r, cy - r * 0.6], [cx + r, cy - r * 0.6], [cx, cy + r * 0.8]]
        } else {
            [[cx - r * 0.6, cy - r], [cx - r * 0.6, cy + r], [cx + r * 0.8, cy]]
        };
        draw.add_triangle(points[0], points[1], points[2], color).filled(true).build();
        ui.indent_by(INDENT * s);
        ui.text_colored(color, label);
        ui.unindent_by(INDENT * s);
        hovered && self.pointer.clicked
    }

    fn draw_bosses(&self, ui: &Ui, stage: usize, scroll_to_target: bool) {
        let indent = INDENT * self.scale;
        ui.indent_by(indent);
        for (i, boss) in self.app.route.bosses.iter().enumerate() {
            let open = self.app.is_open(i);
            if boss.stage != stage || !self.app.in_play(i) || !(open || self.config.overlay.show_defeated) {
                continue;
            }
            let is_target = self.app.target == Some(i);
            self.draw_checkbox(ui, !open);
            ui.indent_by(indent);
            self.wrapped(ui, if is_target { ACCENT_TEXT } else { TEXT }, boss.name, true);
            if is_target && scroll_to_target {
                ui.set_scroll_here_y_with_ratio(0.3);
            }
            self.small(ui, || {
                if open {
                    self.wrapped(ui, DIM, boss.place, true);
                    self.draw_tags(ui, i);
                }
                if is_target {
                    if !boss.note.is_empty() {
                        self.wrapped(ui, DIM, boss.note, true);
                    }
                    self.draw_marker_problem(ui, true);
                }
            });
            ui.unindent_by(indent);
        }
        ui.unindent_by(indent);
    }

    fn draw_checkbox(&self, ui: &Ui, ticked: bool) {
        let s = self.scale;
        let [x, y] = ui.cursor_screen_pos();
        let size = 13.0 * s;
        let top = y + (ui.text_line_height() - size) / 2.0 + s;
        let draw = ui.get_window_draw_list();
        draw.add_rect([x, top], [x + size, top + size], BOX).filled(true).rounding(2.0 * s).build();
        if ticked {
            let middle = [x + size * 0.42, top + size * 0.75];
            for end in [[x + size * 0.2, top + size * 0.5], [x + size * 0.82, top + size * 0.24]] {
                draw.add_line(end, middle, CHECK).thickness(2.0 * s).build();
            }
        }
    }

    fn draw_tags(&self, ui: &Ui, boss: usize) {
        let b = &self.app.route.bosses[boss];
        let tags = [
            (b.can_be_lost, ACCENT_TEXT, "Can be lost"),
            (b.night_only, NIGHT, "Night only"),
            (b.quest && !b.can_be_lost, DIM, "Quest or timing"),
        ];
        for (i, (_, color, text)) in tags.iter().filter(|(on, ..)| *on).enumerate() {
            if i > 0 {
                ui.same_line();
            }
            ui.text_colored(*color, text);
        }
    }

    /// Warnings about what to finish before the next region. Only while something is open.
    fn draw_checkpoints(&self, ui: &Ui, stage: usize) {
        let reached = self.app.target.map_or(0, |t| self.app.route.bosses[t].stage);
        for c in self.app.route.checkpoints.iter().filter(|c| c.before_stage == stage) {
            let open: Vec<&str> =
                c.needs.iter().filter(|&&i| self.app.is_open(i)).map(|&i| self.app.route.bosses[i].name).collect();
            // Far ahead of the player it would only be noise.
            if open.is_empty() || reached + 1 < stage && !self.open_stages[stage] {
                continue;
            }
            self.small(ui, || {
                self.wrapped(ui, ACCENT_TEXT, &format!("{}: {}", c.title, c.text), true);
                let still = if open.len() > 6 { format!("{} bosses", open.len()) } else { open.join(", ") };
                self.wrapped(ui, ACCENT_TEXT, &format!("Still open: {still}"), true);
            });
        }
    }

    /// Our own cursor over the open list, for when the game hides the normal one.
    fn draw_cursor(&self, ui: &Ui, open: bool) {
        if let (true, false, Some([x, y])) = (open, self.pointer.visible, self.pointer.position) {
            let s = self.scale;
            let draw = ui.get_foreground_draw_list();
            let (a, b, c) = ([x, y], [x, y + 20.0 * s], [x + 14.0 * s, y + 14.0 * s]);
            draw.add_triangle(a, b, c, TEXT).filled(true).build();
            draw.add_triangle(a, b, c, [0.0, 0.0, 0.0, 1.0]).thickness(1.5 * s).build();
        }
    }

    /// Window position and pivot for the configured corner.
    fn anchor(&self, [w, h]: [f32; 2]) -> ([f32; 2], [f32; 2]) {
        let m = MARGIN * self.scale;
        match self.config.overlay.corner {
            Corner::TopRight => ([w - m, m], [1.0, 0.0]),
            Corner::TopLeft => ([m, m], [0.0, 0.0]),
            Corner::BottomRight => ([w - m, h - m], [1.0, 1.0]),
            Corner::BottomLeft => ([m, h - m], [0.0, 1.0]),
        }
    }

    fn small(&self, ui: &Ui, draw: impl FnOnce()) {
        let _font = self.fonts.as_ref().map(|f| ui.push_font(f.small));
        draw();
    }

    /// Wraps at the panel's edge, or in the self-sizing box at a fixed width.
    fn wrapped(&self, ui: &Ui, color: Color, text: &str, open: bool) {
        let _color = ui.push_style_color(StyleColor::Text, color);
        let end = if open { 0.0 } else { ui.cursor_pos()[0] + BOX_TEXT_WIDTH * self.scale };
        let _wrap = ui.push_text_wrap_pos_with_pos(end);
        ui.text(text);
    }
}

impl ImguiRenderLoop for Overlay {
    fn initialize<'a>(&'a mut self, ctx: &mut Context, _: &'a mut dyn RenderContext) {
        // This can happen again later, with a new renderer that has none of the old textures.
        self.textures.clear();
        self.resized = None;
        self.scale = self.wanted_scale(ctx);
        self.font_scale = self.scale;
        self.fonts = Some(add_fonts(ctx, self.scale));
    }

    fn before_render<'a>(&'a mut self, ctx: &mut Context, render_context: &'a mut dyn RenderContext) {
        if !self.broken {
            self.resize(ctx, render_context, Instant::now());
        }
    }

    fn render(&mut self, ui: &mut Ui) {
        if self.broken {
            return;
        }
        // A panic must not unwind into the game. Better no overlay than a crash.
        if catch_unwind(AssertUnwindSafe(|| self.frame(ui))).is_err() {
            error!("the overlay hit a bug and has been turned off");
            self.broken = true;
        }
    }
}

/// One step up or down, on round numbers so that the steps never drift.
fn next_scale(scale: f32, by: f32) -> f32 {
    (((scale + by) * 10.0).round() / 10.0).clamp(SMALLEST, BIGGEST)
}

fn font_heights(scale: f32) -> [u32; 2] {
    [TEXT_SIZE, SMALL_SIZE].map(|size| (size * scale).round() as u32)
}

fn add_fonts(ctx: &mut Context, scale: f32) -> Fonts {
    let [text, small] = font_heights(scale).map(|height| {
        // Latin plus the curly quotes and dashes in boss names.
        let glyph_ranges = FontGlyphRanges::from_slice(&[0x20, 0xFF, 0x2010, 0x2026, 0]);
        let config = Some(FontConfig { glyph_ranges, oversample_h: 2, ..FontConfig::default() });
        ctx.fonts().add_font(&[FontSource::TtfData { data: FONT, size_pixels: height as f32, config }])
    });
    Fonts { text, small }
}

/// ImGui itself gets no input. Clicks are handled here, so the game keeps all of its own.
fn passive() -> WindowFlags {
    WindowFlags::NO_INPUTS
        | WindowFlags::NO_SAVED_SETTINGS
        | WindowFlags::NO_FOCUS_ON_APPEARING
        | WindowFlags::NO_BRING_TO_FRONT_ON_FOCUS
}

/// The region after the last open one, going round at the end. Skips regions without bosses, such
/// as those of a DLC that is not installed.
fn next_region(open: &[bool], filled: &[bool]) -> Option<usize> {
    let start = open.iter().rposition(|&o| o).map_or(0, |last| last + 1);
    (0..filled.len()).map(|i| (start + i) % filled.len()).find(|&i| filled[i])
}

/// `HH:MM:SS`, or `DD:HH:MM:SS` from the first full day on if `days` is set.
fn play_time(ms: u32, days: bool) -> String {
    let s = ms / 1000;
    let (hours, rest) = (s / 3600, format!("{:02}:{:02}", s / 60 % 60, s % 60));
    if days && hours >= 24 {
        format!("{:02}:{:02}:{rest}", hours / 24, hours % 24)
    } else {
        format!("{hours:02}:{rest}")
    }
}

#[cfg(test)]
mod tests {
    use super::{next_region, next_scale, play_time};

    #[test]
    fn scale_steps_stay_round_and_in_range() {
        let up = |from: f32, n: usize| (0..n).fold(from, |s, _| next_scale(s, 0.1));
        assert_eq!(up(0.5, 9), 1.4);
        assert_eq!(up(1.0, 50), 3.0);
        assert_eq!(next_scale(0.5, -0.1), 0.5);
        assert_eq!(next_scale(1.25, -0.1), 1.2);
    }

    #[test]
    fn formats_play_time() {
        assert_eq!(play_time(0, true), "00:00:00");
        assert_eq!(play_time(86_399_999, true), "23:59:59");
        assert_eq!(play_time(112_325_999, true), "01:07:12:05");
        assert_eq!(play_time(112_325_999, false), "31:12:05");
    }

    #[test]
    fn steps_through_the_regions_that_have_bosses() {
        let filled = [true, false, true, true, false];
        assert_eq!(next_region(&[false; 5], &filled), Some(0));
        assert_eq!(next_region(&[true, false, false, false, false], &filled), Some(2));
        assert_eq!(next_region(&[true, false, true, false, false], &filled), Some(3));
        assert_eq!(next_region(&[false, false, false, true, false], &filled), Some(0));
        assert_eq!(next_region(&[false; 5], &[false; 5]), None);
        assert_eq!(next_region(&[], &[]), None);
    }
}
