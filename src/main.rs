mod embedded;

use eframe::egui::{self, Color32, RichText, Rounding, Stroke, TextureHandle, Vec2};
use embedded::{EmbeddedConfig, EmbeddedEvent, EmbeddedFrame, EmbeddedHandle};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

const COMPANION_PORT: u16 = 28741;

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

struct ExternalApp {
    package: String,
    label: String,
    child: Child,
}

struct EmbeddedWindow {
    id: u64,
    key: String,
    label: String,
    app: Option<AndroidApp>,
    virtual_display: bool,
    handle: Option<EmbeddedHandle>,
    texture: Option<TextureHandle>,
    display_size: (u32, u32),
    status: String,
    error: Option<String>,
    minimized: bool,
    maximized: bool,
    restore_pos: Option<egui::Pos2>,
    restore_size: Option<Vec2>,
    started_at: Instant,
    frame_received: bool,
    last_frame: Option<EmbeddedFrame>,
    fallback_started: bool,
    touch_down: bool,
    last_touch: Option<(i32, i32)>,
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
    Connection,
    Clipboard,
    Recents,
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
    last_companion_apps: Vec<AndroidApp>,
    companion_recovery_at: Option<Instant>,
    notifications: Vec<PhoneNotification>,
    companion_ok: bool,
    root_granted: bool,
    root_status: String,
    search: String,
    panel: Panel,
    status: String,
    windows: Vec<EmbeddedWindow>,
    external: Vec<ExternalApp>,
    next_window_id: u64,
    active_window: Option<u64>,
    focus_request: Option<u64>,
    auto_fallback: bool,
    boot_ready: bool,
    boot_pending: bool,
    boot_error: Option<String>,
    adb_status: String,
    companion_status: String,
    embedded_status: String,
    forgotten_serial: Option<String>,
    textures: HashMap<String, TextureHandle>,
    last_refresh: Instant,
    wifi_address: String,
    pair_address: String,
    pair_code: String,
    resolution_index: usize,
    dpi: u32,
    fullscreen: bool,
    desktop_fullscreen: bool,
    fullscreen_pending: bool,
    fullscreen_requested_at: Option<Instant>,
    window_frame_count: u64,
    window_status: String,
    pending_open_app: Option<String>,
    suppress_escape: bool,
    drawer_focus_pending: bool,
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
    clipboard_text: String,
    clipboard_received: String,
    file_path: String,
    clipboard_seq: u64,
    bg_status_tx: Sender<String>,
    bg_status_rx: Receiver<String>,
    rss_mb: u64,
    frames_count: u64,
    fps: f32,
    last_perf: Instant,
    last_notif_refresh: Instant,
}

impl DexApp {
    fn new(pending_open_app: Option<String>, want_fullscreen: bool) -> Self {
        let (bg_status_tx, bg_status_rx) = std::sync::mpsc::channel();
        let app = Self {
            devices: Vec::new(),
            serial: None,
            model: "Android".to_owned(),
            battery: None,
            apps: Vec::new(),
            last_companion_apps: Vec::new(),
            companion_recovery_at: None,
            notifications: Vec::new(),
            companion_ok: false,
            root_granted: false,
            root_status: "Root opsional belum dicek".to_owned(),
            search: String::new(),
            panel: Panel::None,
            status: "Mencari HP lewat ADB...".to_owned(),
            windows: Vec::new(),
            external: Vec::new(),
            next_window_id: 1,
            active_window: None,
            focus_request: None,
            auto_fallback: false,
            boot_ready: false,
            boot_pending: true,
            boot_error: None,
            adb_status: "Menunggu pemeriksaan ADB...".to_owned(),
            companion_status: "Menunggu companion service...".to_owned(),
            embedded_status: "Menunggu embedded display...".to_owned(),
            forgotten_serial: None,
            textures: HashMap::new(),
            last_refresh: Instant::now(),
            wifi_address: String::new(),
            pair_address: String::new(),
            pair_code: String::new(),
            resolution_index: 1,
            dpi: 200,
            fullscreen: false,
            desktop_fullscreen: false,
            fullscreen_pending: want_fullscreen,
            fullscreen_requested_at: None,
            window_frame_count: 0,
            window_status: if want_fullscreen {
                "Jendela maximized; fullscreen diminta setelah frame pertama".to_owned()
            } else {
                "Jendela maximized (--windowed)".to_owned()
            },
            pending_open_app,
            suppress_escape: false,
            drawer_focus_pending: false,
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
            clipboard_text: String::new(),
            clipboard_received: String::new(),
            file_path: String::new(),
            clipboard_seq: 1,
            bg_status_tx,
            bg_status_rx,
            rss_mb: read_rss_mb(),
            frames_count: 0,
            fps: 0.0,
            last_perf: Instant::now(),
            last_notif_refresh: Instant::now(),
        };
        app
    }


    fn request_desktop_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen_pending = false;
        self.fullscreen_requested_at = Some(Instant::now());
        self.window_status = "Meminta fullscreen ke compositor...".to_owned();
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    fn exit_desktop_fullscreen(&mut self, ctx: &egui::Context) {
        self.desktop_fullscreen = false;
        self.fullscreen_pending = false;
        self.fullscreen_requested_at = None;
        self.window_status = "Jendela maximized".to_owned();
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
    }

    fn update_desktop_window(&mut self, ctx: &egui::Context) {
        let (reported_fullscreen, covers_monitor) = ctx.input(|input| {
            let viewport = input.viewport();
            let covers_monitor = match (viewport.inner_rect, viewport.monitor_size) {
                (Some(inner), Some(monitor)) => {
                    inner.width() >= monitor.x - 2.0 && inner.height() >= monitor.y - 2.0
                }
                _ => false,
            };
            (viewport.fullscreen, covers_monitor)
        });
        if let Some(fullscreen) = reported_fullscreen {
            self.desktop_fullscreen = fullscreen;
        }
        // Sawetara compositor ora nglaporake flag fullscreen; ukuran
        // jendela sing nutupi monitor dianggep bukti fullscreen kasil,
        // supaya timeout ora mbatalake fullscreen sing wis mlaku.
        if covers_monitor && self.fullscreen_requested_at.is_some() {
            self.desktop_fullscreen = true;
        }
        if self.desktop_fullscreen {
            self.fullscreen_pending = false;
            self.fullscreen_requested_at = None;
            self.window_status = "Jendela fullscreen".to_owned();
        }

        self.window_frame_count = self.window_frame_count.saturating_add(1);

        // Frame pisanan kudu kebentuk dhisik. Ing niri/Wayland, njaluk
        // fullscreen langsung ing ViewportBuilder nggawe proses mlaku
        // tanpa jendela sing katon ing `niri msg windows`.
        if self.fullscreen_pending && self.window_frame_count >= 2 {
            self.request_desktop_fullscreen(ctx);
        }

        if let Some(requested_at) = self.fullscreen_requested_at {
            if !self.desktop_fullscreen && requested_at.elapsed() >= Duration::from_secs(3) {
                self.fullscreen_requested_at = None;
                self.window_status =
                    "Fullscreen gagal; OrenDex tetap maximized. Tekan F11 untuk coba lagi."
                        .to_owned();
                self.status = self.window_status.clone();
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }

        let fullscreen_active = self.desktop_fullscreen
            || self.fullscreen_pending
            || self.fullscreen_requested_at.is_some();
        if ctx.input(|input| input.key_pressed(egui::Key::F11)) {
            if fullscreen_active {
                self.exit_desktop_fullscreen(ctx);
            } else {
                self.request_desktop_fullscreen(ctx);
            }
        } else if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            // Esc nutup panel/drawer dhisik; fullscreen mung metu yen ora
            // ana panel sing mbukak.
            self.suppress_escape = true;
            if self.panel != Panel::None {
                self.panel = Panel::None;
            } else if fullscreen_active {
                self.exit_desktop_fullscreen(ctx);
            }
        }
    }

