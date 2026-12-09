use eframe::egui::{self, Color32, RichText, Rounding, Stroke, TextureHandle, Vec2};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const COMPANION_PORT: u16 = 27183;

#[derive(Clone, Debug)]
struct AndroidApp {
    package: String,
    activity: String,
    label: String,
    icon_png: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
struct PhoneNotification {
    package: String,
    title: String,
    text: String,
    time: String,
}

struct RunningApp {
    package: String,
    label: String,
    child: Child,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    None,
    Drawer,
    Notifications,
    QuickSettings,
    Media,
    Settings,
    Macro,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InputMode {
    Uhid,
    Sdk,
    Disabled,
}

impl InputMode {
    fn label(self) -> &'static str {
        match self {
            Self::Uhid => "UHID (fisik)",
            Self::Sdk => "SDK Android",
            Self::Disabled => "Mati",
        }
    }
    fn value(self) -> &'static str {
        match self {
            Self::Uhid => "uhid",
            Self::Sdk => "sdk",
            Self::Disabled => "disabled",
        }
    }
}

struct DexApp {
    devices: Vec<String>,
    serial: Option<String>,
    model: String,
    battery: Option<u8>,
    apps: Vec<AndroidApp>,
    notifications: Vec<PhoneNotification>,
    companion_ok: bool,
    search: String,
    panel: Panel,
    status: String,
    running: Vec<RunningApp>,
    textures: HashMap<String, TextureHandle>,
    last_refresh: Instant,
    wifi_address: String,
    pair_address: String,
    pair_code: String,
    resolution_index: usize,
    dpi: u32,
    fullscreen: bool,
    audio: bool,
    keyboard_mode: InputMode,
    mouse_mode: InputMode,
    wifi_on: Option<bool>,
    bluetooth_on: Option<bool>,
    airplane_on: Option<bool>,
    brightness: u32,
    volume: u32,
    macro_name: String,
    macro_steps: Vec<String>,
    macro_profiles: Vec<(String, Vec<String>)>,
    macro_kind: String,
    macro_x: i32,
    macro_y: i32,
    macro_x2: i32,
    macro_y2: i32,
    macro_value: String,
}

impl DexApp {
    fn new() -> Self {
        let mut app = Self {
            devices: Vec::new(),
            serial: None,
            model: "Android".to_owned(),
            battery: None,
            apps: Vec::new(),
            notifications: Vec::new(),
            companion_ok: false,
            search: String::new(),
            panel: Panel::None,
            status: "Mencari HP lewat ADB...".to_owned(),
            running: Vec::new(),
            textures: HashMap::new(),
            last_refresh: Instant::now(),
            wifi_address: String::new(),
            pair_address: String::new(),
            pair_code: String::new(),
            resolution_index: 1,
            dpi: 200,
            fullscreen: false,
            audio: true,
            keyboard_mode: InputMode::Uhid,
            mouse_mode: InputMode::Uhid,
            wifi_on: None,
            bluetooth_on: None,
            airplane_on: None,
            brightness: 128,
            volume: 8,
            macro_name: "Profil 1".to_owned(),
            macro_steps: Vec::new(),
            macro_profiles: load_macro_profiles(),
            macro_kind: "tap".to_owned(),
            macro_x: 540,
            macro_y: 1200,
            macro_x2: 540,
            macro_y2: 600,
            macro_value: "KEYCODE_SPACE".to_owned(),
        };
        app.refresh_devices();
        app.refresh();
        app
    }

    fn refresh_devices(&mut self) {
        let output = command_output("adb", &["devices"]).unwrap_or_default();
        self.devices = parse_devices(&output);
        if let Ok(serial) = std::env::var("ORENDEX_SERIAL") {
            if self.devices.iter().any(|d| d == &serial) {
                self.serial = Some(serial);
            }
        }
        if self.serial.as_ref().is_none_or(|s| !self.devices.contains(s)) {
            self.serial = self.devices.first().cloned();
        }
    }

    fn refresh(&mut self) {
        self.last_refresh = Instant::now();
        self.refresh_devices();
        let Some(serial) = self.serial.clone() else {
            self.apps.clear();
            self.notifications.clear();
            self.battery = None;
            self.companion_ok = false;
            self.status = "HP belum terbaca ADB. Sambungkan kabel/Wi-Fi dan aktifkan USB debugging.".to_owned();
            return;
        };
        self.model = adb_shell(&serial, &["getprop", "ro.product.model"])
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Android".to_owned());
        self.refresh_battery();
        self.refresh_quick_status();

        let _ = command_output(
            "adb",
            &[
                "-s",
                &serial,
                "forward",
                &format!("tcp:{COMPANION_PORT}"),
                &format!("tcp:{COMPANION_PORT}"),
            ],
        );
        self.companion_ok = companion_get("/health").is_some_and(|body| body.trim() == "ok");
        if self.companion_ok {
            if let Some(body) = companion_get("/apps") {
                let apps = parse_companion_apps(&body);
                if !apps.is_empty() {
                    self.apps = apps;
                }
            }
            if let Some(body) = companion_get("/notifications") {
                self.notifications = parse_notifications(&body);
            }
        }
        if self.apps.is_empty() || !self.companion_ok {
            let output = adb_shell(
                &serial,
                &[
                    "cmd",
                    "package",
                    "query-activities",
                    "--brief",
                    "-a",
                    "android.intent.action.MAIN",
                    "-c",
                    "android.intent.category.LAUNCHER",
                ],
            )
            .unwrap_or_default();
            let fallback = parse_apps(&output);
            if !fallback.is_empty() {
                self.apps = fallback;
            }
        }
        self.status = format!(
            "{} tersambung • {} aplikasi • companion {}",
            self.model,
            self.apps.len(),
            if self.companion_ok { "aktif" } else { "belum aktif" }
        );
    }

