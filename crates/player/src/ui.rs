//! What lies on top of the game: questions, messages and the settings. The same on every system.
use crate::{
    MOBILE,
    library::Entry,
    raster, scale,
    settings::{Choice, Rate, SHARP, Settings},
};
use egui::{
    Align2, Color32, ColorImage, ComboBox, Context, FontData, FontDefinitions, FontFamily, FontId, Key,
    RichText, TextStyle, TextureId, ViewportId,
    epaint::{ClippedShape, ImageData},
};
use egui_winit::State;
use softpal_core::render::Shared;
use softpal_gpu::{Overlay, Scaler};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use winit::{event::WindowEvent, window::Window};

mod library;

/// Fingers need larger buttons than a mouse.
const LEAST_ZOOM: f32 = if MOBILE { 1.0 } else { 0.6 };
const FONT: &[u8] = include_bytes!("../assets/NotoSansJP-Regular.ttf");

#[derive(Clone, PartialEq)]
pub enum Panel {
    Quit,
    /// From the game back to the list of games.
    Leave,
    Settings,
    /// The games, while none is running.
    Library,
    /// The text and whether the game cannot go on.
    Message(String, bool),
}
pub enum Act {
    Quit,
    Leave,
    Close,
    Painter(Choice),
    Scaler(Scaler),
    /// Also whether that is the final value.
    Sharp(f32, bool),
    /// Also whether that is the final value.
    Rate(Rate, bool),
    Sync(bool),
    Screen,
    Defaults,
    /// These come from the list of games.
    Play(String),
    Forget(String),
    Add,
    Settings,
}
/// What the settings show besides the settings.
pub struct Facts {
    pub painter: String,
    pub on_card: bool,
    pub hurries: bool,
    pub cards: Vec<String>,
    pub screen: u32,
    pub full: bool,
}

pub struct Ui {
    ctx: Context,
    state: Option<State>,
    textures: HashMap<TextureId, ColorImage>,
    panel: Option<Panel>,
    /// The panel was not shown yet.
    fresh: bool,
    toast: Option<(String, Instant)>,
    /// Where the pointer is, in pixels.
    pointer: Option<(f32, f32)>,
    shapes: Vec<ClippedShape>,
    size: (u32, u32),
    /// For so many more steps the settings go to the middle, where they start in a new or changed window.
    centre: u32,
    pub overlay: Option<Shared<Overlay>>,
}

