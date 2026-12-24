//! The list of games, made for fingers.
use super::*;
use egui::{Button, Rect, Sense, UiBuilder, pos2, vec2};

const MARGIN: f32 = 20.0;
const ROW: f32 = 68.0;
const BUTTON: [f32; 2] = [96.0, 44.0];
const MOST: f32 = 760.0;

pub(super) fn library(ctx: &Context, games: &[Entry], acts: &mut Vec<Act>) {
    let screen = ctx.content_rect();
    let width = (screen.width() - 2.0 * MARGIN).min(MOST);
    let area = Rect::from_min_max(
        pos2(screen.center().x - width / 2.0, screen.top() + MARGIN),
        pos2(screen.center().x + width / 2.0, screen.bottom() - MARGIN),
    );
    egui::Area::new(egui::Id::unique("library"))
        .fixed_pos(area.min)
        .order(egui::Order::Background)
        .show(ctx, |ui| {
            ui.set_min_size(area.size());
            ui.set_max_size(area.size());
            ui.horizontal(|ui| {
                ui.label(RichText::new("ゲーム一覧").size(22.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add_sized(BUTTON, Button::new("設定")).clicked() {
                        acts.push(Act::Settings)
                    }
                });
            });
            ui.add_space(4.0);
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for game in games {
                    row(ui, game, acts)
                }
                if games.is_empty() {
                    ui.add_space(24.0);
                    ui.vertical_centered(|ui| {
                        ui.label("「ゲームを追加」から、.pac ファイルがあるフォルダーを選んでください。")
                    });
                    ui.add_space(24.0);
                }
                let add = Button::new("＋ ゲームを追加");
                if ui.add_sized([ui.available_width(), 52.0], add).clicked() {
                    acts.push(Act::Add)
                }
            });
        });
}

/// One game: a tap starts it, and a long one shows what else can be done.
fn row(ui: &mut egui::Ui, game: &Entry, acts: &mut Vec<Act>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    let whole = ui.interact(rect, ui.scope_id().with(&game.place), Sense::click());
    let style = ui.style().interact(&whole);
    ui.painter().rect_filled(rect, 6.0, style.weak_bg_fill);
    let faint = Color32::from_gray(165);
    let mut inner = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(16.0, 9.0))));
    inner.horizontal_centered(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let more = Button::new("…").min_size(vec2(44.0, 44.0));
            egui::containers::menu::MenuButton::from_button(more).ui(ui, |ui| others(ui, game, acts));
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                let mut title = RichText::new(&game.title).size(18.0);
                if !game.present {
                    title = title.color(faint)
                }
                ui.add(egui::Label::new(title).truncate());
                ui.label(RichText::new(game.note()).color(faint).size(13.0));
            });
        });
    });
    if whole.clicked() && game.present {
        acts.push(Act::Play(game.place.clone()))
    }
    whole.context_menu(|ui| others(ui, game, acts));
}

fn others(ui: &mut egui::Ui, game: &Entry, acts: &mut Vec<Act>) {
    let forget = Button::new("一覧から外す").min_size(vec2(150.0, 44.0));
    if ui.add(forget).clicked() {
        acts.push(Act::Forget(game.place.clone()));
        ui.close()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, RawInput};

    /// Lays the list out and clicks at a place, step by step like the player does.
    fn click(ctx: &Context, games: &[Entry], at: egui::Pos2, button: PointerButton) -> Vec<Act> {
        let mut acts = vec![];
        let press = |pressed| Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for events in [
            vec![],
            vec![Event::PointerMoved(at)],
            vec![press(true)],
            vec![press(false)],
            vec![],
        ] {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1280.0, 720.0))),
                events,
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| library(&ui.ctx().clone(), games, &mut acts));
            out.textures_delta.clear();
        }
        acts
    }
    fn game(present: bool) -> Entry {
        Entry {
            place: "games/一つ目".into(),
            title: "一つ目".into(),
            played: None,
            present,
        }
    }
    /// The first row starts below the title line.
    const FIRST: egui::Pos2 = pos2(400.0, 120.0);

    #[test]
    fn a_tap_starts_the_game() {
        let acts = click(&Ui::new().ctx, &[game(true)], FIRST, PointerButton::Primary);
        assert!(matches!(&acts[..], [Act::Play(place)] if place.ends_with("一つ目")));
        assert!(click(&Ui::new().ctx, &[game(false)], FIRST, PointerButton::Primary).is_empty());
    }

    #[test]
    fn the_menu_takes_a_game_off_the_list() {
        // By a long tap, which counts as the other button, and by the button in the row.
        for (at, button) in [
            (FIRST, PointerButton::Secondary),
            (pos2(640.0 + MOST / 2.0 - 30.0, FIRST.y), PointerButton::Primary),
        ] {
            let (ctx, games) = (Ui::new().ctx, [game(true)]);
            assert!(click(&ctx, &games, at, button).is_empty());
            let menu = ctx
                .memory(|m| m.layer_ids().find(|l| l.order == egui::Order::Foreground))
                .and_then(|l| ctx.memory(|m| m.area_rect(l.id)))
                .expect("no menu");
            let acts = click(&ctx, &games, menu.center(), PointerButton::Primary);
            assert!(matches!(&acts[..], [Act::Forget(_)]));
        }
    }

    #[test]
    fn the_other_buttons() {
        let ctx = Ui::new().ctx;
        let settings = pos2(640.0 + MOST / 2.0 - 40.0, 40.0);
        let acts = click(&ctx, &[], settings, PointerButton::Primary);
        assert!(matches!(&acts[..], [Act::Settings]));
        let acts = click(&ctx, &[game(true)], pos2(640.0, 188.0), PointerButton::Primary);
        assert!(matches!(&acts[..], [Act::Add]));
    }
}