    fn refresh_battery(&mut self) {
        let Some(serial) = self.serial.clone() else { return };
        let output = adb_shell(&serial, &["dumpsys", "battery"]).unwrap_or_default();
        self.battery = output.lines().find_map(|line| {
            line.trim()
                .strip_prefix("level:")
                .and_then(|value| value.trim().parse::<u8>().ok())
        });
    }

    fn refresh_quick_status(&mut self) {
        let Some(serial) = self.serial.clone() else { return };
        self.wifi_on = setting_bool(&serial, "global", "wifi_on");
        self.bluetooth_on = setting_bool(&serial, "global", "bluetooth_on");
        self.airplane_on = setting_bool(&serial, "global", "airplane_mode_on");
        if let Some(value) = adb_shell(&serial, &["settings", "get", "system", "screen_brightness"])
            .and_then(|s| s.trim().parse::<u32>().ok())
        {
            self.brightness = value.min(255);
        }
    }

    fn pinned_apps(&self) -> Vec<AndroidApp> {
        const PINNED: &[&str] = &[
            "com.sec.android.gallery3d",
            "com.sec.android.app.myfiles",
            "com.android.chrome",
            "com.whatsapp",
            "org.telegram.messenger",
            "com.google.android.youtube",
            "com.spotify.music",
            "com.android.vending",
            "com.android.settings",
        ];
        PINNED
            .iter()
            .filter_map(|package| self.apps.iter().find(|app| app.package == *package).cloned())
            .collect()
    }

    fn resolution(&self) -> (u32, u32) {
        [(1280, 720), (1280, 800), (1600, 900), (1920, 1080)][self.resolution_index.min(3)]
    }

    fn scrcpy_args(&self, serial: &str, title: &str, app: Option<&AndroidApp>, virtual_display: bool) -> Vec<String> {
        let mut args = vec!["-s".to_owned(), serial.to_owned()];
        if virtual_display {
            let (w, h) = self.resolution();
            args.push(format!("--new-display={w}x{h}/{}", self.dpi));
        }
        if let Some(app) = app {
            args.push(format!("--start-app={}", app.package));
        }
        args.push(format!("--keyboard={}", self.keyboard_mode.value()));
        args.push(format!("--mouse={}", self.mouse_mode.value()));
        if !self.audio {
            args.push("--no-audio".to_owned());
        }
        if self.fullscreen {
            args.push("--fullscreen".to_owned());
        }
        args.extend([
            "--stay-awake".to_owned(),
            "--window-title".to_owned(),
            title.to_owned(),
        ]);
        args
    }

    fn spawn_scrcpy(&mut self, key: &str, label: &str, app: Option<&AndroidApp>, virtual_display: bool) {
        if self.running.iter().any(|running| running.package == key) {
            self.status = format!("{label} sudah jalan");
            return;
        }
        let Some(serial) = self.serial.clone() else {
            self.status = "HP belum tersambung".to_owned();
            return;
        };
        let title = format!("OrenDex - {label}");
        let args = self.scrcpy_args(&serial, &title, app, virtual_display);
        match Command::new("scrcpy")
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => {
                self.status = format!("Membuka {label}...");
                self.running.push(RunningApp {
                    package: key.to_owned(),
                    label: label.to_owned(),
                    child,
                });
            }
            Err(error) => self.status = format!("Gagal membuka {label}: {error}"),
        }
    }

    fn launch_app(&mut self, app: &AndroidApp) {
        self.spawn_scrcpy(&app.package.clone(), &app.label.clone(), Some(app), true);
    }

    fn adb_spawn(&mut self, args: Vec<String>, message: &str) {
        match Command::new("adb")
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(_) => self.status = message.to_owned(),
            Err(error) => self.status = format!("Perintah ADB gagal: {error}"),
        }
    }

    fn shell_spawn(&mut self, shell_args: &[&str], message: &str) {
        let Some(serial) = self.serial.clone() else {
            self.status = "HP belum tersambung".to_owned();
            return;
        };
        let mut args = vec!["-s".to_owned(), serial, "shell".to_owned()];
        args.extend(shell_args.iter().map(|s| s.to_string()));
        self.adb_spawn(args, message);
    }

    fn keyevent(&mut self, code: &str) {
        self.shell_spawn(&["input", "keyevent", code], &format!("Tombol {code} dikirim"));
    }

    fn prune_running(&mut self) {
        self.running.retain_mut(|running| match running.child.try_wait() {
            Ok(Some(_)) => false,
            Ok(None) => true,
            Err(_) => false,
        });
    }

    fn ensure_textures(&mut self, ctx: &egui::Context) {
        for app in &self.apps {
            if self.textures.contains_key(&app.package) {
                continue;
            }
            let Some(png) = &app.icon_png else { continue };
            let Ok(image) = image::load_from_memory(png) else { continue };
            let rgba = image.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            if size[0] == 0 || size[1] == 0 {
                continue;
            }
            let color = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            let texture = ctx.load_texture(format!("icon-{}", app.package), color, egui::TextureOptions::LINEAR);
            self.textures.insert(app.package.clone(), texture);
        }
    }
}

