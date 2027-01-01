//! A game's end credits, also usable from Settings → About.
//! Copyright 2027 SpaceCorps. SPDX-License-Identifier: Apache-2.0.
//! Source: SpaceCorps/Space3d, src/crates/space3d-ui-theme/src/credits.rs.
//! Keep this file self-contained for games pinned to older SDKs.
use super::egui;
use egui::{Color32, RichText};

/// Public handles and representative work, in the same order as [`Labels::roles`].
pub const ENGINE: [&str; 6] = [
    "Mikael Rinne · rorychatt",
    "moelsaka01",
    "Sgmat09",
    "Diana H. · mirukurun",
    "verifier",
    "Claude · OpenAI Codex · Dependabot · GitHub Actions",
];

/// Translatable captions. Names are always displayed as supplied.
#[derive(Clone, Copy)]
pub struct Labels<'a> {
    /// Pause, resume, replay and dismiss.
    pub controls: [&'a str; 4],
    /// What each entry in [`ENGINE`] worked on.
    pub roles: [&'a str; ENGINE.len()],
    /// Heading for additional acknowledgements.
    pub thanks: &'a str,
    /// Closing line.
    pub ending: &'a str,
}

impl Default for Labels<'_> {
    fn default() -> Self {
        Self {
            controls: ["Pause", "Resume", "Replay", "Close"],
            roles: [
                "Engine, rendering and tools",
                "City and Dubai demos, graphics performance",
                "Shield demo",
                "Website branding",
                "HDR documentation",
                "Development tools and automation",
            ],
            thanks: "Special Thanks",
            ending: "Thank you for playing!",
        }
    }
}

/// Borrowed for one frame. Call [`Self::show`] every frame the menu is drawn.
pub struct Roll<'a> {
    /// Game title.
    pub title: &'a str,
    /// Name and contribution.
    pub team: &'a [(&'a str, &'a str)],
    /// Further names and contributions, e.g. playtesters.
    pub thanks: &'a [(&'a str, &'a str)],
    /// Optional thank-you line followed by public display names.
    pub supporters: Option<(&'a str, &'a [String])>,
    /// Localize with the game's own strings.
    pub labels: Labels<'a>,
}

#[derive(Default, Clone, Copy)]
struct Playback {
    offset: f32,
    paused: bool,
    ended: bool,
    frame: u64,
}

impl<'a> Roll<'a> {
    /// A game team, engine contributors and a closing thank-you.
    pub fn new(title: &'a str, team: &'a [(&'a str, &'a str)]) -> Self {
        Self {
            title,
            team,
            thanks: &[],
            supporters: None,
            labels: Labels::default(),
        }
    }

