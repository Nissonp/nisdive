use std::sync::Arc;

use eframe::egui;
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use crate::chords::{chord_to_hotkey, escape_hotkey};
use crate::icon::mark;
use crate::session::{Outcome, Session};

const INK: egui::Color32 = egui::Color32::from_rgb(0x10, 0x20, 0x29);
const INK_RAISED: egui::Color32 = egui::Color32::from_rgb(0x14, 0x3d, 0x4a);
const SAND: egui::Color32 = egui::Color32::from_rgb(0xe2, 0xa8, 0x4a);
const PAPER: egui::Color32 = egui::Color32::from_rgb(0xf6, 0xf1, 0xe7);

pub fn run(session: Session) -> Result<(), String> {
    let (rgba, width, height) = mark();
    let icon = egui::IconData {
        rgba: rgba.clone(),
        width,
        height,
    };
    let viewport = egui::ViewportBuilder::default()
        .with_title("NisDive")
        .with_inner_size([460.0, 320.0])
        .with_min_inner_size([360.0, 220.0])
        .with_always_on_top()
        .with_icon(Arc::new(icon));
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "NisDive",
        options,
        Box::new(move |cc| {
            style_context(&cc.egui_ctx);
            Ok(Box::new(NisDiveApp::new(session, rgba, width, height)))
        }),
    )
    .map_err(|err| format!("The NisDive window did not open: {err}"))
}

struct Hotkeys {
    manager: GlobalHotKeyManager,
    canonical: String,
    show: HotKey,
    show_id: u32,
    escape: HotKey,
    escape_id: u32,
    escape_armed: bool,
    ptt_id: u32,
}

struct NisDiveApp {
    session: Session,
    command: String,
    confirmation: String,
    log: String,
    hotkeys: Option<Hotkeys>,
    tray: Option<TrayIcon>,
    show_menu: MenuId,
    quit_menu: MenuId,
    window_visible: bool,
    focus_command: bool,
    quit: bool,
}

impl NisDiveApp {
    fn new(mut session: Session, rgba: Vec<u8>, width: u32, height: u32) -> Self {
        let mut log = String::new();
        let opening = session.command("status");
        push_log(&mut log, &opening);
        let hotkeys = match bind_hotkeys(&session.state.hotkey) {
            Ok(hotkeys) => Some(hotkeys),
            Err(err) => {
                push_text(&mut log, &err);
                None
            }
        };
        let (tray, show_menu, quit_menu) = match install_tray(&rgba, width, height) {
            Ok(tray) => tray,
            Err(err) => {
                push_text(&mut log, &err);
                (None, MenuId::new("show"), MenuId::new("quit"))
            }
        };
        Self {
            session,
            command: String::new(),
            confirmation: String::new(),
            log,
            hotkeys,
            tray,
            show_menu,
            quit_menu,
            window_visible: true,
            focus_command: true,
            quit: false,
        }
    }

    fn apply(&mut self, ctx: &egui::Context, outcome: Outcome) {
        push_log(&mut self.log, &outcome);
        if outcome.quit {
            self.quit = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        self.sync_hotkey();
        self.sync_window(ctx);
    }

    fn sync_hotkey(&mut self) {
        let Some(hotkeys) = self.hotkeys.as_mut() else {
            return;
        };
        if hotkeys.canonical == self.session.state.hotkey {
            return;
        }
        let next = match chord_to_hotkey(&self.session.state.hotkey) {
            Ok(next) => next,
            Err(err) => {
                push_text(&mut self.log, &err);
                return;
            }
        };
        let previous = hotkeys.show;
        let _ = hotkeys.manager.unregister(previous);
        if let Err(err) = hotkeys.manager.register(next) {
            let _ = hotkeys.manager.register(previous);
            push_text(
                &mut self.log,
                &format!("Could not register {}: {err}", self.session.state.hotkey),
            );
            hotkeys.canonical = self.session.state.hotkey.clone();
            return;
        }
        hotkeys.show = next;
        hotkeys.show_id = next.id();
        hotkeys.canonical = self.session.state.hotkey.clone();
    }

    fn sync_escape(&mut self) {
        let Some(hotkeys) = self.hotkeys.as_mut() else {
            return;
        };
        let want = self.session.state.escape_is_captured();
        if want && !hotkeys.escape_armed {
            if hotkeys.manager.register(hotkeys.escape).is_ok() {
                hotkeys.escape_armed = true;
            }
        } else if !want && hotkeys.escape_armed {
            let _ = hotkeys.manager.unregister(hotkeys.escape);
            hotkeys.escape_armed = false;
        }
    }

    fn sync_window(&mut self, ctx: &egui::Context) {
        let visible = self.session.state.bar_visible;
        if visible == self.window_visible {
            return;
        }
        self.window_visible = visible;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(visible));
        if visible {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.focus_command = true;
        }
    }