#[derive(Clone)]
enum Action {
    Launch(AndroidApp),
    Key(&'static str),
    TogglePanel(Panel),
    Refresh,
    Mirror,
    Desktop,
    SelectDevice(String),
    ConnectWifi,
    PairWifi,
    Media(&'static str),
    Quick(&'static str),
    ApplyBrightness,
    ApplyVolume,
    AddMacroStep,
    ClearMacro,
    SaveMacro,
    LoadMacro(usize),
    RunMacro,
}

impl eframe::App for DexApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.prune_running();
        self.ensure_textures(ctx);
        if self.last_refresh.elapsed() > Duration::from_secs(30) {
            self.last_refresh = Instant::now();
            self.refresh_battery();
        }
        ctx.request_repaint_after(Duration::from_secs(1));

        let pinned = self.pinned_apps();
        let running: Vec<(String, String)> = self
            .running
            .iter()
            .map(|app| (app.package.clone(), app.label.clone()))
            .collect();
        let mut actions: Vec<Action> = Vec::new();

        egui::TopBottomPanel::bottom("taskbar")
            .exact_height(72.0)
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgba_unmultiplied(10, 16, 28, 238))
                    .inner_margin(egui::Margin::symmetric(14.0, 9.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    if ui
                        .add_sized([52.0, 52.0], egui::Button::new(RichText::new("▦").size(25.0)))
                        .on_hover_text("Semua aplikasi")
                        .clicked()
                    {
                        actions.push(Action::TogglePanel(Panel::Drawer));
                    }
                    for (icon, code, tip) in [
                        ("◀", "KEYCODE_BACK", "Back"),
                        ("●", "KEYCODE_HOME", "Home"),
                        ("■", "KEYCODE_APP_SWITCH", "Recents"),
                    ] {
                        if ui.add_sized([42.0, 42.0], egui::Button::new(icon)).on_hover_text(tip).clicked() {
                            actions.push(Action::Key(code));
                        }
                    }
                    ui.separator();
                    for app in &pinned {
                        if app_button(ui, app, self.textures.get(&app.package), 48.0) {
                            actions.push(Action::Launch(app.clone()));
                        }
                    }
                    if !running.is_empty() {
                        ui.separator();
                        for (_, label) in &running {
                            let _ = ui.add_sized([76.0, 42.0], egui::Button::new(label));
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let now = chrono::Local::now();
                        if ui
                            .button(RichText::new(now.format("%H:%M\n%d %b %Y").to_string()).size(14.0))
                            .clicked()
                        {
                            actions.push(Action::TogglePanel(Panel::Notifications));
                        }
                        if ui.button("⚙").on_hover_text("Pengaturan").clicked() {
                            actions.push(Action::TogglePanel(Panel::Settings));
                        }
                        if ui.button("♪").on_hover_text("Media").clicked() {
                            actions.push(Action::TogglePanel(Panel::Media));
                        }
                        if ui
                            .button(format!("🔔 {}", self.notifications.len()))
                            .on_hover_text("Notifikasi")
                            .clicked()
                        {
                            actions.push(Action::TogglePanel(Panel::Notifications));
                        }
                        if ui.button("⌁").on_hover_text("Quick settings").clicked() {
                            actions.push(Action::TogglePanel(Panel::QuickSettings));
                        }
                        if let Some(battery) = self.battery {
                            ui.label(RichText::new(format!("🔋 {battery}%")).color(Color32::WHITE));
                        }
                        ui.label(RichText::new(&self.model).color(Color32::from_rgb(190, 205, 225)));
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(Color32::from_rgb(16, 35, 68)))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                let painter = ui.painter();
                painter.rect_filled(rect, 0.0, Color32::from_rgb(16, 35, 68));
                painter.circle_filled(
                    egui::pos2(rect.right() - 170.0, rect.top() + 120.0),
                    300.0,
                    Color32::from_rgba_unmultiplied(32, 112, 205, 92),
                );
                painter.circle_filled(
                    egui::pos2(rect.left() + 260.0, rect.bottom() - 60.0),
                    360.0,
                    Color32::from_rgba_unmultiplied(124, 58, 237, 72),
                );
                painter.circle_filled(
                    egui::pos2(rect.center().x, rect.center().y),
                    210.0,
                    Color32::from_rgba_unmultiplied(249, 115, 22, 42),
                );

                ui.add_space(24.0);
                ui.horizontal(|ui| {
                    ui.add_space(28.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("OrenDex").size(42.0).strong().color(Color32::WHITE));
                        ui.label(
                            RichText::new("Desktop Android full Rust")
                                .size(17.0)
                                .color(Color32::from_rgb(190, 220, 255)),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                        ui.add_space(24.0);
                        if ui.button("↻ Segarkan").clicked() {
                            actions.push(Action::Refresh);
                        }
                        if ui.button("Desktop virtual").clicked() {
                            actions.push(Action::Desktop);
                        }
                        if ui.button("Mirror HP").clicked() {
                            actions.push(Action::Mirror);
                        }
                        if ui.button("Macro").clicked() {
                            actions.push(Action::TogglePanel(Panel::Macro));
                        }
                    });
                });

                ui.add_space(30.0);
                ui.horizontal_top(|ui| {
                    ui.add_space(28.0);
                    ui.vertical(|ui| {
                        for app in pinned.iter().take(6) {
                            if desktop_icon(ui, app, self.textures.get(&app.package)) {
                                actions.push(Action::Launch(app.clone()));
                            }
                            ui.add_space(10.0);
                        }
                    });
                });

                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        ui.add_space(28.0);
                        ui.label(
                            RichText::new(&self.status)
                                .size(15.0)
                                .color(Color32::from_rgb(205, 225, 245)),
                        );
                    });
                });
            });

        self.show_panel(ctx, &mut actions);
        for action in actions {
            self.handle_action(action);
        }
    }
}