impl Ui {
    pub fn new() -> Self {
        let ctx = Context::default();
        let mut fonts = FontDefinitions::empty();
        fonts
            .font_data
            .insert("jp".into(), Arc::new(FontData::from_static(FONT)));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.insert(family, vec!["jp".into()]);
        }
        ctx.set_fonts(fonts);
        ctx.set_theme(egui::Theme::Dark);
        ctx.style_mut_of(egui::Theme::Dark, |style| {
            for (k, size) in [
                (TextStyle::Small, 12.0),
                (TextStyle::Body, 15.0),
                (TextStyle::Button, 15.0),
                (TextStyle::Monospace, 14.0),
                (TextStyle::Heading, 17.0),
            ] {
                style.text_styles.insert(k, FontId::proportional(size));
            }
            style.spacing.item_spacing = egui::vec2(10.0, 9.0);
            let (row, padding) = if MOBILE { (38.0, 9.0) } else { (28.0, 5.0) };
            style.spacing.interact_size.y = row;
            style.spacing.button_padding = egui::vec2(12.0, padding);
            style.spacing.window_margin = egui::Margin::symmetric(18, 14);
            style.visuals.override_text_color = Some(Color32::from_gray(235));
            style.interaction.selectable_labels = false;
        });
        Self {
            ctx,
            state: None,
            textures: HashMap::new(),
            panel: None,
            fresh: false,
            toast: None,
            pointer: None,
            shapes: vec![],
            size: (0, 0),
            centre: 0,
            overlay: None,
        }
    }
    /// Goes on in another window.
    pub fn attach(&mut self, w: &Window) {
        self.state = Some(State::new(
            self.ctx.clone(),
            ViewportId::ROOT,
            w,
            Some(w.scale_factor() as f32),
            None,
            None,
        ));
        self.pointer = None;
    }
    pub fn panel(&self) -> Option<&Panel> {
        self.panel.as_ref()
    }
    pub fn open(&mut self, panel: Panel) {
        // What went wrong matters more than anything else.
        if matches!(self.panel, Some(Panel::Message(_, true))) {
            return;
        }
        (self.panel, self.fresh, self.centre) = (Some(panel), true, 3);
        if let Some(s) = &mut self.state {
            s.egui_input_mut().events.clear()
        }
    }
    pub fn close(&mut self) {
        self.panel = None
    }
    pub fn say(&mut self, m: &str) {
        self.toast = Some((m.into(), Instant::now()))
    }
    pub fn event(&mut self, w: &Window, e: &WindowEvent) {
        match e {
            WindowEvent::CursorMoved { position: p, .. }
            | WindowEvent::Touch(winit::event::Touch { location: p, .. }) => {
                self.pointer = Some((p.x as f32, p.y as f32));
            }
            WindowEvent::CursorLeft { .. } => self.pointer = None,
            _ => {}
        }
        if let Some(state) = &mut self.state {
            let _ = state.on_window_event(w, e);
            if !self.active()
                && let Some(s) = &mut self.state
            {
                s.egui_input_mut().events.clear()
            }
        }
    }
    fn active(&self) -> bool {
        self.panel.is_some() || self.toast.is_some()
    }

    /// Lays everything out and paints it if it changed. Returns what the player wants.
    pub fn update(
        &mut self,
        w: &Window,
        set: &Settings,
        games: &[Entry],
        facts: impl FnOnce() -> Facts,
    ) -> Vec<Act> {
        if self
            .toast
            .as_ref()
            .is_some_and(|t| t.1.elapsed() > Duration::from_millis(2500))
        {
            self.toast = None
        }
        if !self.active() {
            self.overlay = None;
            self.shapes.clear();
            return vec![];
        }
        let Some(state) = &mut self.state else {
            return vec![];
        };
        let size = (w.inner_size().width, w.inner_size().height);
        self.centre = if size != self.size {
            3
        } else {
            self.centre.saturating_sub(1)
        };
        let centre = self.centre > 0;
        // It grows with the picture, whatever size the game itself has, and the settings (425 x 440) always fit.
        let factor = w.scale_factor() as f32;
        let zoom = (scale::fit(size.0, size.1).3 as f32 / 720.0).clamp(LEAST_ZOOM * factor, 3.0 * factor);
        self.ctx
            .set_zoom_factor(zoom.min(size.0 as f32 / 440.0).min(size.1 as f32 / 460.0) / factor);
        let mut input = state.take_egui_input(w);
        if self.fresh
            && let Some((x, y)) = self.pointer
        {
            let k = self.ctx.pixels_per_point();
            input
                .events
                .insert(0, egui::Event::PointerMoved(egui::pos2(x / k, y / k)));
        }
        let mut acts = vec![];
        let (panel, toast) = (self.panel.clone(), self.toast.as_ref().map(|t| t.0.clone()));
        let facts = (panel == Some(Panel::Settings)).then(facts);
        let mut out = self.ctx.run_ui(input, |ui| {
            let ctx = ui.ctx().clone();
            match &panel {
                Some(Panel::Quit) => question(&ctx, "本当に終了しますか？", || Act::Quit, &mut acts),
                Some(Panel::Leave) => question(
                    &ctx,
                    "ゲームを終了して一覧に戻りますか？",
                    || Act::Leave,
                    &mut acts,
                ),
                Some(Panel::Message(m, last)) => message(&ctx, m, *last, &mut acts),
                Some(Panel::Settings) => settings(&ctx, set, facts.as_ref().unwrap(), centre, &mut acts),
                Some(Panel::Library) => library::library(&ctx, games, &mut acts),
                None => {}
            }
            if let Some(t) = &toast {
                note(&ctx, t)
            }
        });
        self.fresh = false;
        for (id, list) in std::mem::take(&mut out.textures_delta.set) {
            for d in list {
                let ImageData::Color(img) = d.image;
                match d.pos {
                    None => {
                        self.textures.insert(id, (*img).clone());
                    }
                    Some([x, y]) => {
                        if let Some(t) = self.textures.get_mut(&id) {
                            for (j, row) in img.pixels().chunks_exact(img.resolution()[0]).enumerate() {
                                let at = (y + j) * t.resolution()[0] + x;
                                t.pixels_mut()[at..at + row.len()].copy_from_slice(row)
                            }
                        }
                    }
                }
            }
        }
        for id in std::mem::take(&mut out.textures_delta.free) {
            self.textures.remove(&id);
        }
        if self.panel.is_some() {
            self.state
                .as_mut()
                .unwrap()
                .handle_platform_output(w, out.platform_output)
        }
        if out.shapes != self.shapes || size != self.size || self.overlay.is_none() {
            let list = self.ctx.tessellate(out.shapes.clone(), out.pixels_per_point);
            self.overlay =
                raster::paint(&list, &self.textures, out.pixels_per_point, size).map(|o| Shared(Arc::new(o)));
            self.shapes = out.shapes;
        }
        self.size = size;
        acts
    }
}

