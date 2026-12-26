//! Everything drawn flat over the world: the title and pause cards, the crosshair and its
//! marks, health, ammunition, the compass and the direction a hit came from.

use crate::Game;
use crate::session::{Mode, Session};
use crate::weapon::{GRENADES, MAGAZINE};
use space3d::prelude::*;
use space3d::render::GraphicsQuality;

const INK: egui::Color32 = egui::Color32::from_rgb(236, 244, 232);
const ACCENT: egui::Color32 = egui::Color32::from_rgb(128, 255, 196);
const WARN: egui::Color32 = egui::Color32::from_rgb(255, 104, 72);
/// A web page keeps a button and a hint along its bottom edge: the HUD sits above them.
const PAGE_EDGE: f32 = if cfg!(target_arch = "wasm32") { 40.0 } else { 0.0 };

fn shade(alpha: u8) -> egui::Color32 {
    egui::Color32::from_black_alpha(alpha)
}

fn faded(c: egui::Color32, a: f32) -> egui::Color32 {
    c.gamma_multiply(a.clamp(0.0, 1.0))
}

/// Text with a soft drop shadow, readable over bright leaves.
fn text(
    p: &egui::Painter,
    at: egui::Pos2,
    anchor: egui::Align2,
    words: impl ToString,
    size: f32,
    color: egui::Color32,
) {
    let words = words.to_string();
    let font = egui::FontId::proportional(size);
    p.text(
        at + egui::vec2(1.5, 1.5),
        anchor,
        &words,
        font.clone(),
        shade((u16::from(color.a()) * 9 / 10) as u8),
    );
    p.text(at, anchor, &words, font, color);
}

/// A red wash from the edges of the screen, `strength` 0..1.
fn vignette(p: &egui::Painter, rect: egui::Rect, strength: f32) {
    if strength <= 0.0 {
        return;
    }
    let edge = egui::Color32::from_rgba_unmultiplied(200, 20, 10, (strength.min(1.0) * 190.0) as u8);
    let clear = egui::Color32::TRANSPARENT;
    let inner = rect.shrink2(rect.size() * 0.2);
    let mut mesh = egui::Mesh::default();
    let outer = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ];
    let inside = [
        inner.left_top(),
        inner.right_top(),
        inner.right_bottom(),
        inner.left_bottom(),
    ];
    for v in outer {
        mesh.colored_vertex(v, edge);
    }
    for v in inside {
        mesh.colored_vertex(v, clear);
    }
    for i in 0..4u32 {
        let j = (i + 1) % 4;
        mesh.add_triangle(i, j, 4 + j);
        mesh.add_triangle(i, 4 + j, 4 + i);
    }
    p.add(egui::Shape::mesh(mesh));
}

/// Points of an arc around `c`; angles are clockwise from straight up.
fn arc(c: egui::Pos2, radius: f32, from: f32, to: f32) -> Vec<egui::Pos2> {
    (0..=16)
        .map(|k| {
            let a = from + (to - from) * k as f32 / 16.0;
            c + egui::vec2(a.sin(), -a.cos()) * radius
        })
        .collect()
}

/// Clockwise angle on screen of the world direction `to`, seen with heading `yaw`.
fn bearing(yaw: f32, to: Vec3) -> f32 {
    let local = Quat::from_rotation_y(-yaw) * to;
    local.x.atan2(-local.z)
}