impl DexApp {
    fn show_panel(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        match self.panel {
            Panel::None => {}
            Panel::Drawer => {
                let query = self.search.to_lowercase();
                let filtered: Vec<AndroidApp> = self
                    .apps
                    .iter()
                    .filter(|app| {
                        query.is_empty()
                            || app.label.to_lowercase().contains(&query)
                            || app.package.to_lowercase().contains(&query)
                    })
                    .cloned()
                    .collect();
                egui::Window::new("Semua aplikasi")
                    .anchor(egui::Align2::LEFT_BOTTOM, [18.0, -86.0])
                    .fixed_size([980.0, 640.0])
                    .resizable(false)
                    .collapsible(false)
                    .show(ctx, |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.search)
                                .hint_text("Cari aplikasi...")
                                .desired_width(f32::INFINITY),
                        );
                        ui.add_space(12.0);
                        egui::ScrollArea::vertical().max_height(540.0).show(ui, |ui| {
                            egui::Grid::new("app-grid")
                                .num_columns(7)
                                .spacing([16.0, 16.0])
                                .show(ui, |ui| {
                                    for (index, app) in filtered.iter().enumerate() {
                                        if desktop_icon(ui, app, self.textures.get(&app.package)) {
                                            actions.push(Action::Launch(app.clone()));
                                        }
                                        if (index + 1) % 7 == 0 {
                                            ui.end_row();
                                        }
                                    }
                                });
                        });
                    });
            }
            Panel::Notifications => {
                egui::Window::new("Notifikasi")
                    .anchor(egui::Align2::RIGHT_BOTTOM, [-18.0, -86.0])
                    .fixed_size([430.0, 560.0])
                    .resizable(false)
                    .collapsible(false)
                    .show(ctx, |ui| {
                        if !self.companion_ok {
                            ui.label("Companion OrenDex belum aktif. Install APK companion dan beri akses notifikasi.");
                        } else if self.notifications.is_empty() {
                            ui.label("Tidak ada notifikasi aktif.");
                        }
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            for item in &self.notifications {
                                ui.group(|ui| {
                                    ui.label(RichText::new(&item.title).strong());
                                    ui.label(&item.text);
                                    ui.small(format!("{} • {}", item.package, item.time));
                                });
                                ui.add_space(8.0);
                            }
                        });
                    });
            }
            Panel::QuickSettings => {
                egui::Window::new("Quick settings")
                    .anchor(egui::Align2::RIGHT_BOTTOM, [-18.0, -86.0])
                    .fixed_size([430.0, 520.0])
                    .resizable(false)
                    .collapsible(false)
                    .show(ctx, |ui| {
                        quick_row(ui, "Wi-Fi", self.wifi_on, "wifi", actions);
                        quick_row(ui, "Bluetooth", self.bluetooth_on, "bluetooth", actions);
                        quick_row(ui, "Mode pesawat", self.airplane_on, "airplane", actions);
                        ui.separator();
                        ui.label(format!("Kecerahan: {}", self.brightness));
                        ui.add(egui::Slider::new(&mut self.brightness, 0..=255));
                        if ui.button("Terapkan kecerahan").clicked() {
                            actions.push(Action::ApplyBrightness);
                        }
                        ui.label(format!("Volume media: {}", self.volume));
                        ui.add(egui::Slider::new(&mut self.volume, 0..=25));
                        if ui.button("Terapkan volume").clicked() {
                            actions.push(Action::ApplyVolume);
                        }
                    });
            }
            Panel::Media => {
                egui::Window::new("Media")
                    .anchor(egui::Align2::RIGHT_BOTTOM, [-18.0, -86.0])
                    .fixed_size([390.0, 300.0])
                    .resizable(false)
                    .collapsible(false)
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            for (label, code) in [
                                ("⏮", "KEYCODE_MEDIA_PREVIOUS"),
                                ("⏯", "KEYCODE_MEDIA_PLAY_PAUSE"),
                                ("⏭", "KEYCODE_MEDIA_NEXT"),
                            ] {
                                if ui.add_sized([72.0, 54.0], egui::Button::new(label)).clicked() {
                                    actions.push(Action::Media(code));
                                }
                            }
                        });
                        ui.horizontal(|ui| {
                            if ui.button("Volume -").clicked() {
                                actions.push(Action::Media("KEYCODE_VOLUME_DOWN"));
                            }
                            if ui.button("Mute").clicked() {
                                actions.push(Action::Media("KEYCODE_VOLUME_MUTE"));
                            }
                            if ui.button("Volume +").clicked() {
                                actions.push(Action::Media("KEYCODE_VOLUME_UP"));
                            }
                        });
                    });
            }
            Panel::Settings => self.show_settings(ctx, actions),
            Panel::Macro => self.show_macro(ctx, actions),
        }
    }

    fn show_settings(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        egui::Window::new("Pengaturan OrenDex")
            .anchor(egui::Align2::RIGHT_BOTTOM, [-18.0, -86.0])
            .fixed_size([520.0, 680.0])
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.heading("Device ADB");
                if self.devices.is_empty() {
                    ui.label("Belum ada device.");
                }
                for device in self.devices.clone() {
                    let selected = self.serial.as_deref() == Some(device.as_str());
                    if ui.selectable_label(selected, &device).clicked() {
                        actions.push(Action::SelectDevice(device));
                    }
                }
                if ui.button("Segarkan device").clicked() {
                    actions.push(Action::Refresh);
                }
                ui.separator();
                ui.label("Wi-Fi ADB (IP:port)");
                ui.text_edit_singleline(&mut self.wifi_address);
                if ui.button("Connect").clicked() {
                    actions.push(Action::ConnectWifi);
                }
                ui.label("Pairing (IP:port + kode)");
                ui.text_edit_singleline(&mut self.pair_address);
                ui.text_edit_singleline(&mut self.pair_code);
                if ui.button("Pair").clicked() {
                    actions.push(Action::PairWifi);
                }
                ui.separator();
                ui.heading("Jendela aplikasi");
                let resolutions = ["1280×720", "1280×800", "1600×900", "1920×1080"];
                egui::ComboBox::from_label("Resolusi")
                    .selected_text(resolutions[self.resolution_index.min(3)])
                    .show_ui(ui, |ui| {
                        for (index, label) in resolutions.iter().enumerate() {
                            ui.selectable_value(&mut self.resolution_index, index, *label);
                        }
                    });
                ui.add(egui::Slider::new(&mut self.dpi, 120..=360).text("DPI"));
                ui.checkbox(&mut self.fullscreen, "Fullscreen");
                ui.checkbox(&mut self.audio, "Audio aplikasi");
                egui::ComboBox::from_label("Keyboard")
                    .selected_text(self.keyboard_mode.label())
                    .show_ui(ui, |ui| {
                        for mode in [InputMode::Uhid, InputMode::Sdk, InputMode::Disabled] {
                            ui.selectable_value(&mut self.keyboard_mode, mode, mode.label());
                        }
                    });
                egui::ComboBox::from_label("Mouse")
                    .selected_text(self.mouse_mode.label())
                    .show_ui(ui, |ui| {
                        for mode in [InputMode::Uhid, InputMode::Sdk, InputMode::Disabled] {
                            ui.selectable_value(&mut self.mouse_mode, mode, mode.label());
                        }
                    });
            });
    }

    fn show_macro(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        egui::Window::new("Macro / gaming dasar")
            .anchor(egui::Align2::LEFT_BOTTOM, [18.0, -86.0])
            .fixed_size([620.0, 640.0])
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label("Macro dikirim lewat ADB. Ini bukan overlay FPS/gyro.");
                ui.horizontal(|ui| {
                    ui.label("Profil");
                    ui.text_edit_singleline(&mut self.macro_name);
                });
                egui::ComboBox::from_label("Jenis")
                    .selected_text(&self.macro_kind)
                    .show_ui(ui, |ui| {
                        for kind in ["tap", "swipe", "keyevent", "text", "sleep"] {
                            ui.selectable_value(&mut self.macro_kind, kind.to_owned(), kind);
                        }
                    });
                ui.horizontal(|ui| {
                    ui.label("X");
                    ui.add(egui::DragValue::new(&mut self.macro_x));
                    ui.label("Y");
                    ui.add(egui::DragValue::new(&mut self.macro_y));
                    ui.label("X2");
                    ui.add(egui::DragValue::new(&mut self.macro_x2));
                    ui.label("Y2");
                    ui.add(egui::DragValue::new(&mut self.macro_y2));
                });
                ui.horizontal(|ui| {
                    ui.label("Nilai/durasi");
                    ui.text_edit_singleline(&mut self.macro_value);
                });
                ui.horizontal(|ui| {
                    if ui.button("Tambah langkah").clicked() {
                        actions.push(Action::AddMacroStep);
                    }
                    if ui.button("Bersihkan").clicked() {
                        actions.push(Action::ClearMacro);
                    }
                    if ui.button("Simpan profil").clicked() {
                        actions.push(Action::SaveMacro);
                    }
                    if ui.button("Jalankan").clicked() {
                        actions.push(Action::RunMacro);
                    }
                });
                ui.separator();
                ui.label("Langkah:");
                for step in &self.macro_steps {
                    ui.monospace(step);
                }
                ui.separator();
                ui.label("Profil tersimpan:");
                for (index, (name, steps)) in self.macro_profiles.iter().enumerate() {
                    if ui.button(format!("{name} ({} langkah)", steps.len())).clicked() {
                        actions.push(Action::LoadMacro(index));
                    }
                }
            });
    }

    fn handle_action(&mut self, action: Action) {
        match action {
            Action::Launch(app) => {
                self.panel = Panel::None;
                self.launch_app(&app);
            }
            Action::Key(code) | Action::Media(code) => self.keyevent(code),
            Action::TogglePanel(panel) => {
                self.panel = if self.panel == panel { Panel::None } else { panel };
                if self.panel == Panel::Notifications {
                    self.refresh();
                }
            }
            Action::Refresh => self.refresh(),
            Action::Mirror => self.spawn_scrcpy("__mirror__", "Mirror HP", None, false),
            Action::Desktop => self.spawn_scrcpy("__desktop__", "Desktop virtual", None, true),
            Action::SelectDevice(device) => {
                self.serial = Some(device);
                self.apps.clear();
                self.textures.clear();
                self.refresh();
            }
            Action::ConnectWifi => {
                let address = self.wifi_address.trim().to_owned();
                if address.is_empty() {
                    self.status = "Isi alamat Wi-Fi ADB dulu".to_owned();
                } else {
                    self.adb_spawn(vec!["connect".to_owned(), address], "Mencoba koneksi Wi-Fi ADB...");
                }
            }
            Action::PairWifi => {
                let address = self.pair_address.trim().to_owned();
                let code = self.pair_code.trim().to_owned();
                if address.is_empty() || code.is_empty() {
                    self.status = "Isi alamat pairing dan kode dulu".to_owned();
                } else {
                    self.adb_spawn(vec!["pair".to_owned(), address, code], "Mencoba pairing Wi-Fi ADB...");
                }
            }
            Action::Quick(kind) => self.toggle_quick(kind),
            Action::ApplyBrightness => {
                let value = self.brightness.to_string();
                self.shell_spawn(
                    &["settings", "put", "system", "screen_brightness", &value],
                    "Kecerahan dikirim ke HP",
                );
            }
            Action::ApplyVolume => {
                let value = self.volume.to_string();
                self.shell_spawn(
                    &["cmd", "media_session", "volume", "--stream", "3", "--set", &value],
                    "Volume media dikirim ke HP",
                );
            }
            Action::AddMacroStep => {
                let step = match self.macro_kind.as_str() {
                    "tap" => format!("tap {} {}", self.macro_x, self.macro_y),
                    "swipe" => format!(
                        "swipe {} {} {} {} {}",
                        self.macro_x,
                        self.macro_y,
                        self.macro_x2,
                        self.macro_y2,
                        self.macro_value.trim()
                    ),
                    "keyevent" => format!("keyevent {}", self.macro_value.trim()),
                    "text" => format!("text {}", self.macro_value.trim()),
                    _ => format!("sleep {}", self.macro_value.trim()),
                };
                self.macro_steps.push(step);
            }
            Action::ClearMacro => self.macro_steps.clear(),
            Action::SaveMacro => {
                let name = if self.macro_name.trim().is_empty() {
                    "Profil".to_owned()
                } else {
                    self.macro_name.trim().to_owned()
                };
                if let Some(existing) = self.macro_profiles.iter_mut().find(|(n, _)| n == &name) {
                    existing.1 = self.macro_steps.clone();
                } else {
                    self.macro_profiles.push((name, self.macro_steps.clone()));
                }
                match save_macro_profiles(&self.macro_profiles) {
                    Ok(()) => self.status = "Profil macro tersimpan".to_owned(),
                    Err(error) => self.status = format!("Gagal menyimpan macro: {error}"),
                }
            }
            Action::LoadMacro(index) => {
                if let Some((name, steps)) = self.macro_profiles.get(index).cloned() {
                    self.macro_name = name;
                    self.macro_steps = steps;
                }
            }
            Action::RunMacro => self.run_macro(),
        }
    }

    fn toggle_quick(&mut self, kind: &str) {
        match kind {
            "wifi" => {
                let enable = !self.wifi_on.unwrap_or(false);
                self.shell_spawn(
                    &["svc", "wifi", if enable { "enable" } else { "disable" }],
                    "Perintah Wi-Fi dikirim",
                );
                self.wifi_on = Some(enable);
            }
            "bluetooth" => {
                let enable = !self.bluetooth_on.unwrap_or(false);
                self.shell_spawn(
                    &["svc", "bluetooth", if enable { "enable" } else { "disable" }],
                    "Perintah Bluetooth dikirim",
                );
                self.bluetooth_on = Some(enable);
            }
            "airplane" => {
                let enable = !self.airplane_on.unwrap_or(false);
                let value = if enable { "1" } else { "0" };
                let state = if enable { "true" } else { "false" };
                self.shell_spawn(
                    &["settings", "put", "global", "airplane_mode_on", value],
                    "Perintah mode pesawat dikirim",
                );
                self.shell_spawn(
                    &[
                        "am",
                        "broadcast",
                        "-a",
                        "android.intent.action.AIRPLANE_MODE",
                        "--ez",
                        "state",
                        state,
                    ],
                    "Broadcast mode pesawat dikirim",
                );
                self.airplane_on = Some(enable);
            }
            _ => {}
        }
    }

    fn run_macro(&mut self) {
        let Some(serial) = self.serial.clone() else {
            self.status = "HP belum tersambung".to_owned();
            return;
        };
        let steps = self.macro_steps.clone();
        std::thread::spawn(move || {
            for step in steps {
                let parts: Vec<&str> = step.split_whitespace().collect();
                if parts.is_empty() {
                    continue;
                }
                match parts[0] {
                    "sleep" => {
                        let millis = parts.get(1).and_then(|v| v.parse::<u64>().ok()).unwrap_or(250);
                        std::thread::sleep(Duration::from_millis(millis));
                    }
                    "tap" | "swipe" | "keyevent" | "text" => {
                        let mut args = vec!["-s", serial.as_str(), "shell", "input", parts[0]];
                        args.extend_from_slice(&parts[1..]);
                        let _ = Command::new("adb").args(args).status();
                    }
                    _ => {}
                }
            }
        });
        self.status = "Macro berjalan".to_owned();
    }
}