    /// Pass a button's clicked response or the transition into an ending as `start`.
    /// Returns true while open. Scrolling by hand pauses the roll.
    pub fn show(&self, ctx: &egui::Context, start: bool) -> bool {
        let id = egui::Id::unique("space3d.credits");
        // Space3D drives begin_pass/end_pass directly, outside Context::run_ui.
        let frame = ctx.cumulative_pass_nr();
        let mut state = if start {
            Playback::default()
        } else if let Some(s) = ctx
            .data(|d| d.get_temp::<Playback>(id))
            .filter(|s| frame <= s.frame + 1)
        {
            s
        } else {
            return false;
        };
        let dt = if state.frame == frame {
            0.0
        } else {
            ctx.input(|i| i.stable_dt.min(0.1))
        };
        state.frame = frame;
        let size = ctx.content_rect().size();
        let panel = egui::Frame::new()
            .fill(Color32::from_rgb(12, 19, 32))
            .corner_radius(12.0)
            .inner_margin(14);
        let modal = egui::Modal::new(id).frame(panel).show(ctx, |ui| {
            ui.set_width((size.x - 56.0).clamp(120.0, 490.0));
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.visuals_mut().override_text_color = Some(Color32::from_rgb(237, 241, 252));
            let height = (size.y - 120.0).clamp(70.0, 530.0);
            let mut area = egui::ScrollArea::vertical()
                .max_height(height)
                .auto_shrink([false, false]);
            if !state.paused || start {
                area = area.vertical_scroll_offset(state.offset);
            }
            let out = area.show(ui, |ui| {
                ui.vertical_centered(|ui| self.draw(ui, height));
            });
            let max = (out.content_size.y - out.inner_rect.height()).max(0.0);
            let manual = ctx.input(|i| {
                i.pointer
                    .interact_pos()
                    .is_some_and(|p| out.inner_rect.expand(12.0).contains(p))
                    && (i.pointer.any_down()
                        || i.raw.events.iter().any(|e| matches!(e, egui::Event::MouseWheel { .. })))
            });
            // egui snaps offsets to pixels. Preserve subpixel travel between frames so the
            // roll keeps moving at 60 Hz and above, even at one pixel per point.
            if manual || state.paused {
                state.offset = out.state.clamped_offset().y;
            } else {
                state.offset = state.offset.min(max);
            }
            state.ended = max > 0.0 && state.offset >= max - 0.5;
            if manual || state.ended {
                state.paused = true;
            }
            ui.add(
                egui::ProgressBar::new(state.offset / max.max(1.0))
                    .desired_height(2.0)
                    .fill(GOLD),
            );
            let [pause, resume, replay, close] = self.labels.controls;
            let action = if state.ended {
                replay
            } else if state.paused {
                resume
            } else {
                pause
            };
            ui.columns(2, |cols| {
                let button = |ui: &mut egui::Ui, text| {
                    ui.add_sized(
                        [ui.available_width(), 34.0],
                        egui::Button::new(text).fill(Color32::from_rgb(37, 52, 74)),
                    )
                    .clicked()
                };
                if button(&mut cols[0], action) {
                    if state.ended {
                        state.offset = 0.0;
                        state.paused = false;
                    } else {
                        state.paused = !state.paused;
                    }
                }
                button(&mut cols[1], close)
            })
        });
        if modal.inner || modal.should_close() {
            ctx.data_mut(|d| d.remove::<Playback>(id));
            return false;
        }
        if !state.paused {
            state.offset += 26.0 * dt;
            ctx.request_repaint();
        }
        ctx.data_mut(|d| d.insert_temp(id, state));
        true
    }

    fn draw(&self, ui: &mut egui::Ui, height: f32) {
        let heading = |ui: &mut egui::Ui, text: &str| {
            ui.add_space(28.0);
            ui.label(RichText::new(text).size(24.0).strong().color(GOLD));
            ui.add_space(10.0);
        };
        let credit = |ui: &mut egui::Ui, name: &str, role: &str| {
            ui.label(RichText::new(name).size(18.0).strong());
            ui.label(RichText::new(role).size(14.0).color(Color32::from_rgb(167, 193, 221)));
            ui.add_space(12.0);
        };
        ui.add_space(height * 0.15);
        heading(ui, self.title);
        for &(name, role) in self.team {
            credit(ui, name, role);
        }
        heading(ui, "Space3D");
        for (name, role) in ENGINE.into_iter().zip(self.labels.roles) {
            credit(ui, name, role);
        }
        if !self.thanks.is_empty() || self.supporters.is_some() {
            heading(ui, self.labels.thanks);
            for &(name, role) in self.thanks {
                credit(ui, name, role);
            }
            if let Some((line, names)) = self.supporters {
                ui.label(RichText::new(line).size(16.0));
                ui.add_space(12.0);
                for name in names {
                    ui.label(RichText::new(name).size(17.0).color(GOLD));
                }
            }
        }
        ui.add_space(height * 0.20);
        heading(ui, self.labels.ending);
        ui.add_space(height * 0.4);
    }
}

const GOLD: Color32 = Color32::from_rgb(252, 206, 126);
