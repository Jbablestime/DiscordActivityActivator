#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod games;

use eframe::egui;
use games::{ActiveProcess, GameEntry};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

fn main() -> eframe::Result<()> {
    if std::env::var_os(games::STUB_ENV).is_some() {
        games::run_stub_forever();
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([500.0, 600.0])
            .with_min_inner_size([380.0, 420.0]),
        ..Default::default()
    };

    eframe::run_native(
        "GamePlayer — Discord Activity Mimic",
        options,
        Box::new(|cc| Ok(Box::new(GamePlayerApp::new(&cc.egui_ctx)))),
    )
}

struct GamePlayerApp {
    games: Vec<GameEntry>,
    filtered: Vec<usize>,
    query: String,
    custom_exe: String,
    custom_title: String,
    active: Option<ActiveProcess>,
    error: Option<String>,
    fetching: bool,
    fetch_rx: Option<Receiver<Result<Vec<GameEntry>, String>>>,
    browse_rx: Option<Receiver<Option<PathBuf>>>,
    focused_search: bool,
}

impl GamePlayerApp {
    fn new(ctx: &egui::Context) -> Self {
        let mut app = Self {
            games: Vec::new(),
            filtered: Vec::new(),
            query: String::new(),
            custom_exe: String::new(),
            custom_title: String::new(),
            active: None,
            error: None,
            fetching: false,
            fetch_rx: None,
            browse_rx: None,
            focused_search: false,
        };

        match games::load_cached_games() {
            Ok(Some(cached)) => {
                app.games = cached;
                app.refilter();
            }
            Ok(None) => app.start_refresh(ctx),
            Err(err) => {
                app.error = Some(err);
                app.start_refresh(ctx);
            }
        }
        app
    }

    fn start_refresh(&mut self, ctx: &egui::Context) {
        if self.fetching {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.fetching = true;
        self.fetch_rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(games::fetch_and_cache_games());
            ctx.request_repaint();
        });
    }

    fn refilter(&mut self) {
        let terms: Vec<String> = self
            .query
            .split_whitespace()
            .map(|s| s.to_ascii_lowercase())
            .collect();
        self.filtered = self
            .games
            .iter()
            .enumerate()
            .filter_map(|(idx, g)| (terms.is_empty() || g.matches(&terms)).then_some(idx))
            .collect();
    }

    fn play_index(&mut self, idx: usize) {
        self.stop_active();
        match games::start_game(&self.games[idx]) {
            Ok(proc) => {
                self.error = None;
                self.active = Some(proc);
            }
            Err(err) => self.error = Some(err),
        }
    }

    fn play_custom(&mut self) {
        self.stop_active();
        match games::start_custom_exe(&self.custom_exe, &self.custom_title) {
            Ok(proc) => {
                self.error = None;
                self.active = Some(proc);
            }
            Err(err) => self.error = Some(err),
        }
    }

    fn start_browse(&mut self, ctx: &egui::Context) {
        if self.browse_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        self.browse_rx = Some(rx);
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title("Select executable to mimic")
                .add_filter("Windows Executables", &["exe"])
                .pick_file();
            let _ = tx.send(picked);
            ctx.request_repaint();
        });
    }

    fn stop_active(&mut self) {
        if let Some(mut proc) = self.active.take() {
            proc.stop();
        }
    }
}