fn quick_row(ui: &mut egui::Ui, label: &str, state: Option<bool>, kind: &'static str, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.label(match state {
            Some(true) => "Aktif",
            Some(false) => "Mati",
            None => "Tidak diketahui",
        });
        if ui.button("Ubah").clicked() {
            actions.push(Action::Quick(kind));
        }
    });
}

fn app_button(ui: &mut egui::Ui, app: &AndroidApp, texture: Option<&TextureHandle>, size: f32) -> bool {
    if let Some(texture) = texture {
        let image = egui::Image::new((texture.id(), Vec2::splat(size - 6.0))).rounding(Rounding::same(12.0));
        return ui
            .add_sized([size, size], egui::ImageButton::new(image))
            .on_hover_text(&app.label)
            .clicked();
    }
    let button = egui::Button::new(
        RichText::new(initials(&app.label))
            .size(15.0)
            .strong()
            .color(Color32::WHITE),
    )
    .fill(app_color(&app.package))
    .rounding(Rounding::same(12.0))
    .stroke(Stroke::new(1.0, Color32::from_white_alpha(45)));
    ui.add_sized([size, size], button)
        .on_hover_text(&app.label)
        .clicked()
}

fn desktop_icon(ui: &mut egui::Ui, app: &AndroidApp, texture: Option<&TextureHandle>) -> bool {
    let mut clicked = false;
    ui.allocate_ui_with_layout(Vec2::new(118.0, 104.0), egui::Layout::top_down(egui::Align::Center), |ui| {
        clicked = app_button(ui, app, texture, 58.0);
        ui.add_space(5.0);
        ui.label(RichText::new(&app.label).size(14.0).color(Color32::WHITE));
    });
    clicked
}