fn compass(p: &egui::Painter, rect: egui::Rect, yaw: f32, enemies: &[Vec3], from: Vec3) {
    let center = egui::pos2(rect.center().x, rect.top() + 28.0);
    let half = 210.0;
    // A dim strip behind, so it reads against the bright sky.
    p.rect_filled(
        egui::Rect::from_center_size(center + egui::vec2(0.0, 2.0), egui::vec2(half * 2.0 + 24.0, 28.0)),
        14.0,
        shade(80),
    );
    p.line_segment(
        [center + egui::vec2(-half, 12.0), center + egui::vec2(half, 12.0)],
        egui::Stroke::new(1.0, faded(INK, 0.35)),
    );
    // Heading clockwise from north.
    let heading = -yaw;
    let place = |angle: f32| {
        let d = (angle - heading + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        (d.abs() < 1.25).then(|| (center.x + d / 1.25 * half, 1.0 - (d.abs() / 1.25).powi(3)))
    };
    for (k, name) in ["N", "NE", "E", "SE", "S", "SW", "W", "NW"].into_iter().enumerate() {
        if let Some((x, a)) = place(k as f32 * std::f32::consts::FRAC_PI_4) {
            let size = if k % 2 == 0 { 17.0 } else { 12.0 };
            text(
                p,
                egui::pos2(x, center.y),
                egui::Align2::CENTER_CENTER,
                name,
                size,
                faded(INK, a),
            );
        }
    }
    for e in enemies {
        let to = *e - from;
        if let Some((x, a)) = place(to.x.atan2(-to.z)) {
            p.circle_filled(egui::pos2(x, center.y + 12.0), 3.5, faded(WARN, a));
        }
    }
}

fn crosshair(p: &egui::Painter, rect: egui::Rect, s: &Session) {
    let c = rect.center();
    let moving = (Vec2::new(s.player.velocity.x, s.player.velocity.z).length() / 6.0).min(1.0);
    // The cone on screen, for a vertical field of view of 68 degrees.
    let gap = s.weapon.spread(moving) / (34f32.to_radians().tan()) * rect.height() * 0.5 + 3.0;
    let a = (1.0 - s.weapon.aim * 1.4).max(0.0) * if s.player.sprinting { 0.25 } else { 1.0 };
    if a > 0.0 {
        for dir in [egui::vec2(1.0, 0.0), egui::vec2(-1.0, 0.0), egui::vec2(0.0, 1.0)] {
            p.line_segment(
                [c + dir * gap, c + dir * (gap + 9.0)],
                egui::Stroke::new(3.5, faded(shade(150), a)),
            );
            p.line_segment(
                [c + dir * gap, c + dir * (gap + 9.0)],
                egui::Stroke::new(1.6, faded(INK, a)),
            );
        }
        p.circle_filled(c, 1.5, faded(INK, a));
    }
    let mark = |color: egui::Color32, inner: f32, outer: f32, width: f32| {
        for (x, y) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
            let d = egui::vec2(x, y) * std::f32::consts::FRAC_1_SQRT_2;
            p.line_segment([c + d * inner, c + d * outer], egui::Stroke::new(width, color));
        }
    };
    if s.feedback.hit > 0.0 {
        mark(faded(INK, s.feedback.hit * 8.0), 8.0, 17.0, 2.0);
    }
    if s.feedback.kill > 0.0 {
        mark(faded(WARN, s.feedback.kill * 5.0), 11.0, 27.0, 3.0);
    }
    if s.weapon.reloading > 0.0 {
        let done = 1.0 - s.weapon.reloading / 1.5;
        p.add(egui::Shape::line(
            arc(c, 26.0, 0.0, std::f32::consts::TAU * done.clamp(0.0, 1.0)),
            egui::Stroke::new(3.0, ACCENT),
        ));
    }
}

fn flight_deck(p: &egui::Painter, rect: egui::Rect, s: &Session) {
    // Health, bottom left.
    let at = egui::pos2(rect.left() + 34.0, rect.bottom() - 40.0 - PAGE_EDGE);
    let low = s.player.health < 35.0;
    let bar = egui::Rect::from_min_size(at + egui::vec2(0.0, 2.0), egui::vec2(280.0, 10.0));
    p.rect_filled(bar.expand(2.0), 3.0, shade(140));
    let mut fill = bar;
    fill.set_width(bar.width() * (s.player.health / 100.0).clamp(0.0, 1.0));
    p.rect_filled(fill, 2.0, if low { WARN } else { ACCENT });
    text(
        p,
        at - egui::vec2(0.0, 6.0),
        egui::Align2::LEFT_BOTTOM,
        format!("{:.0}", s.player.health),
        38.0,
        if low { WARN } else { INK },
    );
    text(
        p,
        at + egui::vec2(280.0, -6.0),
        egui::Align2::RIGHT_BOTTOM,
        "VITALS",
        13.0,
        faded(INK, 0.65),
    );

    // Ammunition and grenades, bottom right.
    let at = egui::pos2(rect.right() - 34.0, rect.bottom() - 30.0 - PAGE_EDGE);
    let empty = s.weapon.ammo <= MAGAZINE / 5;
    text(
        p,
        at,
        egui::Align2::RIGHT_BOTTOM,
        format!("/ {MAGAZINE}"),
        18.0,
        faded(INK, 0.65),
    );
    text(
        p,
        at - egui::vec2(52.0, 0.0),
        egui::Align2::RIGHT_BOTTOM,
        s.weapon.ammo,
        48.0,
        if empty { WARN } else { INK },
    );
    for k in 0..GRENADES {
        let c = at - egui::vec2(8.0 + 20.0 * k as f32, 62.0);
        if k < s.weapon.grenades {
            p.circle_filled(c, 6.5, ACCENT);
        } else {
            p.circle_stroke(c, 6.0, egui::Stroke::new(1.5, faded(INK, 0.4)));
        }
    }
    if s.weapon.reloading > 0.0 {
        text(
            p,
            rect.center() + egui::vec2(0.0, 48.0),
            egui::Align2::CENTER_TOP,
            "RELOADING",
            14.0,
            ACCENT,
        );
    }

    // Score and wave, top corners.
    let at = egui::pos2(rect.right() - 30.0, rect.top() + 20.0);
    text(p, at, egui::Align2::RIGHT_TOP, s.score, 30.0, INK);
    text(
        p,
        at + egui::vec2(0.0, 36.0),
        egui::Align2::RIGHT_TOP,
        format!("{} destroyed", s.kills),
        14.0,
        faded(INK, 0.7),
    );
    let at = egui::pos2(rect.left() + 30.0, rect.top() + 20.0);
    if s.horde.wave > 0 {
        text(
            p,
            at,
            egui::Align2::LEFT_TOP,
            format!("WAVE {}", s.horde.wave),
            26.0,
            INK,
        );
        let left = s.horde.left();
        let (words, color) = if left > 0 {
            (format!("{left} hostile"), WARN)
        } else {
            (format!("next wave in {:.0}", s.horde.rest.max(0.0).ceil()), ACCENT)
        };
        text(
            p,
            at + egui::vec2(0.0, 32.0),
            egui::Align2::LEFT_TOP,
            words,
            15.0,
            color,
        );
    }
}