    fn start_companion(&mut self, serial: &str) -> bool {
        let installed = adb_shell(serial, &["pm", "path", "com.qiiin.orendex"])
            .is_some_and(|output| output.contains("package:"));
        if !installed {
            self.companion_status = "Companion belum terpasang; memakai fallback ADB".to_owned();
            return false;
        }
        let _ = command_output(
            "adb",
            &[
                "-s",
                serial,
                "forward",
                "--remove",
                &format!("tcp:{COMPANION_PORT}"),
            ],
        );
        // Try the service first so reconnect does not need to foreground the
        // companion UI. If Android rejects it because the service is not
        // exported, MainActivity is the reliable public entry point.
        let _ = adb_shell(
            serial,
            &[
                "am",
                "startservice",
                "-n",
                "com.qiiin.orendex/.CompanionService",
            ],
        );
        let forwarded = command_output(
            "adb",
            &[
                "-s",
                serial,
                "forward",
                &format!("tcp:{COMPANION_PORT}"),
                &format!("tcp:{COMPANION_PORT}"),
            ],
        )
        .is_some();
        if !forwarded {
            self.companion_status = format!("ADB forward companion {COMPANION_PORT} gagal");
            return false;
        }
        for attempt in 0..10 {
            if companion_get("/health").is_some_and(|body| body.trim() == "ok") {
                self.companion_status =
                    format!("Companion service terhubung • HTTP/ADB forward {COMPANION_PORT}");
                return true;
            }
            if attempt == 2 {
                let _ = adb_shell(
                    serial,
                    &["am", "start", "-n", "com.qiiin.orendex/.MainActivity"],
                );
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        self.companion_status =
            format!("Companion terpasang tetapi HTTP {COMPANION_PORT} belum menjawab");
        false
    }

    fn attempt_boot(&mut self) {
        self.boot_error = None;
        self.adb_status = "Memeriksa device ADB...".to_owned();
        self.refresh_devices();
        let Some(serial) = self.serial.clone() else {
            self.adb_status = "Device ADB belum ditemukan".to_owned();
            self.companion_status = "Companion belum dapat dimulai".to_owned();
            self.embedded_status = "Embedded display menunggu device".to_owned();
            self.boot_error = Some(
                "HP belum terbaca ADB. Sambungkan kabel/Wi-Fi, aktifkan USB debugging, lalu coba lagi."
                    .to_owned(),
            );
            return;
        };
        self.adb_status = format!("ADB terhubung • {serial}");
        let companion_ready = self.start_companion(&serial);
        self.refresh();
        if companion_ready {
            self.companion_status =
                format!("Companion service terhubung • HTTP/ADB forward {COMPANION_PORT}");
        }
        match embedded::prerequisite_status() {
            Ok(status) => {
                self.embedded_status = status;
                self.boot_ready = true;
                self.status = format!(
                    "{} siap • {} aplikasi • companion {}",
                    self.model,
                    self.apps.len(),
                    if self.companion_ok { "aktif" } else { "fallback ADB" }
                );
            }
            Err(error) => {
                self.embedded_status = error.clone();
                self.boot_error = Some(error);
            }
        }
    }

    fn stop_all_sessions(&mut self) {
        for mut window in self.windows.drain(..) {
            if let Some(handle) = &mut window.handle {
                handle.stop();
            }
        }
        for mut external in self.external.drain(..) {
            let _ = external.child.kill();
            let _ = external.child.wait();
        }
        self.active_window = None;
        self.focus_request = None;
    }

    fn full_reconnect(&mut self) {
        // If root was explicitly granted before, ask the companion to
        // restart itself through its fixed allowlisted root action. The
        // normal ADB start below remains the fallback.
        if self.companion_ok && self.root_granted {
            let _ = companion_post("/root/action/restart-companion");
            std::thread::sleep(Duration::from_millis(900));
        }
        self.stop_all_sessions();
        if let Some(serial) = self.serial.clone() {
            let _ = command_output(
                "adb",
                &[
                    "-s",
                    &serial,
                    "forward",
                    "--remove",
                    &format!("tcp:{COMPANION_PORT}"),
                ],
            );
        }
        self.forgotten_serial = None;
        self.apps.clear();
        self.notifications.clear();
        self.textures.clear();
        self.companion_ok = false;
        self.root_granted = false;
        self.root_status = "Root akan dicek ulang setelah companion tersambung".to_owned();
        self.boot_ready = false;
        self.boot_pending = true;
        self.panel = Panel::None;
        self.status = "Sambung ulang penuh...".to_owned();
    }

    fn forget_device(&mut self) {
        self.stop_all_sessions();
        if let Some(serial) = self.serial.clone() {
            let _ = command_output(
                "adb",
                &[
                    "-s",
                    &serial,
                    "forward",
                    "--remove",
                    &format!("tcp:{COMPANION_PORT}"),
                ],
            );
            self.forgotten_serial = Some(serial);
        }
        self.serial = None;
        self.devices.clear();
        self.apps.clear();
        self.notifications.clear();
        self.textures.clear();
        self.companion_ok = false;
        self.root_granted = false;
        self.root_status = "Root terputus bersama device".to_owned();
        self.boot_ready = false;
        self.boot_pending = false;
        self.adb_status = "Device diputuskan dan dilupakan".to_owned();
        self.companion_status = "Companion terputus".to_owned();
        self.embedded_status = "Embedded display terputus".to_owned();
        self.boot_error = Some(
            "Device dilupakan. Tekan Sambung Ulang Penuh untuk menghubungkannya lagi.".to_owned(),
        );
        self.panel = Panel::None;
    }

    fn refresh_devices(&mut self) {
        let output = command_output("adb", &["devices"]).unwrap_or_default();
        self.devices = parse_devices(&output)
            .into_iter()
            .filter(|device| Some(device) != self.forgotten_serial.as_ref())
            .collect();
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
        if !self.companion_ok {
            // Android isa nge-freeze proses companion sing cached. Coba
            // uripake maneh paling cepet saben 30 detik, dudu saben refresh.
            let due = self
                .companion_recovery_at
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(30));
            if due {
                self.companion_recovery_at = Some(Instant::now());
                if self.start_companion(&serial) {
                    self.companion_ok = true;
                }
            }
        }
        let mut companion_apps = Vec::new();
        if self.companion_ok {
            if let Some(body) = companion_get_timeout("/apps", 15) {
                companion_apps = parse_companion_apps(&body);
            }
            self.refresh_notifications();
        }
        if !companion_apps.is_empty() {
            self.last_companion_apps = companion_apps.clone();
        } else if !self.last_companion_apps.is_empty() {
            // Aja ngganti label/ikon asli karo fallback ADB mung merga
            // companion lagi timeout/freeze sedhela.
            companion_apps = self.last_companion_apps.clone();
        }
        self.refresh_root_status();
        // Gabung karo daftar ADB: companion menang label/ikon, nanging
        // aplikasi sing mung katon ing ADB tetep mlebu drawer.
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
        let merged = merge_apps(companion_apps, parse_apps(&output));
        if !merged.is_empty() {
            self.apps = merged;
        }
        self.status = format!(
            "{} tersambung • {} aplikasi • companion {} • root {}",
            self.model,
            self.apps.len(),
            if self.companion_ok { "aktif" } else { "belum aktif" },
            if self.root_granted { "aktif" } else { "non-root" }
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

    fn refresh_notifications(&mut self) {
        if let Some(body) = companion_get("/notifications") {
            self.notifications = parse_notifications(&body);
        }
    }

    fn refresh_root_status(&mut self) {
        if !self.companion_ok {
            self.root_granted = false;
            self.root_status = "Root belum dapat dicek; companion belum aktif".to_owned();
            return;
        }
        if let Some(body) = companion_get("/root/status") {
            if let Some(status) = parse_root_status(&body) {
                self.root_granted = status.granted;
                self.root_status = status.message;
            }
        }
    }

    fn enable_root(&mut self) {
        self.root_status = "Menunggu izin root/Magisk di HP...".to_owned();
        self.status = self.root_status.clone();
        let tx = self.bg_status_tx.clone();
        std::thread::spawn(move || {
            // Magisk may wait for the user, so allow more time than a
            // normal companion request and keep the desktop responsive.
            let message = match companion_post_timeout("/root/enable", 25) {
                Some(body) => format!("ROOT_STATUS\t{body}"),
                None => "ROOT_STATUS\t0\t1\t0\t\tCompanion tidak menjawab permintaan root; memakai non-root\n".to_owned(),
            };
            let _ = tx.send(message);
        });
    }

    fn root_action(&mut self, action: &'static str, label: &'static str) {
        if !self.root_granted {
            self.status = "Aktifkan root dulu dari Pengelola sambungan".to_owned();
            return;
        }
        match companion_post(&format!("/root/action/{action}")) {
            Some(body) if body.starts_with("1\t") => {
                self.status = format!("Root: {label} berhasil");
            }
            Some(body) => {
                self.status = format!(
                    "Root: {label} gagal: {}",
                    body.trim().trim_start_matches("0\t")
                );
            }
            None => {
                self.status = format!("Root: {label} gagal; companion tidak menjawab");
            }
        }
        self.refresh_root_status();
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
        if let Some(value) = adb_shell(&serial, &["dumpsys", "audio"])
            .and_then(|output| parse_media_volume(&output))
        {
            self.volume = value.min(15);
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

    fn spawn_external(&mut self, key: &str, label: &str, app: Option<&AndroidApp>, virtual_display: bool) {
        if self.external.iter().any(|running| running.package == key) {
            self.status = format!("Fallback eksternal {label} sudah jalan");
            return;
        }
        let Some(serial) = self.serial.clone() else {
            self.status = "HP belum tersambung".to_owned();
            return;
        };
        let title = format!("OrenDex fallback eksternal - {label}");
        let args = self.scrcpy_args(&serial, &title, app, virtual_display);
        match Command::new("scrcpy")
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => {
                self.status = format!("Fallback eksternal scrcpy dibuka untuk {label}");
                self.external.push(ExternalApp {
                    package: key.to_owned(),
                    label: label.to_owned(),
                    child,
                });
            }
            Err(error) => self.status = format!("Fallback eksternal gagal membuka {label}: {error}"),
        }
    }

    fn launch_embedded(&mut self, key: &str, label: &str, app: Option<AndroidApp>, virtual_display: bool) {
        if let Some(window) = self.windows.iter_mut().find(|window| window.key == key) {
            window.minimized = false;
            self.active_window = Some(window.id);
            self.focus_request = Some(window.id);
            self.status = format!("{label} sudah terbuka di dalam OrenDex");
            return;
        }
        let Some(serial) = self.serial.clone() else {
            self.status = "HP belum tersambung".to_owned();
            return;
        };
        let (width, height) = self.resolution();
        let control_enabled =
            self.keyboard_mode != InputMode::Disabled || self.mouse_mode != InputMode::Disabled;
        let handle = EmbeddedHandle::start(EmbeddedConfig {
            serial,
            package: app.as_ref().map(|app| app.package.clone()),
            virtual_display,
            width,
            height,
            dpi: self.dpi,
            control_enabled,
        });
        let id = self.next_window_id;
        self.next_window_id += 1;
        self.windows.push(EmbeddedWindow {
            id,
            key: key.to_owned(),
            label: label.to_owned(),
            app,
            virtual_display,
            handle: Some(handle),
            texture: None,
            display_size: if virtual_display { (width, height) } else { (1080, 1920) },
            status: "Menyiapkan jendela embedded...".to_owned(),
            error: None,
            minimized: false,
            maximized: false,
            restore_pos: None,
            restore_size: Some(if self.fullscreen {
                Vec2::new(1240.0, 660.0)
            } else if virtual_display {
                Vec2::new(960.0, 600.0)
            } else {
                Vec2::new(460.0, 660.0)
            }),
            started_at: Instant::now(),
            frame_received: false,
            last_frame: None,
            fallback_started: false,
            touch_down: false,
            last_touch: None,
        });
        self.active_window = Some(id);
        self.focus_request = Some(id);
        self.status = format!("Membuka {label} di dalam OrenDex...");
    }

    fn launch_app(&mut self, app: &AndroidApp) {
        self.launch_embedded(&app.package.clone(), &app.label.clone(), Some(app.clone()), true);
    }

    fn launch_pending_open_app(&mut self) {
        let Some(requested) = self.pending_open_app.take() else {
            return;
        };
        let Some((package, activity)) = parse_open_app(&requested) else {
            self.status = format!("Opsi --open-app tidak valid: {requested}");
            return;
        };
        // Jalur sing padha persis karo klik ikon: golek app sing wis dimuat
        // (label/ikon companion), banjur launch_app -> launch_embedded.
        let app = self
            .apps
            .iter()
            .find(|app| {
                app.package == package
                    && activity.as_ref().is_none_or(|activity| {
                        &app.activity == activity
                            || app.activity == format!("{package}{activity}")
                            || app.activity == format!("{package}/{activity}")
                    })
            })
            .cloned()
            .or_else(|| {
                self.apps
                    .iter()
                    .find(|app| app.package == package)
                    .cloned()
            })
            .unwrap_or_else(|| AndroidApp {
                label: label_for_package(&package),
                package: package.clone(),
                activity: activity.unwrap_or_default(),
                icon_png: None,
            });
        self.panel = Panel::None;
        self.launch_app(&app);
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
        if let Some(id) = self.active_window {
            if let Some(window) = self.windows.iter().find(|window| window.id == id) {
                if let Some(handle) = &window.handle {
                    let message = match code {
                        "KEYCODE_BACK" => Some(embedded::back_message(0)),
                        _ => android_keycode(code).map(|keycode| {
                            embedded::keycode_message(0, keycode, 0)
                        }),
                    };
                    if let Some(message) = message {
                        let down = handle.send_control(message);
                        let up = match code {
                            "KEYCODE_BACK" => handle.send_control(embedded::back_message(1)),
                            _ => android_keycode(code)
                                .map(|keycode| handle.send_control(embedded::keycode_message(1, keycode, 0)))
                                .unwrap_or(Ok(())),
                        };
                        if down.is_ok() && up.is_ok() {
                            self.status = format!("Tombol {code} dikirim ke jendela embedded");
                            return;
                        }
                    }
                }
            }
        }
        self.shell_spawn(&["input", "keyevent", code], &format!("Tombol {code} dikirim"));
    }

    fn prune_running(&mut self) {
        self.external.retain_mut(|running| match running.child.try_wait() {
            Ok(Some(_)) => false,
            Ok(None) => true,
            Err(_) => false,
        });
    }

    fn poll_windows(&mut self, ctx: &egui::Context) {
        let mut clipboard_updates: Vec<String> = Vec::new();
        let mut frames_seen: u64 = 0;
        let mut fallback_requests: Vec<(String, String, Option<AndroidApp>, bool)> = Vec::new();
        for window in &mut self.windows {
            let Some(handle) = &window.handle else { continue };
            while let Ok(event) = handle.event_rx.try_recv() {
                match event {
                    EmbeddedEvent::Status(status) => {
                        window.status = status.clone();
                        self.embedded_status = status;
                    }
                    EmbeddedEvent::Size(width, height) => {
                        window.display_size = (width, height);
                        window.status = if window.frame_received {
                            format!("Embedded aktif {width}x{height}")
                        } else {
                            format!("Virtual display {width}x{height} siap; menunggu frame pertama...")
                        };
                    }
                    EmbeddedEvent::FirstFrame(width, height) => {
                        window.display_size = (width, height);
                        window.status = format!("Frame pertama diterima {width}x{height}");
                    }
                    EmbeddedEvent::Error(error) => {
                        window.error = Some(error.clone());
                        window.status = "Embedded gagal".to_owned();
                        self.embedded_status = format!("Embedded gagal: {error}");
                        if self.auto_fallback && !window.fallback_started {
                            window.fallback_started = true;
                            fallback_requests.push((
                                window.key.clone(),
                                window.label.clone(),
                                window.app.clone(),
                                window.virtual_display,
                            ));
                        }
                    }
                    EmbeddedEvent::Clipboard(text) => {
                        clipboard_updates.push(text);
                    }
                    EmbeddedEvent::Ended(status) => {
                        if window.error.is_none() {
                            if window.frame_received {
                                window.status = status;
                            } else {
                                window.error = Some(format!(
                                    "{status} sebelum frame pertama diterima. Tekan Coba lagi atau Fallback eksternal."
                                ));
                                window.status = "Embedded berakhir tanpa frame".to_owned();
                            }
                        }
                    }
                }
            }
            let mut latest = None;
            while let Ok(frame) = handle.frame_rx.try_recv() {
                latest = Some(frame);
            }
            if !window.frame_received
                && window.error.is_none()
                && window.started_at.elapsed() >= Duration::from_secs(25)
            {
                window.error = Some(format!(
                    "Frame pertama belum datang setelah 25 detik. Status terakhir: {}. Tekan Coba lagi atau Fallback eksternal.",
                    window.status
                ));
                window.status = "Timeout menunggu frame pertama".to_owned();
            }
            if let Some(frame) = latest {
                window.frame_received = true;
                window.error = None;
                frames_seen += 1;
                window.display_size = (frame.width, frame.height);
                let image = egui::ColorImage::from_rgba_unmultiplied(
                    [frame.width as usize, frame.height as usize],
                    &frame.rgba,
                );
                if let Some(texture) = &mut window.texture {
                    if texture.size() == [frame.width as usize, frame.height as usize] {
                        texture.set(image, egui::TextureOptions::LINEAR);
                    } else {
                        *texture = ctx.load_texture(
                            format!("embedded-{}", window.id),
                            image,
                            egui::TextureOptions::LINEAR,
                        );
                    }
                } else {
                    window.texture = Some(ctx.load_texture(
                        format!("embedded-{}", window.id),
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                }
                if window.error.is_none() {
                    window.status = format!(
                        "Embedded aktif {}x{}",
                        frame.width, frame.height
                    );
                }
                window.last_frame = Some(frame);
            }
        }
        self.frames_count += frames_seen;
        for text in clipboard_updates {
            self.clipboard_received = text;
            self.status = "Clipboard HP diterima".to_owned();
        }
        for (key, label, app, virtual_display) in fallback_requests {
            self.spawn_external(&key, &label, app.as_ref(), virtual_display);
        }
    }

    fn close_window(&mut self, id: u64) {
        if let Some(index) = self.windows.iter().position(|window| window.id == id) {
            let mut window = self.windows.remove(index);
            if let Some(handle) = &mut window.handle {
                handle.stop();
            }
            if self.active_window == Some(id) {
                self.active_window = self.windows.last().map(|window| window.id);
            }
            if let Some(index) = self
                .external
                .iter()
                .position(|app| app.package == window.key)
            {
                let mut app = self.external.remove(index);
                let _ = app.child.kill();
                let _ = app.child.wait();
            }
            self.status = format!("Jendela {} ditutup", window.label);
        }
    }

    fn restart_window(&mut self, id: u64) {
        let Some(serial) = self.serial.clone() else {
            self.status = "HP belum tersambung".to_owned();
            return;
        };
        let (width, height) = self.resolution();
        let control_enabled =
            self.keyboard_mode != InputMode::Disabled || self.mouse_mode != InputMode::Disabled;
        let dpi = self.dpi;
        if let Some(window) = self.windows.iter_mut().find(|window| window.id == id) {
            if let Some(handle) = &mut window.handle {
                handle.stop();
            }
            window.handle = Some(EmbeddedHandle::start(EmbeddedConfig {
                serial,
                package: window.app.as_ref().map(|app| app.package.clone()),
                virtual_display: window.virtual_display,
                width,
                height,
                dpi,
                control_enabled,
            }));
            window.texture = None;
            window.error = None;
            window.frame_received = false;
            window.last_frame = None;
            window.fallback_started = false;
            window.started_at = Instant::now();
            window.status = "Mencoba lagi sesi embedded...".to_owned();
            window.minimized = false;
            self.active_window = Some(id);
            self.focus_request = Some(id);
            self.status = format!("Mencoba lagi {} di dalam OrenDex...", window.label);
        }
    }


    fn active_handle(&self) -> Option<&EmbeddedHandle> {
        if let Some(id) = self.active_window {
            if let Some(window) = self.windows.iter().find(|window| window.id == id) {
                if let Some(handle) = &window.handle {
                    return Some(handle);
                }
            }
        }
        self.windows.iter().find_map(|window| window.handle.as_ref())
    }

    fn send_clipboard(&mut self, paste: bool) {
        if self.clipboard_text.is_empty() {
            self.status = "Teks clipboard kosong".to_owned();
            return;
        }
        let sequence = self.clipboard_seq;
        self.clipboard_seq += 1;
        let message =
            embedded::set_clipboard_message(sequence, paste, &self.clipboard_text.clone());
        let sent = self
            .active_handle()
            .map(|handle| handle.send_control(message));
        match sent {
            Some(result) => match result {
                Ok(()) => {
                    self.status = if paste {
                        "Clipboard dikirim menyang HP lan ditempel".to_owned()
                    } else {
                        "Clipboard dikirim menyang HP".to_owned()
                    }
                }
                Err(error) => self.status = format!("Clipboard gagal: {error}"),
            },
            None => {
                self.status =
                    "Clipboard butuh jendela embedded aktif. Bukak aplikasi dhisik.".to_owned()
            }
        }
    }

    fn get_clipboard(&mut self) {
        let sent = self
            .active_handle()
            .map(|handle| handle.send_control(embedded::get_clipboard_message()));
        match sent {
            Some(result) => match result {
                Ok(()) => self.status = "Njupuk clipboard saka HP...".to_owned(),
                Err(error) => self.status = format!("Clipboard gagal: {error}"),
            },
            None => {
                self.status =
                    "Clipboard butuh jendela embedded aktif. Bukak aplikasi dhisik.".to_owned()
            }
        }
    }

    fn screenshot_window(&mut self, id: u64) {
        let Some(window) = self.windows.iter().find(|window| window.id == id) else {
            return;
        };
        let Some(frame) = &window.last_frame else {
            self.status = "Screenshot durung isa: frame embedded durung teka".to_owned();
            return;
        };
        let dir = std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("Pictures"))
            .unwrap_or_else(|| PathBuf::from("."));
        if let Err(error) = std::fs::create_dir_all(&dir) {
            self.status = format!("Screenshot gagal gawe folder: {error}");
            return;
        }
        let safe_label: String = window
            .label
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '-' })
            .collect();
        let path = dir.join(format!(
            "orendex-{}-{}.png",
            safe_label,
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        ));
        match image::save_buffer(
            &path,
            &frame.rgba,
            frame.width,
            frame.height,
            image::ColorType::Rgba8,
        ) {
            Ok(()) => self.status = format!("Screenshot disimpen: {}", path.display()),
            Err(error) => self.status = format!("Screenshot gagal: {error}"),
        }
    }

    fn send_file_to_phone(&mut self, path: PathBuf) {
        let Some(serial) = self.serial.clone() else {
            self.status = "HP belum tersambung, file ora dikirim".to_owned();
            return;
        };
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".to_owned());
        self.status = format!("Ngirim {name} menyang HP...");
        let tx = self.bg_status_tx.clone();
        std::thread::spawn(move || {
            let remote_dir = "/sdcard/Download/OrenDex";
            let _ = Command::new("adb")
                .args(["-s", &serial, "shell", "mkdir", "-p", remote_dir])
                .status();
            let remote = format!("{remote_dir}/{name}");
            let result = Command::new("adb")
                .args(["-s", &serial, "push"])
                .arg(&path)
                .arg(&remote)
                .output();
            let message = match result {
                Ok(output) if output.status.success() => {
                    format!("File {name} wis dikirim menyang Download/OrenDex")
                }
                Ok(output) => format!(
                    "Kirim file {name} gagal: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
                Err(error) => format!("Kirim file {name} gagal: {error}"),
            };
            let _ = tx.send(message);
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
    DeleteMacro(usize),
    RunMacro,
    SendFilePath,
    CloseExternal(String),
    FocusWindow(u64),
    MinimizeWindow(u64),
    ToggleMaximizeWindow(u64),
    RetryWindow(u64),
    ScreenshotWindow(u64),
    ClipboardSend(bool),
    ClipboardGet,
    CloseWindow(u64),
    FallbackWindow(u64),
    BootRetry,
    BootEnterDesktop,
    FullReconnect,
    ForgetDevice,
    RootEnable,
    RootAction(&'static str, &'static str),
}

impl eframe::App for DexApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.update_desktop_window(ctx);
        if !self.boot_ready {
            let mut actions = Vec::new();
            self.show_boot_screen(ctx, &mut actions);
            for action in actions {
                self.handle_action(action);
            }
            if self.boot_pending {
                self.boot_pending = false;
                self.attempt_boot();
            }
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        self.launch_pending_open_app();
        self.prune_running();
        self.poll_windows(ctx);
        while let Ok(message) = self.bg_status_rx.try_recv() {
            if let Some(body) = message.strip_prefix("ROOT_STATUS\t") {
                if let Some(status) = parse_root_status(body) {
                    self.root_granted = status.granted;
                    self.root_status = status.message.clone();
                    self.status = status.message;
                    if self.root_granted {
                        let _ = companion_post("/root/action/notification-listener");
                        let _ = companion_post("/root/action/prepare-files");
                        self.refresh();
                    }
                }
            } else {
                self.status = message;
            }
        }
        let dropped: Vec<PathBuf> = ctx
            .input(|input| input.raw.dropped_files.clone())
            .into_iter()
            .filter_map(|file| file.path)
            .collect();
        for path in dropped {
            self.send_file_to_phone(path);
        }
        if self.last_perf.elapsed() >= Duration::from_secs(1) {
            let elapsed = self.last_perf.elapsed().as_secs_f32().max(0.001);
            self.fps = self.frames_count as f32 / elapsed;
            self.frames_count = 0;
            self.rss_mb = read_rss_mb();
            self.last_perf = Instant::now();
        }
        if self.panel == Panel::Notifications
            && self.companion_ok
            && self.last_notif_refresh.elapsed() >= Duration::from_secs(15)
        {
            self.last_notif_refresh = Instant::now();
            self.refresh_notifications();
        }
        self.ensure_textures(ctx);
        if self.last_refresh.elapsed() > Duration::from_secs(30) {
            self.last_refresh = Instant::now();
            self.refresh_battery();
        }
        if self.windows.is_empty() {
            ctx.request_repaint_after(Duration::from_secs(1));
        } else {
            ctx.request_repaint_after(Duration::from_millis(16));
        }

        let pinned = self.pinned_apps();
        let running: Vec<(u64, String, String, bool)> = self
            .windows
            .iter()
            .map(|window| {
                (
                    window.id,
                    window.label.clone(),
                    window.key.clone(),
                    window.minimized,
                )
            })
            .collect();
        let active_window = self.active_window;
        let external_running: Vec<(String, String)> = self
            .external
            .iter()
            .map(|app| (app.package.clone(), app.label.clone()))
            .collect();
        let mut actions: Vec<Action> = Vec::new();

        egui::TopBottomPanel::bottom("taskbar")
            .exact_height(72.0)
            .frame(
                egui::Frame::none()
                    .fill(Color32::from_rgba_unmultiplied(8, 14, 28, 218))
                    .stroke(Stroke::new(1.0, Color32::from_white_alpha(34)))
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
                    ] {
                        if ui.add_sized([42.0, 42.0], egui::Button::new(icon)).on_hover_text(tip).clicked() {
                            actions.push(Action::Key(code));
                        }
                    }
                    // Recents Android ing virtual display Flip3 kosong lan
                    // macet; nganggo panel jendela OrenDex dhewe.
                    if ui
                        .add_sized([42.0, 42.0], egui::Button::new("■"))
                        .on_hover_text("Jendela terbuka")
                        .clicked()
                    {
                        actions.push(Action::TogglePanel(Panel::Recents));
                    }
                    ui.separator();
                    for app in &pinned {
                        if app_button(ui, app, self.textures.get(&app.package), 48.0) {
                            actions.push(Action::Launch(app.clone()));
                        }
                    }
                    if !running.is_empty() || !external_running.is_empty() {
                        ui.separator();
                        for (id, label, key, minimized) in &running {
                            let is_active = active_window == Some(*id) && !minimized;
                            let fill = if is_active {
                                Color32::from_rgba_unmultiplied(59, 130, 246, 120)
                            } else {
                                Color32::from_rgba_unmultiplied(255, 255, 255, 22)
                            };
                            let button = egui::Button::new(
                                RichText::new(truncate_label(label, 12)).size(13.0),
                            )
                            .fill(fill)
                            .rounding(Rounding::same(12.0));
                            if ui
                                .add_sized([104.0, 44.0], button)
                                .on_hover_text(format!("Fokuskan {label} ({key})"))
                                .clicked()
                            {
                                actions.push(Action::FocusWindow(*id));
                            }
                        }
                        for (key, label) in &external_running {
                            if ui
                                .add_sized(
                                    [104.0, 42.0],
                                    egui::Button::new(format!("↗ {label} ✕")),
                                )
                                .on_hover_text("Tutup fallback scrcpy eksternal")
                                .clicked()
                            {
                                actions.push(Action::CloseExternal(key.clone()));
                            }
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
                        if ui
                            .button("🔌")
                            .on_hover_text("Pengelola sambungan")
                            .clicked()
                        {
                            actions.push(Action::TogglePanel(Panel::Connection));
                        }
                        if ui.button("⚙").on_hover_text("Pengaturan").clicked() {
                            actions.push(Action::TogglePanel(Panel::Settings));
                        }
                        if ui.button("📋").on_hover_text("Clipboard").clicked() {
                            actions.push(Action::TogglePanel(Panel::Clipboard));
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
                        ui.label(
                            RichText::new(format!("RAM {} MB", self.rss_mb))
                                .small()
                                .color(Color32::from_rgb(150, 190, 160)),
                        )
                        .on_hover_text(format!(
                            "RAM proses OrenDex • {:.0} fps embedded",
                            self.fps
                        ));
                        ui.label(RichText::new(&self.model).color(Color32::from_rgb(190, 205, 225)));
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                paint_wallpaper(ui, rect);

                ui.add_space(24.0);
                ui.horizontal(|ui| {
                    ui.add_space(28.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("OrenDex").size(34.0).strong().color(Color32::WHITE));
                        ui.label(
                            RichText::new("Desktop Android full Rust")
                                .size(17.0)
                                .color(Color32::from_rgb(190, 220, 255)),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                        ui.add_space(24.0);
                        if top_action_button(ui, "↻ Segarkan").clicked() {
                            actions.push(Action::Refresh);
                        }
                        if top_action_button(ui, "Desktop virtual").clicked() {
                            actions.push(Action::Desktop);
                        }
                        if top_action_button(ui, "Mirror HP").clicked() {
                            actions.push(Action::Mirror);
                        }
                        if top_action_button(ui, "Macro").clicked() {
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
                            ui.add_space(4.0);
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

        self.show_embedded_windows(ctx, &mut actions);
        self.show_panel(ctx, &mut actions);
        for action in actions {
            self.handle_action(action);
        }
    }
}

impl DexApp {

    fn show_embedded_windows(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let mouse_enabled = self.mouse_mode != InputMode::Disabled;
        let keyboard_enabled = self.keyboard_mode != InputMode::Disabled;
        for window in &mut self.windows {
            if window.minimized {
                continue;
            }
            let mut open = true;
            let aspect = window.display_size.0 as f32 / window.display_size.1.max(1) as f32;
            let screen = ctx.screen_rect();
            let cascade = ((window.id % 5) as f32) * 28.0;
            let mut builder = egui::Window::new(&window.label)
                // Id beda kanggo maximized/restore supaya egui ora
                // ngelingi rect maximized nalika pulih.
                .id(egui::Id::new((
                    "orendex-embedded",
                    window.id,
                    window.maximized,
                )))
                .open(&mut open)
                .resizable(false)
                .collapsible(false)
                .frame(
                    egui::Frame::none()
                        .fill(Color32::from_rgba_unmultiplied(11, 18, 34, 250))
                        .rounding(Rounding::same(16.0))
                        .stroke(Stroke::new(1.0, Color32::from_white_alpha(44)))
                        .inner_margin(egui::Margin::same(12.0)),
                )
                .min_size([420.0, 300.0]);
            if window.maximized {
                builder = builder
                    .fixed_pos(screen.min + Vec2::new(10.0, 10.0))
                    .fixed_size(Vec2::new(
                        (screen.width() - 20.0).max(420.0),
                        (screen.height() - 96.0).max(320.0),
                    ));
            } else {
                let pos = window.restore_pos.unwrap_or_else(|| {
                    egui::pos2(
                        screen.left() + 150.0 + cascade,
                        screen.top() + 56.0 + cascade,
                    )
                });
                let size = window.restore_size.unwrap_or(Vec2::new(960.0, 600.0));
                let size = Vec2::new(
                    size.x.clamp(420.0, (screen.width() - 20.0).max(420.0)),
                    size.y.clamp(300.0, (screen.height() - 96.0).max(300.0)),
                );
                window.restore_size = Some(size);
                builder = builder.default_pos(pos).fixed_size(size);
            }
            let response = builder.show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("−").on_hover_text("Minimalkan").clicked() {
                            actions.push(Action::MinimizeWindow(window.id));
                        }
                        let maximize_icon = if window.maximized { "❐" } else { "▢" };
                        if ui
                            .button(maximize_icon)
                            .on_hover_text(if window.maximized {
                                "Pulihkan ukuran"
                            } else {
                                "Maksimalkan"
                            })
                            .clicked()
                        {
                            actions.push(Action::ToggleMaximizeWindow(window.id));
                        }
                        if window.error.is_some() || !window.frame_received {
                            if ui.button("↻ Coba lagi").clicked() {
                                actions.push(Action::RetryWindow(window.id));
                            }
                        }
                        if ui.button("📷").on_hover_text("Screenshot jendela").clicked() {
                            actions.push(Action::ScreenshotWindow(window.id));
                        }
                        if ui
                            .button("Fallback eksternal")
                            .on_hover_text("Buka scrcpy eksternal secara eksplisit")
                            .clicked()
                        {
                            actions.push(Action::FallbackWindow(window.id));
                        }
                        ui.label(
                            RichText::new(&window.status)
                                .small()
                                .color(Color32::from_rgb(170, 200, 232)),
                        );
                    });
                    if let Some(error) = &window.error {
                        ui.colored_label(Color32::from_rgb(255, 150, 150), error);
                        ui.label("Embedded gagal. Tekan Coba lagi, atau Fallback eksternal bila tetap ingin membuka scrcpy terpisah.");
                    }
                    let available = ui.available_size();
                    let available = Vec2::new(available.x.max(320.0), available.y.max(220.0));
                    let mut size = available;
                    if size.x / size.y > aspect {
                        size.x = size.y * aspect;
                    } else {
                        size.y = size.x / aspect;
                    }
                    let (rect, response) =
                        ui.allocate_exact_size(size, egui::Sense::click_and_drag());
                    if let Some(texture) = &window.texture {
                        ui.painter().image(
                            texture.id(),
                            rect,
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            Color32::WHITE,
                        );
                    } else {
                        ui.painter().rect_filled(
                            rect,
                            Rounding::same(12.0),
                            Color32::from_rgb(8, 14, 26),
                        );
                        if window.error.is_none() && window.started_at.elapsed() < Duration::from_secs(25) {
                            let spinner_rect = egui::Rect::from_center_size(
                                rect.center() - Vec2::new(0.0, 34.0),
                                Vec2::splat(34.0),
                            );
                            ui.put(spinner_rect, egui::Spinner::new());
                        }
                        let elapsed = window.started_at.elapsed().as_secs();
                        let message = if window.error.is_some() {
                            "Embedded gagal — lihat pesan di atas".to_owned()
                        } else if elapsed >= 15 {
                            format!(
                                "Frame belum datang ({elapsed} dtk). {} Tekan Coba lagi atau Fallback eksternal.",
                                window.status
                            )
                        } else {
                            format!("{} ({elapsed} dtk)", window.status)
                        };
                        ui.painter().text(
                            rect.center() + Vec2::new(0.0, 16.0),
                            egui::Align2::CENTER_CENTER,
                            message,
                            egui::FontId::proportional(16.0),
                            Color32::WHITE,
                        );
                    }

                    if response.clicked() || response.drag_started() {
                        actions.push(Action::FocusWindow(window.id));
                    }
                    if mouse_enabled {
                        if let Some(handle) = &window.handle {
                            // Klik cendhak ora mesthi micu drag_started ing
                            // egui, dadi touch down/up dijupuk langsung saka
                            // pointer. Tanpa iki tap ing Galeri ora tekan HP.
                            let (pressed, released, pointer_pos) = ctx.input(|input| {
                                (
                                    input.pointer.primary_pressed(),
                                    input.pointer.primary_released(),
                                    input.pointer.interact_pos(),
                                )
                            });
                            let mapped = pointer_pos.and_then(|pointer| {
                                embedded::map_coordinate(
                                    (pointer.x, pointer.y),
                                    (rect.min.x, rect.min.y),
                                    (rect.width(), rect.height()),
                                    window.display_size,
                                )
                            });
                            if pressed && response.hovered() {
                                if let Some((x, y)) = mapped {
                                    window.touch_down = true;
                                    window.last_touch = Some((x, y));
                                    let _ = handle.send_control(embedded::touch_message(
                                        0,
                                        x,
                                        y,
                                        window.display_size.0,
                                        window.display_size.1,
                                        1,
                                    ));
                                }
                            } else if window.touch_down && !released {
                                if let Some((x, y)) = mapped {
                                    if window.last_touch != Some((x, y)) {
                                        window.last_touch = Some((x, y));
                                        let _ = handle.send_control(embedded::touch_message(
                                            2,
                                            x,
                                            y,
                                            window.display_size.0,
                                            window.display_size.1,
                                            1,
                                        ));
                                    }
                                }
                            }
                            if released && window.touch_down {
                                let (x, y) = mapped
                                    .or(window.last_touch)
                                    .unwrap_or((0, 0));
                                window.touch_down = false;
                                window.last_touch = None;
                                let _ = handle.send_control(embedded::touch_message(
                                    1,
                                    x,
                                    y,
                                    window.display_size.0,
                                    window.display_size.1,
                                    0,
                                ));
                            }
                            if response.hovered() {
                                let scroll = ctx.input(|input| input.smooth_scroll_delta);
                                if scroll.x.abs() > 0.1 || scroll.y.abs() > 0.1 {
                                    if let Some(pointer) = ctx.pointer_hover_pos() {
                                        if let Some((x, y)) = embedded::map_coordinate(
                                            (pointer.x, pointer.y),
                                            (rect.min.x, rect.min.y),
                                            (rect.width(), rect.height()),
                                            window.display_size,
                                        ) {
                                            let _ = handle.send_control(embedded::scroll_message(
                                                x,
                                                y,
                                                window.display_size.0,
                                                window.display_size.1,
                                                scroll.x / 40.0,
                                                scroll.y / 40.0,
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if !window.maximized {
                        let handle_rect = egui::Rect::from_min_size(
                            ui.max_rect().max - Vec2::splat(22.0),
                            Vec2::splat(22.0),
                        );
                        let resize = ui.interact(
                            handle_rect,
                            egui::Id::new(("orendex-resize", window.id)),
                            egui::Sense::drag(),
                        );
                        ui.painter().text(
                            handle_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            "◢",
                            egui::FontId::proportional(15.0),
                            Color32::from_rgb(170, 200, 232),
                        );
                        if resize.dragged() {
                            let delta = resize.drag_delta();
                            if let Some(size) = &mut window.restore_size {
                                size.x = (size.x + delta.x).clamp(420.0, 2400.0);
                                size.y = (size.y + delta.y).clamp(300.0, 1600.0);
                            }
                        }
                    }
                });
            if let Some(inner) = response {
                if !window.maximized {
                    window.restore_pos = Some(inner.response.rect.min);
                }
                if inner.response.clicked() {
                    actions.push(Action::FocusWindow(window.id));
                }
            }
            if !open {
                actions.push(Action::CloseWindow(window.id));
            }
        }

        if self.suppress_escape {
            self.suppress_escape = false;
        } else if keyboard_enabled && self.panel == Panel::None {
            if let Some(active_id) = self.active_window {
                if let Some(window) = self.windows.iter().find(|window| window.id == active_id) {
                    if !window.minimized {
                        if let Some(handle) = &window.handle {
                            let events = ctx.input(|input| input.events.clone());
                            for event in events {
                                match event {
                                    egui::Event::Text(text) => {
                                        if !text.is_empty() {
                                            let _ = handle.send_control(embedded::text_message(&text));
                                        }
                                    }
                                    egui::Event::Key {
                                        key,
                                        pressed,
                                        modifiers,
                                        ..
                                    } => {
                                        if let Some(keycode) = egui_key_to_android(key) {
                                            let mut meta = 0;
                                            if modifiers.shift {
                                                meta |= 1 | 64;
                                            }
                                            if modifiers.ctrl {
                                                meta |= 4096;
                                            }
                                            if modifiers.alt {
                                                meta |= 2 | 16;
                                            }
                                            let _ = handle.send_control(embedded::keycode_message(
                                                if pressed { 0 } else { 1 },
                                                keycode,
                                                meta,
                                            ));
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Some(id) = self.focus_request.take() {
            let maximized = self
                .windows
                .iter()
                .find(|window| window.id == id)
                .is_some_and(|window| window.maximized);
            ctx.memory_mut(|memory| {
                memory.areas_mut().move_to_top(egui::LayerId::new(
                    egui::Order::Middle,
                    egui::Id::new(("orendex-embedded", id, maximized)),
                ));
            });
        }
    }


    fn show_boot_screen(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        egui::CentralPanel::default()
            .frame(egui::Frame::none())
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                paint_wallpaper(ui, rect);
                ui.vertical_centered(|ui| {
                    ui.add_space((rect.height() * 0.18).max(70.0));
                    ui.label(
                        RichText::new("OrenDex")
                            .size(56.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.label(
                        RichText::new("Menyiapkan desktop Android embedded")
                            .size(18.0)
                            .color(Color32::from_rgb(190, 220, 255)),
                    );
                    ui.add_space(34.0);
                    egui::Frame::none()
                        .fill(Color32::from_rgba_unmultiplied(5, 22, 48, 220))
                        .rounding(Rounding::same(16.0))
                        .inner_margin(egui::Margin::same(22.0))
                        .show(ui, |ui| {
                            ui.set_width(620.0);
                            for (label, status) in [
                                ("Jendela", &self.window_status),
                                ("ADB / Device", &self.adb_status),
                                ("Companion Service", &self.companion_status),
                                ("Root (opsional)", &self.root_status),
                                ("Embedded Display", &self.embedded_status),
                            ] {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(label)
                                            .strong()
                                            .color(Color32::from_rgb(147, 197, 253)),
                                    );
                                    ui.label(RichText::new(status).color(Color32::WHITE));
                                });
                                ui.add_space(10.0);
                            }
                            if self.boot_pending {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label("Menghubungkan otomatis...");
                                });
                            }
                            if let Some(error) = &self.boot_error {
                                ui.colored_label(Color32::from_rgb(255, 170, 170), error);
                                ui.add_space(14.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Coba lagi").clicked() {
                                        actions.push(Action::BootRetry);
                                    }
                                    if ui.button("Sambung Ulang Penuh").clicked() {
                                        actions.push(Action::FullReconnect);
                                    }
                                    if ui.button("Masuk desktop").clicked() {
                                        actions.push(Action::BootEnterDesktop);
                                    }
                                });
                            }
                        });
                });
            });
    }

    fn show_connection(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let mut open = true;
        egui::Window::new("Pengelola sambungan")
            .open(&mut open)
            .anchor(egui::Align2::RIGHT_BOTTOM, [-18.0, -86.0])
            .fixed_size([520.0, Self::panel_height(ctx, 650.0)])
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.heading(&self.model);
                ui.label(format!(
                    "Device: {}",
                    self.serial.as_deref().unwrap_or("belum tersambung")
                ));
                ui.separator();
                ui.label(RichText::new("Companion / Android Application").strong());
                ui.label(&self.companion_status);
                ui.label(format!(
                    "HTTP lokal melalui ADB forward tcp:{COMPANION_PORT}"
                ));
                ui.add_space(10.0);
                ui.label(RichText::new("Embedded Display / scrcpy-server").strong());
                ui.label(&self.embedded_status);
                ui.label(format!(
                    "Sesi embedded aktif: {} • fallback eksternal: {}",
                    self.windows.len(),
                    self.external.len()
                ));
                ui.label(format!(
                    "Performa OrenDex: RAM {} MB • {:.0} fps embedded",
                    self.rss_mb, self.fps
                ));
                ui.label(format!("Jendela: {}", self.window_status));
                ui.separator();
                ui.label(RichText::new("Root / Magisk (opsional)").strong());
                ui.label(&self.root_status);
                ui.label(
                    "Root hanya memakai aksi tetap OrenDex; tidak ada shell bebas. Tanpa root, fallback non-root tetap jalan.",
                );
                if ui.button("Aktifkan / Cek Root").clicked() {
                    actions.push(Action::RootEnable);
                }
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(self.root_granted, egui::Button::new("Akses notifikasi"))
                        .clicked()
                    {
                        actions.push(Action::RootAction(
                            "notification-listener",
                            "akses notifikasi",
                        ));
                    }
                    if ui
                        .add_enabled(self.root_granted, egui::Button::new("Bangunkan HP"))
                        .clicked()
                    {
                        actions.push(Action::RootAction("wake", "bangunkan HP"));
                    }
                    if ui
                        .add_enabled(self.root_granted, egui::Button::new("Folder file"))
                        .clicked()
                    {
                        actions.push(Action::RootAction("prepare-files", "folder file"));
                    }
                    if ui
                        .add_enabled(self.root_granted, egui::Button::new("Screenshot root"))
                        .clicked()
                    {
                        actions.push(Action::RootAction("screenshot", "screenshot"));
                    }
                });
                ui.separator();
                if ui.button("Sambung Ulang Penuh").clicked() {
                    actions.push(Action::FullReconnect);
                }
                if ui.button("Putuskan / Lupakan Device").clicked() {
                    actions.push(Action::ForgetDevice);
                }
                ui.label(
                    "Sambung ulang membersihkan forward/session lama, memulai companion, forward ulang, lalu refresh aplikasi dan notifikasi.",
                );
            });
        if !open {
            self.panel = Panel::None;
        }
    }

    fn show_drawer(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>, t: f32) {
        let screen = ctx.screen_rect();
        let width = (screen.width() - 36.0).clamp(520.0, 1060.0);
        let height = (screen.height() - 112.0).clamp(420.0, 680.0);
        let slide = (1.0 - t) * 28.0;
        let alpha = (t * 242.0) as u8;
        let filtered: Vec<AndroidApp> = filter_apps(&self.apps, &self.search)
            .into_iter()
            .cloned()
            .collect();
        let total = self.apps.len();
        egui::Area::new(egui::Id::new("orendex-drawer"))
            .anchor(egui::Align2::LEFT_BOTTOM, [18.0, -86.0 + slide])
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(Color32::from_rgba_unmultiplied(12, 20, 38, alpha))
                    .rounding(Rounding::same(20.0))
                    .stroke(Stroke::new(1.0, Color32::from_white_alpha(42)))
                    .inner_margin(egui::Margin::same(20.0))
                    .show(ui, |ui| {
                        ui.set_width(width - 40.0);
                        ui.set_height(height - 40.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Semua aplikasi")
                                    .size(21.0)
                                    .strong()
                                    .color(Color32::WHITE),
                            );
                            ui.label(
                                RichText::new(format!("{total} aplikasi"))
                                    .color(Color32::from_rgb(160, 190, 225)),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button("✕").on_hover_text("Tutup").clicked() {
                                        actions.push(Action::TogglePanel(Panel::Drawer));
                                    }
                                    if ui.button("↻").on_hover_text("Segarkan").clicked() {
                                        actions.push(Action::Refresh);
                                    }
                                },
                            );
                        });
                        ui.add_space(10.0);
                        let search = ui.add(
                            egui::TextEdit::singleline(&mut self.search)
                                .id(egui::Id::new("drawer-search"))
                                .hint_text("Cari aplikasi...")
                                .desired_width(f32::INFINITY),
                        );
                        if self.drawer_focus_pending {
                            search.request_focus();
                            self.drawer_focus_pending = false;
                        }
                        ui.add_space(14.0);
                        if filtered.is_empty() {
                            ui.vertical_centered(|ui| {
                                ui.add_space(60.0);
                                ui.label("Tidak ada aplikasi yang cocok.");
                                ui.label(
                                    RichText::new(
                                        "Tekan ↻ untuk memuat ulang daftar dari HP.",
                                    )
                                    .small()
                                    .color(Color32::from_rgb(160, 190, 225)),
                                );
                            });
                            return;
                        }
                        let columns = (((width - 40.0) / 116.0).floor() as usize).clamp(4, 9);
                        egui::ScrollArea::vertical()
                            .max_height(height - 150.0)
                            .show(ui, |ui| {
                                egui::Grid::new("app-grid")
                                    .num_columns(columns)
                                    .spacing([10.0, 12.0])
                                    .show(ui, |ui| {
                                        for (index, app) in filtered.iter().enumerate() {
                                            if desktop_icon(
                                                ui,
                                                app,
                                                self.textures.get(&app.package),
                                            ) {
                                                actions.push(Action::Launch(app.clone()));
                                            }
                                            if (index + 1) % columns == 0 {
                                                ui.end_row();
                                            }
                                        }
                                    });
                            });
                    });
            });
    }

    fn panel_height(ctx: &egui::Context, desired: f32) -> f32 {
        desired.min((ctx.screen_rect().height() - 110.0).max(300.0))
    }

    fn show_panel(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        if self.panel == Panel::Drawer {
            let screen = ctx.screen_rect();
            let width = (screen.width() - 36.0).clamp(520.0, 1060.0);
            let height = (screen.height() - 112.0).clamp(420.0, 680.0);
            let drawer_rect = egui::Rect::from_min_size(
                egui::pos2(18.0, screen.height() - 86.0 - height),
                Vec2::new(width, height),
            );
            let (pressed, pos) = ctx.input(|input| {
                (input.pointer.primary_pressed(), input.pointer.interact_pos())
            });
            if pressed {
                if let Some(pos) = pos {
                    if !drawer_rect.contains(pos) && pos.y < screen.height() - 72.0 {
                        self.panel = Panel::None;
                    }
                }
            }
        }
        let drawer_t = ctx.animate_bool(
            egui::Id::new("drawer-anim"),
            self.panel == Panel::Drawer,
        );
        if drawer_t > 0.01 {
            self.show_drawer(ctx, actions, drawer_t);
        }
        match self.panel {
            Panel::None | Panel::Drawer => {}
            Panel::Notifications => {
                let mut open = true;
                egui::Window::new("Notifikasi")
                    .open(&mut open)
                    .anchor(egui::Align2::RIGHT_BOTTOM, [-18.0, -86.0])
                    .fixed_size([430.0, Self::panel_height(ctx, 560.0)])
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
                if !open {
                    self.panel = Panel::None;
                }
            }
            Panel::QuickSettings => {
                let mut open = true;
                egui::Window::new("Quick settings")
                    .open(&mut open)
                    .anchor(egui::Align2::RIGHT_BOTTOM, [-18.0, -86.0])
                    .fixed_size([430.0, Self::panel_height(ctx, 520.0)])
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
                        ui.add(egui::Slider::new(&mut self.volume, 0..=15));
                        if ui.button("Terapkan volume").clicked() {
                            actions.push(Action::ApplyVolume);
                        }
                    });
                if !open {
                    self.panel = Panel::None;
                }
            }
            Panel::Media => {
                let mut open = true;
                egui::Window::new("Media")
                    .open(&mut open)
                    .anchor(egui::Align2::RIGHT_BOTTOM, [-18.0, -86.0])
                    .fixed_size([390.0, Self::panel_height(ctx, 300.0)])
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
                if !open {
                    self.panel = Panel::None;
                }
            }
            Panel::Clipboard => {
                let has_window = !self.windows.is_empty();
                let mut open = true;
                egui::Window::new("Clipboard")
                    .open(&mut open)
                    .anchor(egui::Align2::RIGHT_BOTTOM, [-18.0, -86.0])
                    .fixed_size([460.0, Self::panel_height(ctx, 560.0)])
                    .resizable(false)
                    .collapsible(false)
                    .show(ctx, |ui| {
                        if !has_window {
                            ui.colored_label(
                                Color32::from_rgb(255, 200, 140),
                                "Clipboard liwat control socket scrcpy: bukak aplikasi embedded dhisik.",
                            );
                        }
                        ui.label(RichText::new("Teks menyang HP").strong());
                        ui.add(
                            egui::TextEdit::multiline(&mut self.clipboard_text)
                                .desired_rows(5)
                                .desired_width(f32::INFINITY)
                                .hint_text("Ketik utawa tempel teks ing kene..."),
                        );
                        ui.horizontal(|ui| {
                            if ui.button("Kirim menyang HP").clicked() {
                                actions.push(Action::ClipboardSend(false));
                            }
                            if ui.button("Kirim + tempel").clicked() {
                                actions.push(Action::ClipboardSend(true));
                            }
                        });
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Clipboard saka HP").strong());
                            if ui.button("Njupuk saka HP").clicked() {
                                actions.push(Action::ClipboardGet);
                            }
                        });
                        let mut received = self.clipboard_received.clone();
                        ui.add(
                            egui::TextEdit::multiline(&mut received)
                                .desired_rows(5)
                                .desired_width(f32::INFINITY)
                                .hint_text("Durung ana clipboard saka HP."),
                        );
                        if ui.button("Salin menyang clipboard laptop").clicked() {
                            ctx.copy_text(self.clipboard_received.clone());
                        }
                        ui.small("Owah-owahan clipboard ing HP uga dikirim otomatis nalika jendela embedded aktif.");
                    });
                if !open {
                    self.panel = Panel::None;
                }
            }
            Panel::Recents => {
                let mut open = true;
                let windows: Vec<(u64, String, bool)> = self
                    .windows
                    .iter()
                    .map(|window| (window.id, window.label.clone(), window.minimized))
                    .collect();
                egui::Window::new("Jendela terbuka")
                    .open(&mut open)
                    .anchor(egui::Align2::LEFT_BOTTOM, [18.0, -86.0])
                    .fixed_size([430.0, Self::panel_height(ctx, 420.0)])
                    .resizable(false)
                    .collapsible(false)
                    .show(ctx, |ui| {
                        if windows.is_empty() {
                            ui.label("Durung ana jendela aplikasi sing mbukak.");
                        }
                        for (id, label, minimized) in windows {
                            ui.horizontal(|ui| {
                                ui.label(if minimized {
                                    format!("{label} (minimal)")
                                } else {
                                    label.clone()
                                });
                                if ui.button("Fokus").clicked() {
                                    actions.push(Action::FocusWindow(id));
                                }
                                if ui.button("Tutup").clicked() {
                                    actions.push(Action::CloseWindow(id));
                                }
                            });
                        }
                    });
                if !open {
                    self.panel = Panel::None;
                }
            }
            Panel::Settings => self.show_settings(ctx, actions),
            Panel::Macro => self.show_macro(ctx, actions),
            Panel::Connection => self.show_connection(ctx, actions),
        }
    }

    fn show_settings(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let mut open = true;
        egui::Window::new("Pengaturan OrenDex")
            .open(&mut open)
            .anchor(egui::Align2::RIGHT_BOTTOM, [-18.0, -86.0])
            .fixed_size([520.0, Self::panel_height(ctx, 680.0)])
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
              egui::ScrollArea::vertical().show(ui, |ui| {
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
                ui.checkbox(&mut self.fullscreen, "Jendela embedded besar");
                ui.checkbox(&mut self.audio, "Audio hanya fallback eksternal");
                ui.checkbox(
                    &mut self.auto_fallback,
                    "Fallback eksternal otomatis bila embedded gagal",
                );
                ui.label("Embedded memakai input SDK scrcpy. UHID hanya berlaku pada fallback eksternal.");
                ui.separator();
                ui.heading("File, screenshot, clipboard");
                ui.label("Seret file menyang jendela OrenDex, utawa isi path file ing ngisor, kanggo ngirim menyang Download/OrenDex ing HP liwat ADB.");
                ui.text_edit_singleline(&mut self.file_path);
                if ui.button("Kirim file menyang HP").clicked() {
                    actions.push(Action::SendFilePath);
                }
                ui.label("Tombol 📷 ing jendela embedded nyimpen screenshot PNG menyang folder Pictures.");
                ui.label("Clipboard teks liwat panel 📋; butuh jendela embedded aktif.");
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
            });
        if !open {
            self.panel = Panel::None;
        }
    }

    fn show_macro(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let mut open = true;
        egui::Window::new("Macro / gaming dasar")
            .open(&mut open)
            .anchor(egui::Align2::LEFT_BOTTOM, [18.0, -86.0])
            .fixed_size([620.0, Self::panel_height(ctx, 640.0)])
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label("Macro dikirim lewat ADB. Ini bukan overlay FPS/gyro.");
                ui.label(RichText::new(&self.status).small());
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
                    ui.horizontal(|ui| {
                        if ui.button(format!("{name} ({} langkah)", steps.len())).clicked() {
                            actions.push(Action::LoadMacro(index));
                        }
                        if ui.button("Hapus").clicked() {
                            actions.push(Action::DeleteMacro(index));
                        }
                    });
                }
            });
        if !open {
            self.panel = Panel::None;
        }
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
                if self.panel == Panel::Drawer {
                    self.drawer_focus_pending = true;
                }
                if self.panel == Panel::Notifications && self.companion_ok {
                    self.refresh_notifications();
                }
            }
            Action::Refresh => self.refresh(),
            Action::Mirror => self.launch_embedded("__mirror__", "Mirror HP", None, false),
            Action::Desktop => self.launch_embedded("__desktop__", "Desktop virtual", None, true),
            Action::SelectDevice(device) => {
                for mut window in self.windows.drain(..) {
                    if let Some(handle) = &mut window.handle {
                        handle.stop();
                    }
                }
                self.active_window = None;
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
                self.status = format!("Langkah macro ditambah: {step}");
                self.macro_steps.push(step);
            }
            Action::ClearMacro => {
                self.macro_steps.clear();
                self.status = "Langkah macro dibersihkan".to_owned();
            }
            Action::SaveMacro => {
                if self.macro_steps.is_empty() {
                    self.status = "Tambah langkah macro dhisik sadurunge nyimpen profil".to_owned();
                    return;
                }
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
            Action::DeleteMacro(index) => {
                if index < self.macro_profiles.len() {
                    let (name, _) = self.macro_profiles.remove(index);
                    match save_macro_profiles(&self.macro_profiles) {
                        Ok(()) => self.status = format!("Profil macro {name} dihapus"),
                        Err(error) => {
                            self.status = format!("Gagal menghapus macro: {error}")
                        }
                    }
                }
            }
            Action::RunMacro => self.run_macro(),
            Action::SendFilePath => {
                let path = PathBuf::from(self.file_path.trim());
                if self.file_path.trim().is_empty() || !path.is_file() {
                    self.status = format!("File ora ketemu: {}", self.file_path.trim());
                } else {
                    self.send_file_to_phone(path);
                }
            }
            Action::CloseExternal(key) => {
                if let Some(index) = self.external.iter().position(|app| app.package == key) {
                    let mut app = self.external.remove(index);
                    let _ = app.child.kill();
                    let _ = app.child.wait();
                    self.status = format!("Fallback eksternal {} ditutup", app.label);
                }
            }
            Action::BootRetry => {
                self.boot_error = None;
                self.boot_pending = true;
            }
            Action::BootEnterDesktop => {
                self.boot_ready = true;
                self.boot_error = None;
            }
            Action::FullReconnect => self.full_reconnect(),
            Action::ForgetDevice => self.forget_device(),
            Action::RootEnable => self.enable_root(),
            Action::RootAction(action, label) => self.root_action(action, label),
            Action::FocusWindow(id) => {
                if let Some(window) = self.windows.iter_mut().find(|window| window.id == id) {
                    window.minimized = false;
                    self.active_window = Some(id);
                    self.focus_request = Some(id);
                }
            }
            Action::MinimizeWindow(id) => {
                if let Some(window) = self.windows.iter_mut().find(|window| window.id == id) {
                    window.minimized = true;
                    if self.active_window == Some(id) {
                        self.active_window = self
                            .windows
                            .iter()
                            .rev()
                            .find(|window| !window.minimized)
                            .map(|window| window.id);
                    }
                }
            }
            Action::ToggleMaximizeWindow(id) => {
                if let Some(window) = self.windows.iter_mut().find(|window| window.id == id) {
                    window.maximized = !window.maximized;
                    window.minimized = false;
                    self.active_window = Some(id);
                    self.focus_request = Some(id);
                }
            }
            Action::RetryWindow(id) => self.restart_window(id),
            Action::ScreenshotWindow(id) => self.screenshot_window(id),
            Action::ClipboardSend(paste) => self.send_clipboard(paste),
            Action::ClipboardGet => self.get_clipboard(),
            Action::CloseWindow(id) => self.close_window(id),
            Action::FallbackWindow(id) => {
                if let Some(window) = self.windows.iter().find(|window| window.id == id) {
                    let key = window.key.clone();
                    let label = window.label.clone();
                    let app = window.app.clone();
                    let virtual_display = window.virtual_display;
                    self.spawn_external(&key, &label, app.as_ref(), virtual_display);
                }
            }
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


fn android_keycode(code: &str) -> Option<i32> {
    Some(match code {
        "KEYCODE_HOME" => 3,
        "KEYCODE_BACK" => 4,
        "KEYCODE_APP_SWITCH" => 187,
        "KEYCODE_MEDIA_PLAY_PAUSE" => 85,
        "KEYCODE_MEDIA_NEXT" => 87,
        "KEYCODE_MEDIA_PREVIOUS" => 88,
        "KEYCODE_VOLUME_UP" => 24,
        "KEYCODE_VOLUME_DOWN" => 25,
        "KEYCODE_VOLUME_MUTE" => 164,
        _ => return None,
    })
}

fn egui_key_to_android(key: egui::Key) -> Option<i32> {
    Some(match key {
        egui::Key::ArrowUp => 19,
        egui::Key::ArrowDown => 20,
        egui::Key::ArrowLeft => 21,
        egui::Key::ArrowRight => 22,
        egui::Key::Enter => 66,
        egui::Key::Escape => 4,
        egui::Key::Backspace => 67,
        egui::Key::Delete => 112,
        egui::Key::Tab => 61,
        egui::Key::Home => 122,
        egui::Key::End => 123,
        egui::Key::PageUp => 92,
        egui::Key::PageDown => 93,
        _ => return None,
    })
}


fn apply_style(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = Color32::from_rgba_unmultiplied(13, 22, 40, 248);
    visuals.panel_fill = Color32::from_rgba_unmultiplied(10, 18, 34, 235);
    visuals.window_rounding = Rounding::same(16.0);
    visuals.menu_rounding = Rounding::same(12.0);
    visuals.window_stroke = Stroke::new(1.0, Color32::from_white_alpha(38));
    visuals.selection.bg_fill = Color32::from_rgb(37, 99, 235);
    visuals.hyperlink_color = Color32::from_rgb(125, 190, 255);
    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.rounding = Rounding::same(10.0);
    }
    visuals.widgets.inactive.bg_fill = Color32::from_rgba_unmultiplied(255, 255, 255, 18);
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgba_unmultiplied(255, 255, 255, 12);
    visuals.widgets.hovered.bg_fill = Color32::from_rgba_unmultiplied(255, 255, 255, 42);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgba_unmultiplied(255, 255, 255, 30);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.active.bg_fill = Color32::from_rgba_unmultiplied(59, 130, 246, 150);
    visuals.widgets.active.weak_bg_fill = Color32::from_rgba_unmultiplied(59, 130, 246, 110);
    ctx.set_visuals(visuals);
    ctx.style_mut(|style| {
        style.animation_time = 0.22;
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(12.0, 7.0);
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(14.5));
        style
            .text_styles
            .insert(egui::TextStyle::Heading, egui::FontId::proportional(22.0));
    });
}

fn paint_wallpaper(ui: &egui::Ui, rect: egui::Rect) {
    // Gradient mesh multi-stop alus tanpa lingkaran/oval gedhe. Warna
    // diinterpolasi per vertex supaya transisi ora katon flat utawa kaku.
    fn mix(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> Color32 {
        let t = t.clamp(0.0, 1.0);
        Color32::from_rgb(
            (a.0 as f32 + (b.0 as f32 - a.0 as f32) * t).round() as u8,
            (a.1 as f32 + (b.1 as f32 - a.1 as f32) * t).round() as u8,
            (a.2 as f32 + (b.2 as f32 - a.2 as f32) * t).round() as u8,
        )
    }
    fn wallpaper_color(x: f32, y: f32) -> Color32 {
        // Diagonal utama: navy peteng -> biru DeX -> indigo.
        let diagonal = (x * 0.72 + y * 0.28).clamp(0.0, 1.0);
        let base = if diagonal < 0.52 {
            mix((5, 18, 43), (8, 67, 119), diagonal / 0.52)
        } else {
            mix((8, 67, 119), (35, 32, 92), (diagonal - 0.52) / 0.48)
        };
        // Aksen teal alus ing ndhuwur-tengen lan violet ing ngisor-kiwa,
        // dicampur nganggo bobot Gaussian supaya ora ana pinggiran bentuk.
        let teal_weight = (-(((x - 0.86) * 1.7).powi(2) + ((y - 0.08) * 2.1).powi(2))).exp() * 0.34;
        let violet_weight = (-(((x - 0.08) * 1.55).powi(2) + ((y - 0.96) * 1.9).powi(2))).exp() * 0.30;
        let warm_weight = (-(((x - 0.58) * 2.4).powi(2) + ((y - 0.82) * 2.8).powi(2))).exp() * 0.10;
        let with_teal = mix(
            (base.r(), base.g(), base.b()),
            (13, 116, 128),
            teal_weight,
        );
        let with_violet = mix(
            (with_teal.r(), with_teal.g(), with_teal.b()),
            (76, 49, 145),
            violet_weight,
        );
        mix(
            (with_violet.r(), with_violet.g(), with_violet.b()),
            (154, 74, 35),
            warm_weight,
        )
    }

    const COLS: usize = 28;
    const ROWS: usize = 18;
    let mut mesh = egui::Mesh::default();
    for row in 0..=ROWS {
        let y = row as f32 / ROWS as f32;
        for col in 0..=COLS {
            let x = col as f32 / COLS as f32;
            mesh.colored_vertex(
                egui::pos2(
                    rect.left() + rect.width() * x,
                    rect.top() + rect.height() * y,
                ),
                wallpaper_color(x, y),
            );
        }
    }
    for row in 0..ROWS {
        for col in 0..COLS {
            let top_left = (row * (COLS + 1) + col) as u32;
            let top_right = top_left + 1;
            let bottom_left = top_left + (COLS + 1) as u32;
            let bottom_right = bottom_left + 1;
            mesh.add_triangle(top_left, top_right, bottom_left);
            mesh.add_triangle(top_right, bottom_right, bottom_left);
        }
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    // Vignette tipis ing ngisor kanggo mbantu kontras status/taskbar.
    let mut shade = egui::Mesh::default();
    shade.colored_vertex(
        egui::pos2(rect.left(), rect.bottom() - rect.height() * 0.24),
        Color32::TRANSPARENT,
    );
    shade.colored_vertex(
        egui::pos2(rect.right(), rect.bottom() - rect.height() * 0.24),
        Color32::TRANSPARENT,
    );
    shade.colored_vertex(
        rect.left_bottom(),
        Color32::from_rgba_unmultiplied(2, 8, 20, 92),
    );
    shade.colored_vertex(
        rect.right_bottom(),
        Color32::from_rgba_unmultiplied(2, 8, 20, 92),
    );
    shade.add_triangle(0, 1, 2);
    shade.add_triangle(1, 3, 2);
    ui.painter().add(egui::Shape::mesh(shade));
}

fn top_action_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(14.5).strong().color(Color32::WHITE))
            .fill(Color32::from_rgba_unmultiplied(4, 18, 38, 218))
            .stroke(Stroke::new(1.0, Color32::from_rgba_unmultiplied(147, 197, 253, 150)))
            .rounding(Rounding::same(11.0)),
    )
}

fn truncate_label(label: &str, max_chars: usize) -> String {
    if label.chars().count() <= max_chars {
        return label.to_owned();
    }
    let mut truncated: String = label.chars().take(max_chars.saturating_sub(1)).collect();
    truncated.push('…');
    truncated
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
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::click());
    let hover_t = ui.ctx().animate_bool(
        egui::Id::new(("app-hover", &app.package)),
        response.hovered() || response.is_pointer_button_down_on(),
    );
    if hover_t > 0.01 {
        let alpha = (hover_t * 46.0) as u8;
        ui.painter().rect_filled(
            rect,
            Rounding::same(14.0),
            Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
        );
    }
    let lift = hover_t * 2.0;
    let icon_rect = egui::Rect::from_center_size(
        rect.center() - Vec2::new(0.0, lift),
        Vec2::splat(size - 8.0),
    );
    if let Some(texture) = texture {
        ui.painter().image(
            texture.id(),
            icon_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        ui.painter()
            .rect_filled(icon_rect, Rounding::same(12.0), app_color(&app.package));
        ui.painter().text(
            icon_rect.center(),
            egui::Align2::CENTER_CENTER,
            initials(&app.label),
            egui::FontId::proportional(15.0),
            Color32::WHITE,
        );
    }
    response.on_hover_text(&app.label).clicked()
}

fn desktop_icon(ui: &mut egui::Ui, app: &AndroidApp, texture: Option<&TextureHandle>) -> bool {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(108.0, 94.0), egui::Sense::click());
    let hover_t = ui.ctx().animate_bool(
        egui::Id::new(("desktop-hover", &app.package)),
        response.hovered() || response.is_pointer_button_down_on(),
    );
    if hover_t > 0.01 {
        let alpha = (hover_t * 40.0) as u8;
        ui.painter().rect_filled(
            rect.shrink(2.0),
            Rounding::same(16.0),
            Color32::from_rgba_unmultiplied(255, 255, 255, alpha),
        );
    }
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.center().x, rect.top() + 34.0 - hover_t * 2.0),
        Vec2::splat(56.0),
    );
    if let Some(texture) = texture {
        ui.painter().image(
            texture.id(),
            icon_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        ui.painter()
            .rect_filled(icon_rect, Rounding::same(14.0), app_color(&app.package));
        ui.painter().text(
            icon_rect.center(),
            egui::Align2::CENTER_CENTER,
            initials(&app.label),
            egui::FontId::proportional(17.0),
            Color32::WHITE,
        );
    }
    let label = truncate_label(&app.label, 15);
    let label_pos = egui::pos2(rect.center().x, rect.bottom() - 14.0);
    ui.painter().text(
        label_pos + Vec2::new(0.0, 1.0),
        egui::Align2::CENTER_CENTER,
        &label,
        egui::FontId::proportional(13.5),
        Color32::from_black_alpha(140),
    );
    ui.painter().text(
        label_pos,
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(13.5),
        Color32::WHITE,
    );
    response.on_hover_text(&app.label).clicked()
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

fn parse_media_volume(output: &str) -> Option<u32> {
    // dumpsys audio: blok "- STREAM_MUSIC:" banjur baris
    // "Current: 1 (earpiece): 7\\70, 2 (speaker): 7\\70, ...".
    let mut in_music = false;
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed == "- STREAM_MUSIC:" {
            in_music = true;
            continue;
        }
        if in_music && trimmed.starts_with("- STREAM_") {
            break;
        }
        if in_music && trimmed.starts_with("Current:") {
            if let Some(speaker) = trimmed.split("2 (speaker):").nth(1) {
                let digits: String = speaker
                    .trim()
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if let Ok(value) = digits.parse::<u32>() {
                    return Some(value);
                }
            }
        }
    }
    None
}