fn command_output(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn adb_shell(serial: &str, shell_args: &[&str]) -> Option<String> {
    let mut args = vec!["-s", serial, "shell"];
    args.extend_from_slice(shell_args);
    command_output("adb", &args)
}

fn setting_bool(serial: &str, namespace: &str, key: &str) -> Option<bool> {
    adb_shell(serial, &["settings", "get", namespace, key]).and_then(|value| match value.trim() {
        "1" => Some(true),
        "0" => Some(false),
        _ => None,
    })
}

fn companion_get(path: &str) -> Option<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", COMPANION_PORT)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    stream.set_write_timeout(Some(Duration::from_secs(3))).ok()?;
    let request = format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).ok()?;
    let mut response = String::new();
    stream.read_to_string(&mut response).ok()?;
    let (_, body) = response.split_once("\r\n\r\n")?;
    Some(body.to_owned())
}

fn parse_devices(output: &str) -> Vec<String> {
    output
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let serial = parts.next()?;
            let state = parts.next()?;
            (state == "device").then(|| serial.to_owned())
        })
        .collect()
}

fn parse_apps(output: &str) -> Vec<AndroidApp> {
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        let Some((package, activity)) = line.split_once('/') else { continue };
        if !package.contains('.') || activity.is_empty() || !seen.insert(package.to_owned()) {
            continue;
        }
        apps.push(AndroidApp {
            package: package.to_owned(),
            activity: activity.to_owned(),
            label: label_for_package(package),
            icon_png: None,
        });
    }
    sort_apps(&mut apps);
    apps
}