fn window(title: &str) -> egui::Window<'static> {
    egui::Window::new(RichText::new(title).heading())
        .collapsible(false)
        .resizable(false)
}
fn centred(title: &str) -> egui::Window<'static> {
    window(title).anchor(Align2::CENTER_CENTER, egui::Vec2::ZERO)
}
const BIG: [f32; 2] = [124.0, 34.0];
/// Adds a large button with the text in its middle.
fn big(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add_sized(BIG, egui::Button::new(text))
}

fn question(ctx: &Context, text: &str, agree: fn() -> Act, acts: &mut Vec<Act>) {
    let idle = ctx.memory(|m| m.focused().is_none());
    centred("終了の確認").show(ctx, |ui| {
        ui.set_width(300.0);
        ui.add_space(6.0);
        ui.vertical_centered(|ui| ui.label(text));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.add_space((ui.available_width() - 2.0 * BIG[0] - ui.spacing().item_spacing.x) / 2.0);
            let yes = big(ui, if MOBILE { "はい" } else { "はい (Y)" });
            if idle {
                yes.request_focus()
            }
            if yes.clicked() {
                acts.push(agree())
            }
            if big(ui, if MOBILE { "いいえ" } else { "いいえ (N)" }).clicked() {
                acts.push(Act::Close)
            }
        });
    });
    ctx.input(|i| {
        if i.key_pressed(Key::Y) {
            acts.push(agree())
        }
        if i.key_pressed(Key::N) || i.key_pressed(Key::Escape) {
            acts.push(Act::Close)
        }
    });
}
fn message(ctx: &Context, text: &str, last: bool, acts: &mut Vec<Act>) {
    let idle = ctx.memory(|m| m.focused().is_none());
    let act = || if last { Act::Quit } else { Act::Close };
    centred(if last { "エラー" } else { "お知らせ" }).show(ctx, |ui| {
        ui.set_width(if text.chars().count() > 20 || text.contains('\n') {
            480.0
        } else {
            300.0
        });
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .max_height(320.0)
            .show(ui, |ui| ui.vertical_centered(|ui| ui.label(text)));
        ui.add_space(10.0);
        let ok = ui
            .vertical_centered(|ui| big(ui, if last { "終了" } else { "OK" }))
            .inner;
        if idle {
            ok.request_focus()
        }
        if ok.clicked() {
            acts.push(act())
        }
    });
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        acts.push(act())
    }
}
fn settings(ctx: &Context, set: &Settings, facts: &Facts, centre: bool, acts: &mut Vec<Act>) {
    let list = egui::Popup::is_any_open(ctx);
    let mut w = window("設定").pivot(Align2::CENTER_CENTER);
    if centre {
        w = w.current_pos(ctx.content_rect().center())
    }
    w.show(ctx, |ui| {
        egui::ScrollArea::vertical()
            .max_height(ctx.content_rect().height() - 90.0)
            .show(ui, |ui| {
                egui::Grid::new("settings")
                    .num_columns(2)
                    .spacing([22.0, 9.0])
                    .show(ui, |ui| {
                        choose_painter(ui, set, facts, acts);
                        choose_scaler(ui, set, facts, acts);
                        set_sharpness(ui, set, facts, acts);
                        choose_rate(ui, set, facts, acts);
                        switch_sync(ui, set, facts, acts);
                        if !MOBILE {
                            switch_screen(ui, facts, acts)
                        }
                    });
            });
        ui.separator();
        ui.horizontal(|ui| {
            let plain = set.choice == Choice::Auto
                && set.scaler == Scaler::Bilinear
                && set.sharp == SHARP
                && set.rate == Rate::Screen
                && set.sync;
            if ui.add_enabled(!plain, egui::Button::new("標準に戻す")).clicked() {
                acts.push(Act::Defaults)
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("閉じる").clicked() {
                    acts.push(Act::Close)
                }
            });
        });
    });
    // An open list takes the key first.
    if ctx.input(|i| i.key_pressed(Key::Escape)) && !list {
        acts.push(Act::Close)
    }
}
fn choose_painter(ui: &mut egui::Ui, set: &Settings, facts: &Facts, acts: &mut Vec<Act>) {
    ui.label("描画エンジン");
    let mut choice = set.choice.clone();
    let name = |c: &Choice| match c {
        Choice::Auto => "自動".to_string(),
        Choice::Cpu => "CPU".into(),
        Choice::Card(n) => n.clone(),
    };
    ComboBox::from_id_salt("painter")
        .width(260.0)
        .selected_text(name(&choice))
        .show_ui(ui, |ui| {
            for c in [Choice::Auto]
                .into_iter()
                .chain(facts.cards.iter().cloned().map(Choice::Card))
                .chain([Choice::Cpu])
            {
                let n = name(&c);
                ui.selectable_value(&mut choice, c, n);
            }
        });
    if choice != set.choice {
        acts.push(Act::Painter(choice))
    }
    ui.end_row();
    hint(ui, &format!("現在: {}", facts.painter));
}
fn choose_scaler(ui: &mut egui::Ui, set: &Settings, facts: &Facts, acts: &mut Vec<Act>) {
    ui.label("拡大方式");
    let mut scaler = if facts.on_card {
        set.scaler
    } else {
        Scaler::Bilinear
    };
    let name = |s| {
        if s == Scaler::Fsr {
            "FSR"
        } else {
            "バイリニア"
        }
    };
    ui.add_enabled_ui(facts.on_card, |ui| {
        ComboBox::from_id_salt("scaler")
            .width(260.0)
            .selected_text(name(scaler))
            .show_ui(ui, |ui| {
                for s in [Scaler::Bilinear, Scaler::Fsr] {
                    ui.selectable_value(&mut scaler, s, name(s));
                }
            })
    });
    if facts.on_card && scaler != set.scaler {
        acts.push(Act::Scaler(scaler))
    }
    ui.end_row();
}
fn set_sharpness(ui: &mut egui::Ui, set: &Settings, facts: &Facts, acts: &mut Vec<Act>) {
    ui.spacing_mut().slider_width = 170.0;
    ui.label("シャープネス");
    let mut percent = set.sharp * 100.0;
    let slider = ui.add_enabled(
        facts.on_card && set.scaler == Scaler::Fsr,
        egui::Slider::new(&mut percent, 0.0..=100.0)
            .step_by(5.0)
            .fixed_decimals(0)
            .suffix(" %"),
    );
    if slider.drag_stopped() || slider.changed() {
        acts.push(Act::Sharp(percent / 100.0, !slider.dragged()))
    }
    ui.end_row();
}
fn choose_rate(ui: &mut egui::Ui, set: &Settings, facts: &Facts, acts: &mut Vec<Act>) {
    // From the original's rate to the screen's. The right end goes along with the screen.
    ui.label("フレームレート");
    let usable = facts.on_card && Rate::Screen.on(facts.screen).is_some();
    let most = if usable { facts.screen } else { 60 };
    let mut fps = match set.rate {
        Rate::Screen => most,
        Rate::Most(n) => n.min(most),
    };
    let slider = ui.add_enabled(
        usable,
        egui::Slider::new(&mut fps, 60..=most.max(61)).suffix(" fps"),
    );
    if slider.drag_stopped() || slider.changed() {
        acts.push(Act::Rate(
            if fps == most {
                Rate::Screen
            } else {
                Rate::Most(fps)
            },
            !slider.dragged(),
        ))
    }
    ui.end_row();
}
fn switch_sync(ui: &mut egui::Ui, set: &Settings, facts: &Facts, acts: &mut Vec<Act>) {
    // Always on where it cannot be turned off, and unknown to the processor.
    ui.label("垂直同期");
    let mut sync = facts.on_card && (set.sync || !facts.hurries);
    if ui
        .add_enabled(facts.hurries, egui::Checkbox::without_text(&mut sync))
        .changed()
    {
        acts.push(Act::Sync(sync))
    }
    ui.end_row();
}
fn switch_screen(ui: &mut egui::Ui, facts: &Facts, acts: &mut Vec<Act>) {
    ui.label("全画面");
    let mut full = facts.full;
    if ui.checkbox(&mut full, "").changed() {
        acts.push(Act::Screen)
    }
    ui.end_row();
}
fn hint(ui: &mut egui::Ui, text: &str) {
    ui.label("");
    ui.label(RichText::new(text).small().color(Color32::from_gray(165)));
    ui.end_row()
}
fn note(ctx: &Context, text: &str) {
    egui::Area::new(egui::Id::unique("note"))
        .anchor(Align2::LEFT_TOP, [12.0, 12.0])
        .order(egui::Order::Tooltip)
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.add(egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend))
            });
        });
}