fn play_marks(ui: &egui::Context, s: &Session) {
    let rect = ui.content_rect();
    let p = ui.layer_painter(egui::LayerId::background());
    let low = (1.0 - s.player.health / 45.0).clamp(0.0, 1.0);
    vignette(&p, rect, (s.feedback.hurt * 0.8).max(low * 0.8));
    if let Some(from) = s.feedback.hurt_from
        && s.feedback.hurt > 0.0
    {
        let a = bearing(s.player.yaw, from - s.player.feet);
        p.add(egui::Shape::line(
            arc(rect.center(), 110.0, a - 0.35, a + 0.35),
            egui::Stroke::new(7.0, faded(WARN, s.feedback.hurt * 1.6)),
        ));
    }
    let enemies: Vec<Vec3> = s.horde.enemies.iter().map(|e| e.position).collect();
    compass(&p, rect, s.player.yaw, &enemies, s.player.feet);
    crosshair(&p, rect, s);
    flight_deck(&p, rect, s);
    if s.feedback.message_for > 0.0 {
        text(
            &p,
            egui::pos2(rect.center().x, rect.top() + rect.height() * 0.22),
            egui::Align2::CENTER_CENTER,
            &s.feedback.message,
            34.0,
            faded(INK, s.feedback.message_for * 2.0),
        );
    }
}

fn title(ui: &egui::Context, time: f32) {
    let rect = ui.content_rect();
    let p = ui.layer_painter(egui::LayerId::background());
    let c = rect.center();
    let big = (rect.width() * 0.085).min(rect.height() * 0.145);
    p.rect_filled(rect, 0.0, shade(23));
    text(
        &p,
        c - egui::vec2(0.0, big * 1.38),
        egui::Align2::CENTER_CENTER,
        "OVERGROWTH",
        big,
        INK,
    );
    text(
        &p,
        c - egui::vec2(0.0, big * 0.72),
        egui::Align2::CENTER_CENTER,
        "the jungle took the city. the machines never left.",
        big * 0.17,
        faded(INK, 0.8),
    );
    let prompt = c + egui::vec2(0.0, big * 0.68);
    let font = (big * 0.19).clamp(13.0, 23.0);
    let plate = egui::Rect::from_center_size(prompt, egui::vec2(font * 12.0, font * 2.45));
    p.rect_filled(plate, 3.0, faded(ACCENT, 0.94 + 0.06 * (time * 2.6).sin()));
    p.text(
        prompt,
        egui::Align2::CENTER_CENTER,
        "CLICK TO DEPLOY",
        egui::FontId::proportional(font),
        egui::Color32::from_rgb(6, 29, 25),
    );
    let keys = [
        "WASD move    SHIFT sprint    C crouch    SPACE jump",
        "left mouse fire    right mouse aim    R reload    G grenade",
        "Q graphics    H hide HUD    ESC pause",
    ];
    let bottom = rect.bottom() - PAGE_EDGE;
    p.rect_filled(
        egui::Rect::from_center_size(egui::pos2(c.x, bottom - 60.0), egui::vec2(470.0, 74.0)),
        4.0,
        shade(155),
    );
    // Line by line, so that each is centred.
    for (row, line) in keys.into_iter().enumerate() {
        text(
            &p,
            egui::pos2(c.x, bottom - 80.0 + 20.0 * row as f32),
            egui::Align2::CENTER_CENTER,
            line,
            15.0,
            faded(INK, 0.85),
        );
    }
}