fn parse_companion_apps(output: &str) -> Vec<AndroidApp> {
    let mut seen = HashSet::new();
    let mut apps = Vec::new();
    for line in output.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() < 3 || !fields[0].contains('.') || !seen.insert(fields[0].to_owned()) {
            continue;
        }
        apps.push(AndroidApp {
            package: fields[0].to_owned(),
            activity: fields[1].to_owned(),
            label: if fields[2].trim().is_empty() {
                label_for_package(fields[0])
            } else {
                fields[2].trim().to_owned()
            },
            icon_png: fields.get(3).and_then(|value| decode_base64(value.trim())),
        });
    }
    sort_apps(&mut apps);
    apps
}

fn parse_notifications(output: &str) -> Vec<PhoneNotification> {
    output
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            if fields.len() < 4 {
                return None;
            }
            Some(PhoneNotification {
                package: fields[0].to_owned(),
                title: fields[1].to_owned(),
                text: fields[2].to_owned(),
                time: fields[3].to_owned(),
            })
        })
        .collect()
}

fn sort_apps(apps: &mut [AndroidApp]) {
    apps.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    if input.is_empty() {
        return None;
    }
    let mut values = Vec::with_capacity(input.len());
    for byte in input.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b'\n' | b'\r' | b' ' => continue,
            _ => return None,
        };
        values.push(value);
    }
    let mut output = Vec::with_capacity(values.len() * 3 / 4);
    for chunk in values.chunks(4) {
        if chunk.len() < 2 {
            return None;
        }
        output.push((chunk[0] << 2) | (chunk[1] >> 4));
        if chunk.len() > 2 {
            output.push(((chunk[1] & 0x0f) << 4) | (chunk[2] >> 2));
        }
        if chunk.len() > 3 {
            output.push(((chunk[2] & 0x03) << 6) | chunk[3]);
        }
    }
    Some(output)
}