fn parse_rss_mb(status: &str) -> u64 {
    status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|value| value.split_whitespace().next())
        .and_then(|value| value.parse::<u64>().ok())
        .map(|kb| kb / 1024)
        .unwrap_or(0)
}

fn read_rss_mb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .map(|status| parse_rss_mb(&status))
        .unwrap_or(0)
}

fn companion_get(path: &str) -> Option<String> {
    companion_get_timeout(path, 3)
}

fn companion_post(path: &str) -> Option<String> {
    companion_request("POST", path, 10)
}

fn companion_post_timeout(path: &str, timeout_secs: u64) -> Option<String> {
    companion_request("POST", path, timeout_secs)
}

fn companion_get_timeout(path: &str, timeout_secs: u64) -> Option<String> {
    companion_request("GET", path, timeout_secs)
}

fn companion_request(method: &str, path: &str, timeout_secs: u64) -> Option<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", COMPANION_PORT)).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(timeout_secs)))
        .ok()?;
    stream
        .set_write_timeout(Some(Duration::from_secs(timeout_secs)))
        .ok()?;
    let request = format!(
        "{method} {path} HTTP/1.0\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut response = String::new();
    stream.read_to_string(&mut response).ok()?;
    let (_, body) = response.split_once("\r\n\r\n")?;
    Some(body.to_owned())
}