    fn poll_global(&mut self, ctx: &egui::Context) -> bool {
        let mut escaped = false;
        let show_id = self.hotkeys.as_ref().map(|hotkeys| hotkeys.show_id);
        let escape_id = self.hotkeys.as_ref().map(|hotkeys| hotkeys.escape_id);
        let escape_armed = self
            .hotkeys
            .as_ref()
            .map(|hotkeys| hotkeys.escape_armed)
            .unwrap_or(false);
        let ptt_id = self.hotkeys.as_ref().map(|hotkeys| hotkeys.ptt_id);
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if Some(event.id) == ptt_id && ptt_id != Some(0) {
                let outcome = if event.state == HotKeyState::Pressed {
                    self.session.talk_down()
                } else {
                    self.session.talk_up()
                };
                self.apply(ctx, outcome);
                continue;
            }
            if event.state != HotKeyState::Pressed {
                continue;
            }
            if Some(event.id) == show_id {
                let outcome = self.session.toggle();
                self.apply(ctx, outcome);
            } else if Some(event.id) == escape_id && escape_armed {
                let outcome = self.session.escape();
                self.apply(ctx, outcome);
                escaped = true;
            }
        }
        escaped
    }

    fn poll_tray(&mut self, ctx: &egui::Context) {
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == self.show_menu {
                if !self.session.state.bar_visible {
                    let outcome = self.session.toggle();
                    self.apply(ctx, outcome);
                }
                self.session.state.bar_visible = true;
                self.window_visible = false;
                self.sync_window(ctx);
            } else if event.id == self.quit_menu {
                let outcome = self.session.command("quit");
                self.apply(ctx, outcome);
            }
        }
    }
}

impl eframe::App for NisDiveApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        INK.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Keep the dark, high-contrast style even when Windows uses the light theme.
        if ctx.theme() != egui::Theme::Dark {
            ctx.set_theme(egui::Theme::Dark);
        }
        style_context(ctx);
        let _keep_tray = self.tray.is_some();
        if self.quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        pump_tray();
        let poll = if self.session.hands_free_on() { 40 } else { 80 };
        ctx.request_repaint_after(std::time::Duration::from_millis(poll));
        self.sync_escape();
        let escaped = self.poll_global(ctx);
        self.poll_tray(ctx);
        if let Some(outcome) = self.session.hands_free_tick() {
            self.apply(ctx, outcome);
        }
        if self.session.state.escape_is_captured()
            && !escaped
            && ctx.input(|input| input.key_pressed(egui::Key::Escape))
        {
            let outcome = self.session.escape();
            self.apply(ctx, outcome);
        }
        if ctx.input(|input| input.viewport().close_requested()) && !self.quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.session.state.bar_visible = false;
            self.sync_window(ctx);
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("NisDive")
                        .size(22.0)
                        .strong()
                        .color(SAND),
                );
                ui.label(
                    egui::RichText::new(format!(
                        "{}   ·   {}",
                        self.session.state.lane, self.session.state.hotkey
                    ))
                    .color(PAPER),
                );
            });
            ui.label(
                egui::RichText::new(
                    "Local commands, microphone, and guide overlay. Esc stops speech, recording, and the overlay.",
                )
                .color(PAPER)
                .size(13.0),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let on = self.session.hands_free_on();
                let text = egui::RichText::new(if on {
                    "Hands-Free: ON"
                } else {
                    "Hands-Free: OFF"
                })
                .size(16.0)
                .strong()
                .color(if on { INK } else { PAPER });
                let button = egui::Button::new(text)
                    .fill(if on { SAND } else { INK_RAISED })
                    .min_size(egui::vec2(170.0, 32.0));
                if ui
                    .add(button)
                    .on_hover_text(
                        "Just talk: NisDive listens, answers out loud, and listens again. The microphone pauses while NisDive speaks. Esc turns it off.",
                    )
                    .clicked()
                {
                    let line = if on { "handsfree off" } else { "handsfree on" };
                    let outcome = self.session.command(line);
                    self.apply(ctx, outcome);
                }
                if on {
                    let mic = self
                        .session
                        .microphone_name()
                        .unwrap_or("Windows default microphone")
                        .to_string();
                    ui.label(
                        egui::RichText::new(format!(
                            "{}
Mic: {mic}",
                            self.session.hands_free_status().label()
                        ))
                        .color(SAND)
                        .size(12.0),
                    );
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let label = if self.session.state.listening {
                    "Stop"
                } else {
                    "Talk"
                };
                if ui.button(label).clicked() {
                    let outcome = self.session.talk_toggle();
                    self.apply(ctx, outcome);
                }
                ui.label(
                    egui::RichText::new("Ctrl+Shift+Space holds the microphone. Esc stops it.")
                        .color(PAPER)
                        .size(12.0),
                );
            });
            ui.add_space(4.0);
            let command = egui::TextEdit::singleline(&mut self.command)
                .hint_text("status, voice, guide, skill, scroll, help")
                .desired_width(f32::INFINITY)
                .show(ui);
            if self.focus_command {
                command.response.request_focus();
                self.focus_command = false;
            }
            if command.response.lost_focus()
                && ui.input(|input| input.key_pressed(egui::Key::Enter))
            {
                let line = std::mem::take(&mut self.command);
                let outcome = self.session.command(&line);
                self.apply(ctx, outcome);
                self.focus_command = true;
            }
            if self.session.state.pending.is_some() {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(
                        "Physical confirmation. Voice and the command line cannot approve this.",
                    )
                    .color(SAND),
                );
                if let Some(pending) = &self.session.state.pending {
                    ui.label(
                        egui::RichText::new(&pending.display_token)
                            .size(28.0)
                            .strong()
                            .color(SAND),
                    );
                }
                let confirm = egui::TextEdit::singleline(&mut self.confirmation)
                    .hint_text("Type the code")
                    .desired_width(160.0)
                    .show(ui);
                if confirm.response.lost_focus()
                    && ui.input(|input| input.key_pressed(egui::Key::Enter))
                {
                    let token = std::mem::take(&mut self.confirmation);
                    let outcome = self.session.token(&token);
                    self.apply(ctx, outcome);
                }
            }
            ui.add_space(8.0);
            egui::ScrollArea::vertical()
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(&self.log).color(PAPER).monospace());
                });
        });
    }
}