fn label_for_package(package: &str) -> String {
    let known = match package {
        "com.android.chrome" => "Chrome",
        "com.android.settings" => "Pengaturan",
        "com.android.vending" => "Play Store",
        "com.google.android.youtube" => "YouTube",
        "com.sec.android.app.myfiles" => "File Saya",
        "com.sec.android.gallery3d" => "Galeri",
        "com.spotify.music" => "Spotify",
        "com.whatsapp" => "WhatsApp",
        "org.telegram.messenger" => "Telegram",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_owned();
    }
    package
        .rsplit('.')
        .next()
        .unwrap_or(package)
        .split(['_', '-'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn initials(label: &str) -> String {
    label
        .split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .collect::<String>()
        .to_uppercase()
}

fn app_color(package: &str) -> Color32 {
    const COLORS: &[(u8, u8, u8)] = &[
        (37, 99, 235),
        (124, 58, 237),
        (219, 39, 119),
        (234, 88, 12),
        (22, 163, 74),
        (8, 145, 178),
        (202, 138, 4),
        (79, 70, 229),
    ];
    let hash = package.bytes().fold(0usize, |acc, byte| acc.wrapping_add(byte as usize));
    let (r, g, b) = COLORS[hash % COLORS.len()];
    Color32::from_rgb(r, g, b)
}

fn macro_file() -> PathBuf {
    if let Some(config) = std::env::var_os("XDG_CONFIG_HOME") {
        return PathBuf::from(config).join("orendex").join("macros.tsv");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".config").join("orendex").join("macros.tsv");
    }
    PathBuf::from("orendex-macros.tsv")
}

fn load_macro_profiles() -> Vec<(String, Vec<String>)> {
    let Ok(content) = std::fs::read_to_string(macro_file()) else {
        return Vec::new();
    };
    let mut profiles: Vec<(String, Vec<String>)> = Vec::new();
    for line in content.lines() {
        let Some((name, step)) = line.split_once('\t') else { continue };
        if let Some(existing) = profiles.iter_mut().find(|(n, _)| n == name) {
            existing.1.push(step.to_owned());
        } else {
            profiles.push((name.to_owned(), vec![step.to_owned()]));
        }
    }
    profiles
}

fn save_macro_profiles(profiles: &[(String, Vec<String>)]) -> std::io::Result<()> {
    let path = macro_file();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut content = String::new();
    for (name, steps) in profiles {
        for step in steps {
            content.push_str(&name.replace(['\t', '\n'], " "));
            content.push('\t');
            content.push_str(&step.replace(['\t', '\n'], " "));
            content.push('\n');
        }
    }
    std::fs::write(path, content)
}

fn print_apps() {
    let output = command_output("adb", &["devices"]).unwrap_or_default();
    let Some(serial) = parse_devices(&output).into_iter().next() else {
        eprintln!("HP belum terbaca ADB");
        std::process::exit(1);
    };
    let output = adb_shell(
        &serial,
        &[
            "cmd",
            "package",
            "query-activities",
            "--brief",
            "-a",
            "android.intent.action.MAIN",
            "-c",
            "android.intent.category.LAUNCHER",
        ],
    )
    .unwrap_or_default();
    for app in parse_apps(&output) {
        println!("{}\t{}\t{}", app.label, app.package, app.activity);
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--list-apps") {
        print_apps();
        return Ok(());
    }
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("OrenDex Rust\n\nPakai:\n  orendex-rust\n  orendex-rust --list-apps");
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("OrenDex")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([960.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native("OrenDex", options, Box::new(|_cc| Ok(Box::new(DexApp::new()))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_devices_and_launchable_apps() {
        assert_eq!(
            parse_devices("List of devices attached\nabc\tdevice\nxyz\toffline\n"),
            vec!["abc".to_owned()]
        );
        let apps = parse_apps(
            "com.whatsapp/.Main\ncom.android.chrome/com.google.android.apps.chrome.Main\ninvalid\ncom.whatsapp/.Other\n",
        );
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].label, "Chrome");
        assert_eq!(apps[1].label, "WhatsApp");
    }

    #[test]
    fn parses_companion_apps_and_icon() {
        let apps = parse_companion_apps("com.example.app\t.MainActivity\tContoh App\taGVsbG8=\nrusak\n");
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].label, "Contoh App");
        assert_eq!(apps[0].icon_png.as_deref(), Some(b"hello".as_slice()));
        assert_eq!(decode_base64("@@@"), None);
    }

    #[test]
    fn parses_notifications_and_labels() {
        let items = parse_notifications("com.whatsapp\tBudi\tHalo\t14:30\nrusak\n");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Budi");
        assert_eq!(label_for_package("com.example.my_app"), "My App");
    }
}