struct RootStatus {
    granted: bool,
    message: String,
}

fn parse_root_status(output: &str) -> Option<RootStatus> {
    let fields: Vec<&str> = output.trim().split('\t').collect();
    if fields.len() < 5 {
        return None;
    }
    let su_present = fields[0] == "1";
    let enabled = fields[1] == "1";
    let granted = fields[2] == "1";
    let message = if granted {
        "Root aktif (uid 0)".to_owned()
    } else if !su_present {
        "Root tidak ditemukan; memakai mode non-root".to_owned()
    } else if !enabled {
        "Root tersedia tetapi belum diaktifkan; memakai mode non-root".to_owned()
    } else if fields[4].trim().is_empty() {
        "Root belum diizinkan; memakai mode non-root".to_owned()
    } else {
        fields[4].trim().to_owned()
    };
    Some(RootStatus { granted, message })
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

fn merge_apps(primary: Vec<AndroidApp>, fallback: Vec<AndroidApp>) -> Vec<AndroidApp> {
    let mut seen: HashSet<String> = primary.iter().map(|app| app.package.clone()).collect();
    let mut merged = primary;
    for app in fallback {
        if seen.insert(app.package.clone()) {
            merged.push(app);
        }
    }
    sort_apps(&mut merged);
    merged
}

fn filter_apps<'a>(apps: &'a [AndroidApp], query: &str) -> Vec<&'a AndroidApp> {
    let query = query.trim().to_lowercase();
    apps.iter()
        .filter(|app| {
            query.is_empty()
                || app.label.to_lowercase().contains(&query)
                || app.package.to_lowercase().contains(&query)
        })
        .collect()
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