fn bind_hotkeys(canonical: &str) -> Result<Hotkeys, String> {
    let manager =
        GlobalHotKeyManager::new().map_err(|err| format!("Global hotkey is unavailable: {err}"))?;
    let show = chord_to_hotkey(canonical)?;
    manager
        .register(show)
        .map_err(|err| format!("Could not register {canonical}: {err}"))?;
    let escape = escape_hotkey();
    let mut escape_armed = false;
    if manager.register(escape).is_ok() {
        escape_armed = true;
    }
    let ptt = chord_to_hotkey("ctrl+shift+space")?;
    let mut ptt_id = 0;
    if manager.register(ptt).is_ok() {
        ptt_id = ptt.id();
    }
    Ok(Hotkeys {
        manager,
        canonical: canonical.to_string(),
        show_id: show.id(),
        show,
        escape_id: escape.id(),
        escape,
        escape_armed,
        ptt_id,
    })
}

fn install_tray(
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Result<(Option<TrayIcon>, MenuId, MenuId), String> {
    init_platform()?;
    let icon = Icon::from_rgba(rgba.to_vec(), width, height)
        .map_err(|err| format!("Could not build the tray icon: {err}"))?;
    let show = MenuItem::with_id("nisdive-show", "Show NisDive", true, None);
    let quit = MenuItem::with_id("nisdive-quit", "Quit", true, None);
    let show_id = show.id().clone();
    let quit_id = quit.id().clone();
    let menu = Menu::new();
    menu.append(&show)
        .map_err(|err| format!("Could not build the tray menu: {err}"))?;
    menu.append(&quit)
        .map_err(|err| format!("Could not build the tray menu: {err}"))?;
    let tray = TrayIconBuilder::new()
        .with_tooltip("NisDive")
        .with_title("NisDive")
        .with_icon(icon)
        .with_menu(Box::new(menu))
        .build()
        .map_err(|err| format!("Could not show the NisDive tray icon: {err}"))?;
    Ok((Some(tray), show_id, quit_id))
}

fn style_context(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = INK;
    visuals.window_fill = INK;
    visuals.extreme_bg_color = egui::Color32::from_rgb(0x0c, 0x18, 0x20);
    visuals.faint_bg_color = INK_RAISED;
    visuals.override_text_color = Some(PAPER);
    visuals.selection.bg_fill = SAND;
    visuals.selection.stroke.color = INK;
    visuals.hyperlink_color = SAND;
    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
    ] {
        widget.bg_fill = INK_RAISED;
        widget.fg_stroke.color = PAPER;
    }
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(0x1c, 0x56, 0x68);
    visuals.widgets.hovered.fg_stroke.color = PAPER;
    visuals.widgets.active.bg_fill = SAND;
    visuals.widgets.active.fg_stroke.color = INK;
    ctx.set_visuals(visuals);
}

fn push_log(log: &mut String, outcome: &Outcome) {
    push_text(log, &outcome.text);
}

fn push_text(log: &mut String, text: &str) {
    if text.is_empty() {
        return;
    }
    if !log.is_empty() {
        log.push_str("\n\n");
    }
    log.push_str(text);
    let max = 12_000;
    if log.len() > max {
        let mut cut = log.len() - max;
        while cut < log.len() && !log.is_char_boundary(cut) {
            cut += 1;
        }
        log.replace_range(..cut, "");
    }
}

#[cfg(target_os = "linux")]
fn init_platform() -> Result<(), String> {
    gtk::init().map_err(|err| format!("GTK did not start: {err}"))?;
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn init_platform() -> Result<(), String> {
    Ok(())
}

#[cfg(target_os = "linux")]
fn pump_tray() {
    for _ in 0..8 {
        if !gtk::events_pending() {
            break;
        }
        gtk::main_iteration_do(false);
    }
}

#[cfg(not(target_os = "linux"))]
fn pump_tray() {}