/// What the menus ask for; the game acts on it after the UI is done.
#[derive(Default)]
pub struct Menu {
    pub resume: bool,
    pub restart: bool,
    pub quality: Option<GraphicsQuality>,
}

fn pause(ui: &egui::Context, s: &mut Session, current: Option<GraphicsQuality>, menu: &mut Menu) {
    let p = ui.layer_painter(egui::LayerId::background());
    p.rect_filled(ui.content_rect(), 0.0, shade(110));
    egui::Window::new("Paused")
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .collapsible(false)
        .resizable(false)
        .show(ui, |ui| {
            ui.set_min_width(320.0);
            ui.vertical_centered(|ui| {
                menu.resume |= ui.button("Resume").clicked();
                menu.restart |= ui.button("Restart").clicked();
            });
            ui.separator();
            ui.label("Graphics");
            ui.horizontal(|ui| {
                for q in GraphicsQuality::ALL {
                    if ui.selectable_label(current == Some(q), q.name()).clicked() {
                        menu.quality = Some(q);
                    }
                }
            });
            ui.small("Plant density and texture size keep the tier the game started with.");
            ui.separator();
            let mut speed = s.sensitivity / 0.0022;
            if ui
                .add(egui::Slider::new(&mut speed, 0.2..=3.0).text("mouse speed"))
                .changed()
            {
                s.sensitivity = speed * 0.0022;
            }
        });
}

fn dead(ui: &egui::Context, s: &Session) {
    let rect = ui.content_rect();
    let p = ui.layer_painter(egui::LayerId::background());
    p.rect_filled(rect, 0.0, shade(120));
    vignette(&p, rect, 0.9);
    let c = rect.center();
    text(
        &p,
        c - egui::vec2(0.0, 50.0),
        egui::Align2::CENTER_CENTER,
        "SIGNAL LOST",
        64.0,
        WARN,
    );
    text(
        &p,
        c + egui::vec2(0.0, 16.0),
        egui::Align2::CENTER_CENTER,
        format!("wave {}    {} destroyed    {} points", s.horde.wave, s.kills, s.score),
        20.0,
        INK,
    );
    text(
        &p,
        c + egui::vec2(0.0, 66.0),
        egui::Align2::CENTER_CENTER,
        "press R to deploy again",
        18.0,
        ACCENT,
    );
}

fn loading(ui: &egui::Context, time: f32) {
    let rect = ui.content_rect();
    let p = ui.layer_painter(egui::LayerId::background());
    p.rect_filled(rect, 0.0, egui::Color32::from_rgb(6, 12, 9));
    let c = rect.center();
    text(
        &p,
        c - egui::vec2(0.0, 30.0),
        egui::Align2::CENTER_CENTER,
        "OVERGROWTH",
        44.0,
        INK,
    );
    let dots = ".".repeat(1 + (time * 3.0) as usize % 3);
    text(
        &p,
        c + egui::vec2(0.0, 26.0),
        egui::Align2::CENTER_CENTER,
        format!("growing the jungle{dots}"),
        18.0,
        ACCENT,
    );
}

pub fn hud(ui: &egui::Context, ctx: &mut SystemCtx) {
    let (time, quality, posed) = {
        let game = ctx.resources.expect::<Game>();
        (game.time, game.quality, game.posing())
    };
    // Pictures of the viewpoints stay clean.
    if posed {
        return;
    }
    let Some(mut s) = ctx.resources.remove::<Session>() else {
        loading(ui, time);
        return;
    };
    let mut menu = Menu::default();
    // H hides the marks of play; the cards stay.
    match s.mode {
        Mode::Title => title(ui, time),
        Mode::Playing if s.hud => play_marks(ui, &s),
        Mode::Playing => {}
        Mode::Paused => pause(ui, &mut s, quality, &mut menu),
        Mode::Dead => dead(ui, &s),
    }
    ctx.resources.insert(s);
    ctx.resources.insert(menu);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bearings_are_clockwise_from_ahead() {
        // Looking north: east is to the right, south behind.
        assert!(bearing(0.0, Vec3::NEG_Z).abs() < 1e-4);
        assert!((bearing(0.0, Vec3::X) - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
        // Turned left (yaw +90 degrees, looking west): north is to the right.
        assert!((bearing(std::f32::consts::FRAC_PI_2, Vec3::NEG_Z) - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
    }
}