fn parse_open_app(value: &str) -> Option<(String, Option<String>)> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let (package, activity) = match value.split_once('/') {
        Some((package, activity)) => {
            if activity.is_empty() {
                return None;
            }
            (package, Some(activity.to_owned()))
        }
        None => (value, None),
    };
    let valid_package = package.contains('.')
        && package
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_');
    let valid_activity = activity.as_ref().is_none_or(|activity| {
        activity
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '$')
    });
    if valid_package && valid_activity {
        Some((package.to_owned(), activity))
    } else {
        None
    }
}

fn parse_cli_open_app(args: &[String]) -> Result<Option<String>, String> {
    let mut open_app = None;
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        if arg == "--open-app" {
            let value = args
                .get(index + 1)
                .ok_or_else(|| "--open-app butuh package utawa package/activity".to_owned())?;
            if parse_open_app(value).is_none() {
                return Err(format!("Nilai --open-app tidak valid: {value}"));
            }
            open_app = Some(value.clone());
            index += 2;
            continue;
        }
        if let Some(value) = arg.strip_prefix("--open-app=") {
            if parse_open_app(value).is_none() {
                return Err(format!("Nilai --open-app tidak valid: {value}"));
            }
            open_app = Some(value.to_owned());
        }
        index += 1;
    }
    Ok(open_app)
}