impl eframe::App for GamePlayerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if let Some(rx) = &self.fetch_rx
            && let Ok(result) = rx.try_recv()
        {
            self.fetching = false;
            self.fetch_rx = None;
            match result {
                Ok(games) => {
                    self.error = None;
                    self.games = games;
                    self.refilter();
                }
                Err(err) => self.error = Some(err),
            }
        }

        if let Some(rx) = &self.browse_rx
            && let Ok(picked) = rx.try_recv()
        {
            self.browse_rx = None;
            if let Some(path) = picked {
                match games::custom_exe_from_path(&path) {
                    Some(rel) => {
                        self.error = None;
                        self.custom_exe = rel;
                    }
                    None => {
                        self.error =
                            Some("Selected filename contains unsupported characters.".to_owned());
                    }
                }
            }
        }

        if let Some(proc) = &mut self.active {
            if !proc.is_running() {
                self.error = Some(format!("{} stopped unexpectedly.", proc.exe.display()));
                self.active = None;
            } else {
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            }
        }

        egui::CentralPanel::default().show(ui, |ui| {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some(proc) = &self.active {
                    let secs = proc.started_at.elapsed().as_secs();
                    let time = format!("{:02}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60);
                    let mut stop_clicked = false;
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.strong(format!("Playing: {}", proc.game_name));
                            ui.small(format!("{}  •  {}", proc.exe.display(), time));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            stop_clicked = ui.button("Stop").clicked();
                        });
                    });
                    if stop_clicked {
                        self.stop_active();
                    }
                } else {
                    ui.label("Idle — pick any Discord detectable game below.");
                }
            });

            ui.add_space(6.0);

            let mut refresh_clicked = false;
            let mut query_changed = false;
            ui.horizontal(|ui| {
                let refresh_label = if self.fetching { "Loading..." } else { "Refresh" };
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    refresh_clicked = ui
                        .add_enabled(!self.fetching, egui::Button::new(refresh_label))
                        .clicked();
                    let resp = ui.add_sized(
                        [ui.available_width(), ui.spacing().interact_size.y],
                        egui::TextEdit::singleline(&mut self.query)
                            .hint_text("Search games or .exe name..."),
                    );
                    if !self.focused_search {
                        resp.request_focus();
                        self.focused_search = true;
                    }
                    query_changed = resp.changed();
                });
            });
            if refresh_clicked {
                self.start_refresh(ui.ctx());
            }
            if query_changed {
                self.refilter();
            }

            ui.add_space(4.0);
            let mut play_custom = false;
            let mut browse_clicked = false;
            ui.horizontal(|ui| {
                ui.label("Custom:");
                let can_play_custom = !self.custom_exe.trim().is_empty();
                let browsing = self.browse_rx.is_some();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    play_custom = ui
                        .add_enabled(can_play_custom, egui::Button::new("Play"))
                        .clicked();
                    browse_clicked = ui
                        .add_enabled(!browsing, egui::Button::new("Browse..."))
                        .on_hover_text("Pick an .exe file via Windows Explorer")
                        .clicked();
                    let title_resp = ui.add(
                        egui::TextEdit::singleline(&mut self.custom_title)
                            .hint_text("Title (optional)")
                            .desired_width(95.0),
                    );
                    let exe_resp = ui.add_sized(
                        [ui.available_width(), ui.spacing().interact_size.y],
                        egui::TextEdit::singleline(&mut self.custom_exe)
                            .hint_text("e.g. WARDOGS.exe or bin/game.exe"),
                    );
                    let enter_pressed = ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if can_play_custom
                        && enter_pressed
                        && (exe_resp.lost_focus() || title_resp.lost_focus())
                    {
                        play_custom = true;
                    }
                });
            });
            if browse_clicked {
                self.start_browse(ui.ctx());
            }
            if play_custom {
                self.play_custom();
            }

            if let Some(err) = self.error.clone() {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.colored_label(egui::Color32::from_rgb(235, 100, 100), err);
                    if ui.small_button("x").clicked() {
                        self.error = None;
                    }
                });
            }

            ui.add_space(4.0);
            ui.small(format!(
                "Showing {} of {} Windows games",
                self.filtered.len(),
                self.games.len()
            ));
            ui.separator();

            let row_height = ui
                .spacing()
                .interact_size
                .y
                .max(ui.text_style_height(&egui::TextStyle::Body))
                + 8.0;
            let mut action: Option<(bool, usize)> = None;
            let active_target = self.active.as_ref().map(|a| (a.app_id.as_str(), &a.exe));

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show_rows(ui, row_height, self.filtered.len(), |ui, range| {
                    for row in range {
                        let idx = self.filtered[row];
                        let game = &mut self.games[idx];
                        let is_active =
                            active_target == Some((game.id.as_str(), game.current_exe()));
                        let multi_exe = game.exes.len() > 1;
                        let current_exe = game.current_exe().display();
                        let game_name = game.name.clone();
                        let exe_count = game.exes.len();
                        let exe_pos = game.selected_exe + 1;

                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), row_height),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let btn_text = if is_active { "Stop" } else { "Play" };
                                        if ui.button(btn_text).clicked() {
                                            action = Some((is_active, idx));
                                        }
                                        if multi_exe {
                                            let label = format!("[{exe_pos}/{exe_count}] {current_exe}");
                                            if ui
                                                .small_button(label)
                                                .on_hover_text("Click to cycle Windows executable")
                                                .clicked()
                                            {
                                                game.selected_exe = (game.selected_exe + 1) % exe_count;
                                            }
                                        } else {
                                            ui.weak(&current_exe);
                                        }
                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.add(egui::Label::new(game_name).truncate());
                                            },
                                        );
                                    },
                                );
                            },
                        );
                    }
                });

            if let Some((was_active, idx)) = action {
                if was_active {
                    self.stop_active();
                } else {
                    self.play_index(idx);
                }
            }
        });
    }
}