fn print_apps() {
    let output = command_output("adb", &["devices"]).unwrap_or_default();
    let devices = parse_devices(&output);
    let serial = match std::env::var("ORENDEX_SERIAL") {
        Ok(requested) if devices.iter().any(|device| device == &requested) => requested,
        Ok(requested) => {
            eprintln!("ORENDEX_SERIAL {requested} ora ana ing daftar ADB");
            std::process::exit(1);
        }
        Err(_) => match devices.into_iter().next() {
            Some(serial) => serial,
            None => {
                eprintln!("HP belum terbaca ADB");
                std::process::exit(1);
            }
        },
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--list-apps") {
        print_apps();
        return Ok(());
    }
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!(
            "OrenDex Rust\n\nPakai:\n  orendex-rust\n  orendex-rust --open-app <package>\n  orendex-rust --open-app <package/activity>\n  orendex-rust --windowed\n  orendex-rust --list-apps\n\nOrenDex mbukak fullscreen; F11/Esc kanggo metu. --open-app mbukak aplikasi dadi jendela embedded sakwise boot rampung."
        );
        return Ok(());
    }
    let open_app = match parse_cli_open_app(&args) {
        Ok(open_app) => open_app,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    };
    let windowed = args.iter().any(|arg| arg == "--windowed");
    // Jendela kudu kebentuk maximized dhisik. Fullscreen dikirim nganggo
    // ViewportCommand sakwise frame pisanan; njaluk fullscreen langsung
    // ing builder nggawe jendela ilang ing niri/Wayland (bug 0.5.1).
    let viewport = egui::ViewportBuilder::default()
        .with_app_id("orendex")
        .with_title("OrenDex")
        .with_inner_size([1600.0, 960.0])
        .with_min_inner_size([900.0, 560.0])
        .with_visible(true)
        .with_fullscreen(false)
        .with_maximized(true);
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "OrenDex",
        options,
        Box::new(move |cc| {
            apply_style(&cc.egui_ctx);
            Ok(Box::new(DexApp::new(open_app, !windowed)))
        }),
    )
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
    fn merges_and_filters_apps() {
        let companion = parse_companion_apps(
            "com.whatsapp\t.Main\tWhatsApp\taGVsbG8=\ncom.example.user\t.Main\tAplikasi User\t\n",
        );
        let fallback = parse_apps("com.whatsapp/.Main\ncom.android.chrome/.Main\n");
        let merged = merge_apps(companion, fallback);
        assert_eq!(merged.len(), 3);
        let whatsapp = merged.iter().find(|app| app.package == "com.whatsapp").unwrap();
        assert!(whatsapp.icon_png.is_some());
        assert_eq!(filter_apps(&merged, "user").len(), 1);
        assert_eq!(filter_apps(&merged, "chrome").len(), 1);
        assert_eq!(filter_apps(&merged, "").len(), 3);
    }

    #[test]
    fn parses_media_volume_from_dumpsys() {
        let output = "- STREAM_RING:\n   Current: 2 (speaker): 5\\50\n- STREAM_MUSIC:\n   Muted: false\n   Current: 1 (earpiece): 7\\70, 2 (speaker): 9\\90, 4 (headset): 8\\80\n- STREAM_ALARM:\n   Current: 2 (speaker): 6\\60\n";
        assert_eq!(parse_media_volume(output), Some(9));
        assert_eq!(parse_media_volume("ora ana"), None);
    }

    #[test]
    fn parses_rss_mb() {
        assert_eq!(parse_rss_mb("Name:\torendex\nVmRSS:\t  67584 kB\n"), 66);
        assert_eq!(parse_rss_mb("ora ana"), 0);
    }

    #[test]
    fn parses_root_status() {
        let granted = parse_root_status("1\t1\t1\t0\tRoot aktif\n").unwrap();
        assert!(granted.granted);
        assert_eq!(granted.message, "Root aktif (uid 0)");
        let denied = parse_root_status("1\t1\t0\t\tRoot ditolak\n").unwrap();
        assert!(!denied.granted);
        assert_eq!(denied.message, "Root ditolak");
        assert!(parse_root_status("rusak").is_none());
    }

    #[test]
    fn parses_notifications_and_labels() {
        let items = parse_notifications("com.whatsapp\tBudi\tHalo\t14:30\nrusak\n");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Budi");
        assert_eq!(label_for_package("com.example.my_app"), "My App");
    }
    #[test]
    fn parses_open_app_cli() {
        assert_eq!(
            parse_open_app("com.sec.android.gallery3d"),
            Some(("com.sec.android.gallery3d".to_owned(), None))
        );
        assert_eq!(
            parse_open_app("com.sec.android.gallery3d/.GalleryActivity"),
            Some((
                "com.sec.android.gallery3d".to_owned(),
                Some(".GalleryActivity".to_owned())
            ))
        );
        assert_eq!(parse_open_app("galeri"), None);
        assert_eq!(parse_open_app("com.example/"), None);
        assert_eq!(
            parse_cli_open_app(&[
                "--open-app".to_owned(),
                "com.sec.android.gallery3d".to_owned(),
            ])
            .unwrap(),
            Some("com.sec.android.gallery3d".to_owned())
        );
        assert_eq!(
            parse_cli_open_app(&["--open-app=com.example.app/.Main".to_owned()]).unwrap(),
            Some("com.example.app/.Main".to_owned())
        );
        assert!(parse_cli_open_app(&["--open-app".to_owned()]).is_err());
    }

}
