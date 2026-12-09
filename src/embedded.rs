use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_PACKET_SIZE: usize = 16 * 1024 * 1024;
const DEVICE_META_SIZE: usize = 64;

#[derive(Clone, Debug)]
pub struct EmbeddedConfig {
    pub serial: String,
    pub package: Option<String>,
    pub virtual_display: bool,
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub control_enabled: bool,
}

#[derive(Debug)]
pub struct EmbeddedFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Clone, Debug)]
pub enum EmbeddedEvent {
    Status(String),
    Size(u32, u32),
    FirstFrame(u32, u32),
    Clipboard(String),
    Error(String),
    Ended(String),
}

#[derive(Default)]
struct Shared {
    sockets: Mutex<Vec<TcpStream>>,
    children: Mutex<Vec<Child>>,
    server_log: Mutex<VecDeque<String>>,
    serial: Mutex<Option<String>>,
    scid: Mutex<Option<u32>>,
}

impl Shared {
    fn add_socket(&self, socket: &TcpStream) {
        if let Ok(clone) = socket.try_clone() {
            if let Ok(mut sockets) = self.sockets.lock() {
                sockets.push(clone);
            }
        }
    }

    fn add_child(&self, child: Child) {
        if let Ok(mut children) = self.children.lock() {
            children.push(child);
        }
    }

    fn kill_children(&self) {
        if let Ok(mut children) = self.children.lock() {
            for child in children.iter_mut() {
                let _ = child.kill();
            }
            for child in children.iter_mut() {
                let _ = child.wait();
            }
            children.clear();
        }
    }

    fn shutdown_sockets(&self) {
        if let Ok(sockets) = self.sockets.lock() {
            for socket in sockets.iter() {
                let _ = socket.shutdown(Shutdown::Both);
            }
        }
    }

    fn push_log(&self, line: String) {
        if let Ok(mut log) = self.server_log.lock() {
            if log.len() >= 24 {
                log.pop_front();
            }
            log.push_back(line);
        }
    }

    fn log_tail(&self) -> String {
        self.server_log
            .lock()
            .map(|log| log.iter().cloned().collect::<Vec<_>>().join("\n"))
            .unwrap_or_default()
    }
}

pub struct EmbeddedHandle {
    pub frame_rx: Receiver<EmbeddedFrame>,
    pub event_rx: Receiver<EmbeddedEvent>,
    control_tx: Sender<Vec<u8>>,
    stop: Arc<AtomicBool>,
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    stopped: bool,
}

impl EmbeddedHandle {
    pub fn start(config: EmbeddedConfig) -> Self {
        let (frame_tx, frame_rx) = mpsc::sync_channel(2);
        let (event_tx, event_rx) = mpsc::channel();
        let (control_tx, control_rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Shared::default());
        let worker_stop = Arc::clone(&stop);
        let worker_shared = Arc::clone(&shared);
        let worker = thread::spawn(move || {
            let result = run_session(
                config,
                frame_tx,
                event_tx.clone(),
                control_rx,
                worker_stop,
                Arc::clone(&worker_shared),
            );
            match result {
                Ok(()) => {
                    let _ = event_tx.send(EmbeddedEvent::Ended(
                        "Sesi embedded berakhir".to_owned(),
                    ));
                }
                Err(error) => {
                    let tail = worker_shared.log_tail();
                    let message = if tail.trim().is_empty() {
                        error
                    } else {
                        format!("{error}\nLog scrcpy-server:\n{tail}")
                    };
                    let _ = event_tx.send(EmbeddedEvent::Error(message));
                }
            }
        });
        Self {
            frame_rx,
            event_rx,
            control_tx,
            stop,
            shared,
            worker: Some(worker),
            stopped: false,
        }
    }

    pub fn send_control(&self, message: Vec<u8>) -> Result<(), String> {
        self.control_tx
            .send(message)
            .map_err(|_| "Sesi embedded sudah berhenti".to_owned())
    }

    pub fn stop(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        self.stop.store(true, Ordering::SeqCst);
        self.shared.shutdown_sockets();
        self.shared.kill_children();
        remove_reverse(&self.shared);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for EmbeddedHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn remove_reverse(shared: &Shared) {
    let serial = shared.serial.lock().ok().and_then(|value| value.clone());
    let scid = shared.scid.lock().ok().and_then(|value| *value);
    if let (Some(serial), Some(scid)) = (serial, scid) {
        let socket = format!("localabstract:scrcpy_{scid:08x}");
        let _ = Command::new("adb")
            .args(["-s", &serial, "reverse", "--remove", &socket])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PacketHeader {
    Session {
        width: u32,
        height: u32,
        client_resized: bool,
    },
    Media {
        config: bool,
        key_frame: bool,
        pts: u64,
        size: usize,
    },
}

pub fn parse_packet_header(version_major: u32, header: &[u8; 12]) -> Result<PacketHeader, String> {
    let first = u64::from_be_bytes(header[0..8].try_into().unwrap());
    let second = u32::from_be_bytes(header[8..12].try_into().unwrap());
    if version_major >= 4 && first >> 63 == 1 {
        let flags = (first >> 32) as u32;
        let width = (first & 0xffff_ffff) as u32;
        let height = second;
        if width == 0 || height == 0 || width > 8192 || height > 8192 {
            return Err(format!("Ukuran sesi video tidak valid: {width}x{height}"));
        }
        return Ok(PacketHeader::Session {
            width,
            height,
            client_resized: flags & 1 == 1,
        });
    }

    let (config, key_frame, pts) = if version_major >= 4 {
        (
            first >> 62 & 1 == 1,
            first >> 61 & 1 == 1,
            first & ((1u64 << 61) - 1),
        )
    } else {
        (
            first >> 63 & 1 == 1,
            first >> 62 & 1 == 1,
            first & ((1u64 << 62) - 1),
        )
    };
    let size = second as usize;
    if size == 0 || size > MAX_PACKET_SIZE {
        return Err(format!("Ukuran paket video tidak valid: {size}"));
    }
    Ok(PacketHeader::Media {
        config,
        key_frame,
        pts,
        size,
    })
}

pub fn map_coordinate(
    pointer: (f32, f32),
    rect_min: (f32, f32),
    rect_size: (f32, f32),
    display_size: (u32, u32),
) -> Option<(i32, i32)> {
    if rect_size.0 <= 0.0 || rect_size.1 <= 0.0 || display_size.0 == 0 || display_size.1 == 0 {
        return None;
    }
    let x = (pointer.0 - rect_min.0) / rect_size.0;
    let y = (pointer.1 - rect_min.1) / rect_size.1;
    if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
        return None;
    }
    Some((
        (x * (display_size.0.saturating_sub(1)) as f32).round() as i32,
        (y * (display_size.1.saturating_sub(1)) as f32).round() as i32,
    ))
}

fn push_position(message: &mut Vec<u8>, x: i32, y: i32, width: u32, height: u32) {
    message.extend_from_slice(&x.to_be_bytes());
    message.extend_from_slice(&y.to_be_bytes());
    message.extend_from_slice(&(width.min(u16::MAX as u32) as u16).to_be_bytes());
    message.extend_from_slice(&(height.min(u16::MAX as u32) as u16).to_be_bytes());
}

pub fn touch_message(
    action: u8,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    buttons: u32,
) -> Vec<u8> {
    let mut message = Vec::with_capacity(32);
    message.push(2); // INJECT_TOUCH_EVENT
    message.push(action);
    message.extend_from_slice(&0u64.to_be_bytes()); // pointer id
    push_position(&mut message, x, y, width, height);
    let pressure: u16 = if action == 1 { 0 } else { u16::MAX };
    message.extend_from_slice(&pressure.to_be_bytes());
    message.extend_from_slice(&buttons.to_be_bytes()); // action button
    message.extend_from_slice(&buttons.to_be_bytes()); // buttons state
    message
}

fn encode_scroll(value: f32) -> i16 {
    let clamped = value.clamp(-16.0, 16.0);
    if clamped == 16.0 {
        i16::MAX
    } else if clamped == -16.0 {
        i16::MIN
    } else {
        (clamped / 16.0 * i16::MAX as f32).round() as i16
    }
}

pub fn scroll_message(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    hscroll: f32,
    vscroll: f32,
) -> Vec<u8> {
    let mut message = Vec::with_capacity(21);
    message.push(3); // INJECT_SCROLL_EVENT
    push_position(&mut message, x, y, width, height);
    message.extend_from_slice(&encode_scroll(hscroll).to_be_bytes());
    message.extend_from_slice(&encode_scroll(vscroll).to_be_bytes());
    message.extend_from_slice(&0u32.to_be_bytes());
    message
}

pub fn keycode_message(action: u8, keycode: i32, meta_state: i32) -> Vec<u8> {
    let mut message = Vec::with_capacity(14);
    message.push(0); // INJECT_KEYCODE
    message.push(action);
    message.extend_from_slice(&keycode.to_be_bytes());
    message.extend_from_slice(&0i32.to_be_bytes());
    message.extend_from_slice(&meta_state.to_be_bytes());
    message
}

pub fn text_message(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let len = bytes.len().min(300);
    let mut message = Vec::with_capacity(5 + len);
    message.push(1); // INJECT_TEXT
    message.extend_from_slice(&(len as u32).to_be_bytes());
    message.extend_from_slice(&bytes[..len]);
    message
}

pub fn start_app_message(package: &str) -> Vec<u8> {
    let bytes = package.as_bytes();
    let len = bytes.len().min(u8::MAX as usize);
    let mut message = Vec::with_capacity(2 + len);
    message.push(16); // START_APP
    message.push(len as u8);
    message.extend_from_slice(&bytes[..len]);
    message
}

pub fn back_message(action: u8) -> Vec<u8> {
    vec![4, action] // BACK_OR_SCREEN_ON
}

pub fn reset_video_message() -> Vec<u8> {
    vec![17] // RESET_VIDEO
}

pub fn get_clipboard_message() -> Vec<u8> {
    vec![8, 0] // GET_CLIPBOARD, copy_key=none
}

pub fn set_clipboard_message(sequence: u64, paste: bool, text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let len = bytes.len().min(256 * 1024);
    let mut message = Vec::with_capacity(14 + len);
    message.push(9); // SET_CLIPBOARD
    message.extend_from_slice(&sequence.to_be_bytes());
    message.push(u8::from(paste));
    message.extend_from_slice(&(len as u32).to_be_bytes());
    message.extend_from_slice(&bytes[..len]);
    message
}

fn parse_version(output: &str) -> Option<(String, u32)> {
    for token in output.split(|c: char| !(c.is_ascii_digit() || c == '.')) {
        let token = token.trim_matches('.');
        let mut parts = token.split('.');
        let Some(major) = parts.next().and_then(|v| v.parse::<u32>().ok()) else {
            continue;
        };
        if parts.next().is_some() {
            return Some((token.to_owned(), major));
        }
    }
    None
}

fn find_executable(name: &str) -> Option<PathBuf> {
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    [
        format!("/usr/local/bin/{name}"),
        format!("/usr/bin/{name}"),
        format!("/opt/homebrew/bin/{name}"),
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|path| path.is_file())
}

fn scrcpy_installation() -> Result<(PathBuf, String, u32, PathBuf), String> {
    let executable = std::env::var_os("ORENDEX_SCRCPY")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
        .or_else(|| find_executable("scrcpy"))
        .ok_or_else(|| "scrcpy tidak ditemukan di PATH".to_owned())?;
    let output = Command::new(&executable)
        .arg("--version")
        .output()
        .map_err(|error| format!("Gagal menjalankan scrcpy --version: {error}"))?;
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let (version, major) = parse_version(&text)
        .ok_or_else(|| format!("Versi scrcpy tidak terbaca: {}", text.trim()))?;
    if major < 3 {
        return Err(format!(
            "scrcpy {version} terlalu lama untuk virtual display embedded; perlu scrcpy 3.x atau lebih baru"
        ));
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(path) = std::env::var_os("SCRCPY_SERVER_PATH") {
        candidates.push(PathBuf::from(path));
    }
    let canonical = executable.canonicalize().unwrap_or_else(|_| executable.clone());
    for exe in [&executable, &canonical] {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.join("scrcpy-server"));
            candidates.push(parent.join("../share/scrcpy/scrcpy-server"));
            candidates.push(parent.join("../share/scrcpy/scrcpy-server.jar"));
        }
    }
    for path in [
        "/usr/local/share/scrcpy/scrcpy-server",
        "/usr/share/scrcpy/scrcpy-server",
        "/opt/homebrew/share/scrcpy/scrcpy-server",
        "/usr/local/share/scrcpy/scrcpy-server.jar",
        "/usr/share/scrcpy/scrcpy-server.jar",
    ] {
        candidates.push(PathBuf::from(path));
    }
    let server = candidates
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| {
            "File scrcpy-server tidak ditemukan. Set SCRCPY_SERVER_PATH ke file server dari instalasi scrcpy yang sama".to_owned()
        })?;
    Ok((executable, version, major, server))
}

fn command_checked(program: &str, args: &[String], what: &str) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|error| format!("{what} gagal dijalankan: {error}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        Err(format!(
            "{what} gagal: {} {}",
            stdout.trim(),
            stderr.trim()
        )
        .trim()
        .to_owned())
    }
}

fn random_scid() -> u32 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0x1234_5678);
    let mixed = nanos ^ ((std::process::id() as u64) << 17) ^ (nanos >> 23);
    let scid = (mixed as u32) & 0x7fff_ffff;
    if scid == 0 { 1 } else { scid }
}

fn accept_socket(
    listener: &TcpListener,
    stop: &AtomicBool,
    deadline: Instant,
    name: &str,
) -> Result<TcpStream, String> {
    loop {
        if stop.load(Ordering::SeqCst) {
            return Err("Sesi embedded dibatalkan".to_owned());
        }
        match listener.accept() {
            Ok((stream, _)) => {
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err(format!("Timeout menunggu socket {name} scrcpy-server"));
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(error) => return Err(format!("Gagal menerima socket {name}: {error}")),
        }
    }
}

struct Decoder {
    stdin: std::process::ChildStdin,
    child: Child,
    width: u32,
    height: u32,
    alive: Arc<AtomicBool>,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // Tandhani dhisik supaya thread stdout ora nglaporake EOF iki
        // minangka error nalika decoder pancen sengaja diganti/ditutup.
        self.alive.store(false, Ordering::SeqCst);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Ukuran output decoder: yuv420p mbutuhake dimensi genap, dadi ukuran
/// sesi ganjil dibunderake munggah banjur di-crop nalika konversi RGBA.
fn decoder_size(width: u32, height: u32) -> (u32, u32) {
    (width.next_multiple_of(2), height.next_multiple_of(2))
}

/// Argumen ffmpeg kanggo decode H.264 Annex B saka pipe kanthi latensi
/// endhek.
///
/// Sing paling penting: `-probesize 32 -analyzeduration 0`. Tanpa kuwi
/// ffmpeg ngenteni nganti megabytes data kanggo probing stream mentah,
/// dadi layar statis (Galeri) ora ngetokake frame pertama nganti suwe.
/// `-fflags nobuffer` sengaja ORA dienggo: ing tes pipe nyata kuwi malah
/// nahan frame. Filter `fps=` uga dicopot (raw H.264 tanpa timestamp);
/// wates 30 fps wis ditindakake server liwat `max_fps=30` lan frame
/// keluwihan dibuwang ing channel texture.
///
/// Output sengaja yuv420p, DUDU rgba: stream scrcpy saka Flip3 nggawa
/// metadata warna sing ora konsisten (colorspace `gbr` karo primaries/
/// trc bt709), lan konversi YUV->RGBA ing ffmpeg 9 gagal total
/// (`dst: unknown gbr bt709 ...`, `Error reinitializing filters!`,
/// error -38) sadurunge frame pertama metu. `setparams` + matriks/range
/// eksplisit ing `scale` mimpin metadata dadi BT.709 limited — format
/// nyata sing diencode MediaCodec — lan konversi menyang RGBA
/// ditindakake ing Rust (`yuv420p_to_rgba`). `scale` njamin ukuran
/// frame persis kaya sing diwaca thread stdout sanajan ukuran encode
/// beda.
fn decoder_args(width: u32, height: u32) -> Vec<String> {
    let (coded_width, coded_height) = decoder_size(width, height);
    vec![
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-flags".to_owned(),
        "low_delay".to_owned(),
        "-probesize".to_owned(),
        "32".to_owned(),
        "-analyzeduration".to_owned(),
        "0".to_owned(),
        "-f".to_owned(),
        "h264".to_owned(),
        "-i".to_owned(),
        "pipe:0".to_owned(),
        "-an".to_owned(),
        "-vf".to_owned(),
        format!(
            "setparams=range=limited:color_primaries=bt709:color_trc=bt709:colorspace=bt709,\
             scale={coded_width}:{coded_height}:flags=fast_bilinear\
             :in_color_matrix=bt709:in_range=limited\
             :out_color_matrix=bt709:out_range=limited,\
             format=yuv420p"
        ),
        "-fps_mode".to_owned(),
        "passthrough".to_owned(),
        "-flush_packets".to_owned(),
        "1".to_owned(),
        "-f".to_owned(),
        "rawvideo".to_owned(),
        "-pix_fmt".to_owned(),
        "yuv420p".to_owned(),
        "pipe:1".to_owned(),
    ]
}

/// Konversi siji frame yuv420p BT.709 limited-range menyang RGBA.
///
/// `coded_width`/`coded_height` yaiku dimensi frame saka ffmpeg (genap,
/// bisa luwih gedhe siji piksel tinimbang ukuran sesi ganjil);
/// `width`/`height` yaiku ukuran sesi sing ditampilke. Aritmetika
/// integer 16.16 supaya cepet ing laptop lawas.
fn yuv420p_to_rgba(
    yuv: &[u8],
    coded_width: u32,
    coded_height: u32,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let coded_w = coded_width as usize;
    let coded_h = coded_height as usize;
    let chroma_w = coded_w / 2;
    let y_plane = coded_w * coded_h;
    let u_plane = y_plane + chroma_w * (coded_h / 2);
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    for row in 0..height as usize {
        let y_row = row * coded_w;
        let c_row = (row / 2) * chroma_w;
        let out_row = row * width as usize * 4;
        for col in 0..width as usize {
            let y = i32::from(yuv[y_row + col]) - 16;
            let u = i32::from(yuv[y_plane + c_row + col / 2]) - 128;
            let v = i32::from(yuv[u_plane + c_row + col / 2]) - 128;
            // BT.709 limited: R=1.164Y+1.793V, G=1.164Y-0.213U-0.533V,
            // B=1.164Y+2.115U (koefisien x65536).
            let yy = 76_309 * y + 32_768;
            let out = out_row + col * 4;
            rgba[out] = ((yy + 117_489 * v) >> 16).clamp(0, 255) as u8;
            rgba[out + 1] = ((yy - 13_975 * u - 34_925 * v) >> 16).clamp(0, 255) as u8;
            rgba[out + 2] = ((yy + 138_602 * u) >> 16).clamp(0, 255) as u8;
            rgba[out + 3] = 255;
        }
    }
    rgba
}

fn spawn_decoder(
    width: u32,
    height: u32,
    frame_tx: SyncSender<EmbeddedFrame>,
    event_tx: Sender<EmbeddedEvent>,
    shared: Arc<Shared>,
) -> Result<Decoder, String> {
    let ffmpeg = find_executable("ffmpeg")
        .ok_or_else(|| "ffmpeg tidak ditemukan untuk decode H.264 embedded".to_owned())?;
    let mut child = Command::new(ffmpeg)
        .args(decoder_args(width, height))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Gagal menjalankan ffmpeg: {error}"))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "stdin ffmpeg tidak tersedia".to_owned())?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "stdout ffmpeg tidak tersedia".to_owned())?;
    let frame_event_tx = event_tx.clone();
    let alive = Arc::new(AtomicBool::new(true));
    let stderr_tail: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::new()));
    if let Some(stderr) = child.stderr.take() {
        let tail = Arc::clone(&stderr_tail);
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if let Ok(mut tail) = tail.lock() {
                    if tail.len() >= 8 {
                        tail.pop_front();
                    }
                    tail.push_back(line.clone());
                }
                let _ = event_tx.send(EmbeddedEvent::Status(format!("ffmpeg: {line}")));
            }
        });
    }
    let _ = shared;
    let stdout_alive = Arc::clone(&alive);
    thread::spawn(move || {
        let (coded_width, coded_height) = decoder_size(width, height);
        let frame_size = coded_width as usize * coded_height as usize * 3 / 2;
        let mut first_frame = true;
        loop {
            let mut yuv = vec![0u8; frame_size];
            if stdout.read_exact(&mut yuv).is_err() {
                // ffmpeg mati dhewe (dudu diganti/ditutup) sadurunge frame
                // pertama: laporke minangka error karo stderr pungkasan,
                // aja mung loading nganti timeout.
                if first_frame && stdout_alive.load(Ordering::SeqCst) {
                    // Wenehi wektu sedhela thread stderr ngrampungke baris
                    // pungkasan sadurunge tail diwaca.
                    thread::sleep(Duration::from_millis(150));
                    let tail = stderr_tail
                        .lock()
                        .map(|tail| tail.iter().cloned().collect::<Vec<_>>().join("\n"))
                        .unwrap_or_default();
                    let message = if tail.trim().is_empty() {
                        "Decoder ffmpeg berhenti sebelum frame pertama".to_owned()
                    } else {
                        format!("Decoder ffmpeg berhenti sebelum frame pertama:\n{tail}")
                    };
                    let _ = frame_event_tx.send(EmbeddedEvent::Error(message));
                }
                break;
            }
            if first_frame {
                first_frame = false;
                let _ = frame_event_tx.send(EmbeddedEvent::FirstFrame(width, height));
            }
            let frame = EmbeddedFrame {
                width,
                height,
                rgba: yuv420p_to_rgba(&yuv, coded_width, coded_height, width, height),
            };
            match frame_tx.try_send(frame) {
                Ok(()) | Err(TrySendError::Full(_)) => {}
                Err(TrySendError::Disconnected(_)) => break,
            }
        }
    });
    Ok(Decoder {
        stdin,
        child,
        width,
        height,
        alive,
    })
}

fn read_exact_vec(stream: &mut TcpStream, size: usize) -> Result<Vec<u8>, String> {
    let mut buffer = vec![0u8; size];
    stream
        .read_exact(&mut buffer)
        .map_err(|error| format!("Socket video terputus: {error}"))?;
    Ok(buffer)
}

fn run_video(
    mut stream: TcpStream,
    version_major: u32,
    initial_size: Option<(u32, u32)>,
    frame_tx: SyncSender<EmbeddedFrame>,
    event_tx: Sender<EmbeddedEvent>,
    stop: Arc<AtomicBool>,
    shared: Arc<Shared>,
    display_ready: Arc<AtomicBool>,
) -> Result<(), String> {
    let mut current_size = initial_size;
    if current_size.is_some() {
        display_ready.store(true, Ordering::SeqCst);
    }
    if let Some((width, height)) = current_size {
        let _ = event_tx.send(EmbeddedEvent::Size(width, height));
    }
    let mut decoder: Option<Decoder> = None;
    let mut config_packet: Option<Vec<u8>> = None;
    let mut announced_first_media = false;
    // Decoder mung diwenehi panganan wiwit keyframe: packet non-keyframe
    // sadurunge IDR (utawa sakwise config/ukuran anyar) ora isa didecode
    // lan mung nggawe ffmpeg error/buffering.
    let mut waiting_keyframe = true;

    while !stop.load(Ordering::SeqCst) {
        let header_vec = match read_exact_vec(&mut stream, 12) {
            Ok(header) => header,
            Err(error) => {
                if stop.load(Ordering::SeqCst) {
                    return Ok(());
                }
                return Err(error);
            }
        };
        let header: [u8; 12] = header_vec.try_into().unwrap();
        match parse_packet_header(version_major, &header)? {
            PacketHeader::Session { width, height, .. } => {
                // Virtual display wis digawe server; START_APP aman dikirim.
                display_ready.store(true, Ordering::SeqCst);
                if current_size != Some((width, height)) {
                    current_size = Some((width, height));
                    decoder = None;
                    waiting_keyframe = true;
                    let _ = event_tx.send(EmbeddedEvent::Size(width, height));
                    let _ = event_tx.send(EmbeddedEvent::Status(format!(
                        "Virtual display {width}x{height} siap; menunggu config/frame H.264..."
                    )));
                }
            }
            PacketHeader::Media {
                config,
                key_frame,
                size,
                ..
            } => {
                let payload = read_exact_vec(&mut stream, size)?;
                if config {
                    // Simpen SPS/PPS; ditulis menyang decoder bareng
                    // keyframe sabanjure supaya urutane mesthi bener.
                    config_packet = Some(payload);
                    waiting_keyframe = true;
                    let _ = event_tx.send(EmbeddedEvent::Status(
                        "Config H.264 diterima; menunggu keyframe...".to_owned(),
                    ));
                    continue;
                }
                if waiting_keyframe && !key_frame {
                    continue;
                }
                if !announced_first_media {
                    announced_first_media = true;
                    let _ = event_tx.send(EmbeddedEvent::Status(
                        "Packet video pertama diterima; decode frame pertama...".to_owned(),
                    ));
                }
                let Some((width, height)) = current_size else {
                    continue;
                };
                let respawn = decoder
                    .as_ref()
                    .is_none_or(|decoder| decoder.width != width || decoder.height != height);
                if respawn {
                    decoder = Some(spawn_decoder(
                        width,
                        height,
                        frame_tx.clone(),
                        event_tx.clone(),
                        Arc::clone(&shared),
                    )?);
                    let _ = event_tx.send(EmbeddedEvent::Status(format!(
                        "Decoder ffmpeg {width}x{height} jalan; menunggu frame pertama..."
                    )));
                }
                let decoder = decoder.as_mut().unwrap();
                if waiting_keyframe {
                    if let Some(config) = &config_packet {
                        decoder
                            .stdin
                            .write_all(config)
                            .map_err(|error| format!("Decoder menolak config H.264: {error}"))?;
                    }
                    waiting_keyframe = false;
                }
                decoder
                    .stdin
                    .write_all(&payload)
                    .map_err(|error| format!("Decoder H.264 berhenti: {error}"))?;
                let _ = decoder.stdin.flush();
            }
        }
    }
    Ok(())
}

fn drain_device_messages(mut stream: TcpStream, stop: Arc<AtomicBool>, event_tx: Sender<EmbeddedEvent>) {
    let mut one = [0u8; 1];
    while !stop.load(Ordering::SeqCst) {
        if stream.read_exact(&mut one).is_err() {
            break;
        }
        let result = match one[0] {
            0 => {
                // CLIPBOARD: u32 length + bytes
                let mut len = [0u8; 4];
                stream.read_exact(&mut len).and_then(|_| {
                    let size = u32::from_be_bytes(len) as usize;
                    if size > 1024 * 1024 {
                        return Err(io::Error::new(io::ErrorKind::InvalidData, "clipboard too large"));
                    }
                    let mut data = vec![0u8; size];
                    stream.read_exact(&mut data).map(|()| {
                        let text = String::from_utf8_lossy(&data).into_owned();
                        let _ = event_tx.send(EmbeddedEvent::Clipboard(text));
                    })
                })
            }
            1 => {
                // ACK_CLIPBOARD: u64 sequence
                let mut data = [0u8; 8];
                stream.read_exact(&mut data)
            }
            2 => {
                // UHID_OUTPUT: u16 id + u16 size + bytes
                let mut header = [0u8; 4];
                stream.read_exact(&mut header).and_then(|_| {
                    let size = u16::from_be_bytes([header[2], header[3]]) as usize;
                    let mut data = vec![0u8; size];
                    stream.read_exact(&mut data)
                })
            }
            _ => break,
        };
        if result.is_err() {
            break;
        }
    }
}


fn build_server_args(
    config: &EmbeddedConfig,
    version: &str,
    scid: u32,
    remote_server: &str,
) -> Vec<String> {
    let mut args = vec![
        "-s".to_owned(),
        config.serial.clone(),
        "shell".to_owned(),
        format!("CLASSPATH={remote_server}"),
        "app_process".to_owned(),
        "/".to_owned(),
        "com.genymobile.scrcpy.Server".to_owned(),
        version.to_owned(),
        format!("scid={scid:08x}"),
        "log_level=info".to_owned(),
        "tunnel_forward=false".to_owned(),
        // Eksplisit: dummy byte mung kanggo tunnel_forward, lan meta kudu
        // tetep dikirim supaya parser ora geser ing versi server apa wae.
        "send_dummy_byte=false".to_owned(),
        "send_device_meta=true".to_owned(),
        "send_stream_meta=true".to_owned(),
        "send_frame_meta=true".to_owned(),
        "video=true".to_owned(),
        "audio=false".to_owned(),
        format!("control={}", config.control_enabled),
        "video_codec=h264".to_owned(),
        "video_bit_rate=8000000".to_owned(),
        "max_fps=30".to_owned(),
        "stay_awake=true".to_owned(),
        "cleanup=true".to_owned(),
        "clipboard_autosync=true".to_owned(),
    ];
    if config.virtual_display {
        args.push(format!(
            "new_display={}x{}/{}",
            config.width, config.height, config.dpi
        ));
        args.push("vd_destroy_content=true".to_owned());
        // Desktop virtual tanpa aplikasi butuh dekorasi sistem supaya
        // launcher/taskbar Android nggambar frame; jendela aplikasi
        // tetep tanpa dekorasi dobel.
        args.push(format!(
            "vd_system_decorations={}",
            config.package.is_none()
        ));
    }
    args
}

fn run_session(
    config: EmbeddedConfig,
    frame_tx: SyncSender<EmbeddedFrame>,
    event_tx: Sender<EmbeddedEvent>,
    control_rx: Receiver<Vec<u8>>,
    stop: Arc<AtomicBool>,
    shared: Arc<Shared>,
) -> Result<(), String> {
    let (_scrcpy_exe, version, version_major, server_path) = scrcpy_installation()?;
    let scid = random_scid();
    if let Ok(mut serial) = shared.serial.lock() {
        *serial = Some(config.serial.clone());
    }
    if let Ok(mut value) = shared.scid.lock() {
        *value = Some(scid);
    }

    let _ = event_tx.send(EmbeddedEvent::Status(format!(
        "Menyiapkan embedded scrcpy {version}..."
    )));
    let remote_server = format!("/data/local/tmp/orendex-scrcpy-server-{scid:08x}.jar");
    command_checked(
        "adb",
        &[
            "-s".to_owned(),
            config.serial.clone(),
            "push".to_owned(),
            server_path.to_string_lossy().into_owned(),
            remote_server.clone(),
        ],
        "adb push scrcpy-server",
    )?;

    // Port 0 gives every embedded session a unique local forward port. Avoid
    // 28741 explicitly because that port belongs to the OrenDex companion.
    let listener = loop {
        let candidate = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|error| format!("Gagal membuka port lokal embedded: {error}"))?;
        if candidate
            .local_addr()
            .map(|addr| addr.port() != 28741)
            .unwrap_or(false)
        {
            break candidate;
        }
    };
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("Gagal mengatur listener embedded: {error}"))?;
    let local_port = listener
        .local_addr()
        .map_err(|error| format!("Port lokal embedded tidak terbaca: {error}"))?
        .port();
    let socket_name = format!("localabstract:scrcpy_{scid:08x}");
    let reverse_result = command_checked(
        "adb",
        &[
            "-s".to_owned(),
            config.serial.clone(),
            "reverse".to_owned(),
            socket_name.clone(),
            format!("tcp:{local_port}"),
        ],
        "adb reverse scrcpy",
    );
    if let Err(error) = reverse_result {
        return Err(error);
    }

    let _ = event_tx.send(EmbeddedEvent::Status(
        "Menunggu scrcpy-server nyambung...".to_owned(),
    ));
    let cleanup_reverse = |shared: &Shared| remove_reverse(shared);
    let server_args = build_server_args(&config, &version, scid, &remote_server);

    let mut server_child = match Command::new("adb")
        .args(&server_args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            cleanup_reverse(&shared);
            return Err(format!("Gagal menjalankan scrcpy-server: {error}"));
        }
    };
    if let Some(stdout) = server_child.stdout.take() {
        let shared_log = Arc::clone(&shared);
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                shared_log.push_log(line);
            }
        });
    }
    if let Some(stderr) = server_child.stderr.take() {
        let shared_log = Arc::clone(&shared);
        thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                shared_log.push_log(line);
            }
        });
    }
    shared.add_child(server_child);

    let deadline = Instant::now() + Duration::from_secs(20);
    let mut video = match accept_socket(&listener, &stop, deadline, "video") {
        Ok(stream) => stream,
        Err(error) => {
            cleanup_reverse(&shared);
            shared.kill_children();
            return Err(error);
        }
    };
    shared.add_socket(&video);

    let control = if config.control_enabled {
        match accept_socket(&listener, &stop, deadline, "control") {
            Ok(stream) => {
                shared.add_socket(&stream);
                Some(stream)
            }
            Err(error) => {
                cleanup_reverse(&shared);
                shared.kill_children();
                return Err(error);
            }
        }
    } else {
        None
    };
    drop(listener);

    let device_meta = read_exact_vec(&mut video, DEVICE_META_SIZE)?;
    let device_name = String::from_utf8_lossy(&device_meta)
        .trim_end_matches('\0')
        .trim()
        .to_owned();
    if !device_name.is_empty() {
        let _ = event_tx.send(EmbeddedEvent::Status(format!(
            "Embedded tersambung ke {device_name}"
        )));
    }

    let codec_header = if version_major >= 4 {
        read_exact_vec(&mut video, 4)?
    } else {
        read_exact_vec(&mut video, 12)?
    };
    let codec_id = u32::from_be_bytes(codec_header[0..4].try_into().unwrap());
    if codec_id == 0 {
        cleanup_reverse(&shared);
        shared.kill_children();
        return Err("scrcpy-server menonaktifkan stream video".to_owned());
    }
    if codec_id == 1 {
        cleanup_reverse(&shared);
        shared.kill_children();
        return Err("scrcpy-server melaporkan error konfigurasi video".to_owned());
    }
    if codec_id != 0x6832_3634 {
        cleanup_reverse(&shared);
        shared.kill_children();
        return Err(format!("Codec video bukan H.264: 0x{codec_id:08x}"));
    }
    let initial_size = if version_major >= 4 {
        None
    } else {
        let width = u32::from_be_bytes(codec_header[4..8].try_into().unwrap());
        let height = u32::from_be_bytes(codec_header[8..12].try_into().unwrap());
        if width == 0 || height == 0 {
            cleanup_reverse(&shared);
            shared.kill_children();
            return Err(format!("Ukuran video awal tidak valid: {width}x{height}"));
        }
        Some((width, height))
    };

    let display_ready = Arc::new(AtomicBool::new(version_major < 4));
    if let Some(control_stream) = control {
        let reader_stream = control_stream
            .try_clone()
            .map_err(|error| format!("Gagal clone socket control: {error}"))?;
        let reader_stop = Arc::clone(&stop);
        let reader_events = event_tx.clone();
        thread::spawn(move || drain_device_messages(reader_stream, reader_stop, reader_events));

        let mut writer = control_stream;
        let start_package = config.package.clone();
        let config_virtual_display = config.virtual_display;
        let writer_ready = Arc::clone(&display_ready);
        let writer_stop = Arc::clone(&stop);
        let writer_events = event_tx.clone();
        thread::spawn(move || {
            if start_package.is_none() && config_virtual_display {
                // Desktop virtual statis isa ora ngetokake frame pertama.
                // Enteni display, banjur HOME + reset video kanggo micu
                // encoder ngirim config/keyframe.
                let deadline = Instant::now() + Duration::from_secs(20);
                while !writer_ready.load(Ordering::SeqCst)
                    && !writer_stop.load(Ordering::SeqCst)
                    && Instant::now() < deadline
                {
                    thread::sleep(Duration::from_millis(50));
                }
                if writer_ready.load(Ordering::SeqCst)
                    && !writer_stop.load(Ordering::SeqCst)
                {
                    thread::sleep(Duration::from_millis(250));
                    let _ = writer.write_all(&keycode_message(0, 3, 0));
                    let _ = writer.write_all(&keycode_message(1, 3, 0));
                    let _ = writer.write_all(&reset_video_message());
                    let _ = writer.flush();
                    let _ = writer_events.send(EmbeddedEvent::Status(
                        "Desktop virtual dibangunkan; menunggu frame pertama...".to_owned(),
                    ));
                }
            }
            if let Some(package) = start_package {
                // scrcpy-server nolak START_APP yen virtual display durung
                // dikenal (mung ngenteni 1 detik ing njero server). Enteni
                // session packet pisanan dhisik, banjur kirim sepisan.
                // Nek display ora siap, aja ngirim START_APP buta: status
                // kudu jelas lan UI isa timeout/coba maneh.
                let deadline = Instant::now() + Duration::from_secs(20);
                while !writer_ready.load(Ordering::SeqCst)
                    && !writer_stop.load(Ordering::SeqCst)
                    && Instant::now() < deadline
                {
                    thread::sleep(Duration::from_millis(50));
                }
                if writer_stop.load(Ordering::SeqCst) {
                    // Sesi ditutup user; ora perlu error tambahan.
                } else if !writer_ready.load(Ordering::SeqCst) {
                    let _ = writer_events.send(EmbeddedEvent::Error(format!(
                        "Virtual display belum siap setelah 20 detik, START_APP {package} tidak dikirim."
                    )));
                } else {
                    thread::sleep(Duration::from_millis(250));
                    match writer
                        .write_all(&start_app_message(&package))
                        .and_then(|_| writer.flush())
                    {
                        Ok(()) => {
                            let _ = writer_events.send(EmbeddedEvent::Status(format!(
                                "START_APP {package} dikirim; menunggu frame pertama..."
                            )));
                        }
                        Err(error) => {
                            let _ = writer_events.send(EmbeddedEvent::Error(format!(
                                "Gagal mengirim START_APP {package}: {error}"
                            )));
                        }
                    }
                }
            }
            while let Ok(message) = control_rx.recv() {
                if writer.write_all(&message).is_err() {
                    break;
                }
                let _ = writer.flush();
            }
            let _ = writer.shutdown(Shutdown::Both);
        });
    } else {
        // Drain queued control messages so senders do not accumulate forever.
        thread::spawn(move || while control_rx.recv().is_ok() {});
    }

    let video_ready = Arc::clone(&display_ready);
    let video_stop = Arc::clone(&stop);
    let video_shared = Arc::clone(&shared);
    let video_event_tx = event_tx.clone();
    let video_thread = thread::spawn(move || {
        run_video(
            video,
            version_major,
            initial_size,
            frame_tx,
            video_event_tx,
            video_stop,
            video_shared,
            video_ready,
        )
    });

    let result = match video_thread.join() {
        Ok(result) => result,
        Err(_) => Err("Thread video embedded panic".to_owned()),
    };
    stop.store(true, Ordering::SeqCst);
    shared.shutdown_sockets();
    shared.kill_children();
    cleanup_reverse(&shared);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_v3_media_packet() {
        let mut header = [0u8; 12];
        header[0..8].copy_from_slice(&((1u64 << 62) | 12345).to_be_bytes());
        header[8..12].copy_from_slice(&999u32.to_be_bytes());
        assert_eq!(
            parse_packet_header(3, &header).unwrap(),
            PacketHeader::Media {
                config: false,
                key_frame: true,
                pts: 12345,
                size: 999,
            }
        );
    }

    #[test]
    fn parses_v4_session_and_config_packets() {
        let mut session = [0u8; 12];
        session[0..4].copy_from_slice(&0x8000_0001u32.to_be_bytes());
        session[4..8].copy_from_slice(&1280u32.to_be_bytes());
        session[8..12].copy_from_slice(&800u32.to_be_bytes());
        assert_eq!(
            parse_packet_header(4, &session).unwrap(),
            PacketHeader::Session {
                width: 1280,
                height: 800,
                client_resized: true,
            }
        );

        let mut config = [0u8; 12];
        config[0..8].copy_from_slice(&(1u64 << 62).to_be_bytes());
        config[8..12].copy_from_slice(&42u32.to_be_bytes());
        assert_eq!(
            parse_packet_header(5, &config).unwrap(),
            PacketHeader::Media {
                config: true,
                key_frame: false,
                pts: 0,
                size: 42,
            }
        );
    }

    #[test]
    fn serializes_control_messages() {
        let touch = touch_message(0, 100, 200, 1280, 800, 1);
        assert_eq!(touch.len(), 32);
        assert_eq!(touch[0], 2);
        assert_eq!(&touch[10..14], &100i32.to_be_bytes());
        assert_eq!(&touch[18..20], &1280u16.to_be_bytes());

        let scroll = scroll_message(10, 20, 1280, 800, 16.0, -16.0);
        assert_eq!(scroll.len(), 21);
        assert_eq!(&scroll[13..15], &i16::MAX.to_be_bytes());
        assert_eq!(&scroll[15..17], &i16::MIN.to_be_bytes());

        let start = start_app_message("com.sec.android.gallery3d");
        assert_eq!(start[0], 16);
        assert_eq!(start[1] as usize, "com.sec.android.gallery3d".len());
        assert_eq!(&start[2..], b"com.sec.android.gallery3d");
        assert_eq!(text_message("halo")[0], 1);
        assert_eq!(keycode_message(0, 66, 0).len(), 14);
        assert_eq!(get_clipboard_message(), vec![8, 0]);
        assert_eq!(reset_video_message(), vec![17]);
        let clip = set_clipboard_message(7, true, "halo");
        assert_eq!(clip[0], 9);
        assert_eq!(&clip[1..9], &7u64.to_be_bytes());
        assert_eq!(clip[9], 1);
        assert_eq!(&clip[10..14], &4u32.to_be_bytes());
        assert_eq!(&clip[14..], b"halo");
    }

    #[test]
    fn maps_coordinates() {
        assert_eq!(
            map_coordinate((150.0, 100.0), (50.0, 50.0), (200.0, 100.0), (1280, 800)),
            Some((640, 400))
        );
        assert_eq!(
            map_coordinate((10.0, 100.0), (50.0, 50.0), (200.0, 100.0), (1280, 800)),
            None
        );
    }

    #[test]
    fn server_args_are_explicit_for_scrcpy5() {
        let config = EmbeddedConfig {
            serial: "abc".to_owned(),
            package: Some("com.sec.android.gallery3d".to_owned()),
            virtual_display: true,
            width: 1280,
            height: 800,
            dpi: 200,
            control_enabled: true,
        };
        let args = build_server_args(&config, "5.0.1", 0x1234, "/data/local/tmp/s.jar");
        for expected in [
            "tunnel_forward=false",
            "send_dummy_byte=false",
            "send_device_meta=true",
            "send_stream_meta=true",
            "send_frame_meta=true",
            "new_display=1280x800/200",
            "vd_system_decorations=false",
            "clipboard_autosync=true",
            "control=true",
        ] {
            assert!(args.iter().any(|arg| arg == expected), "missing {expected}");
        }
    }

    #[test]
    fn decoder_args_are_low_latency() {
        let args = decoder_args(1280, 800);
        let joined = args.join(" ");
        // Probing stream mentah kudu dipateni, yen ora frame pertama
        // ketahan nganti megabytes data kekumpul.
        assert!(joined.contains("-probesize 32"), "{joined}");
        assert!(joined.contains("-analyzeduration 0"), "{joined}");
        assert!(joined.contains("-flags low_delay"), "{joined}");
        assert!(joined.contains("-fps_mode passthrough"), "{joined}");
        assert!(joined.contains("-flush_packets 1"), "{joined}");
        assert!(
            joined.contains("scale=1280:800:flags=fast_bilinear"),
            "{joined}"
        );
        // Metadata warna stream scrcpy ora konsisten (gbr + bt709) lan
        // konversi RGBA ffmpeg 9 gagal sadurunge frame pertama. Output
        // kudu yuv420p kanthi metadata dipin BT.709 limited; konversi
        // RGBA ditindakake ing Rust.
        assert!(joined.contains("setparams=range=limited"), "{joined}");
        assert!(joined.contains("colorspace=bt709"), "{joined}");
        assert!(joined.contains("in_color_matrix=bt709"), "{joined}");
        assert!(joined.contains("out_color_matrix=bt709"), "{joined}");
        assert!(joined.contains("format=yuv420p"), "{joined}");
        assert!(joined.contains("-pix_fmt yuv420p"), "{joined}");
        assert!(!joined.contains("rgba"), "{joined}");
        // nobuffer lan filter fps nahan frame ing pipe H.264 tanpa
        // timestamp; wates fps ditindakake server max_fps=30.
        assert!(!joined.contains("nobuffer"), "{joined}");
        assert!(!joined.contains("fps="), "{joined}");
        // Ukuran sesi ganjil dibunderake munggah kanggo yuv420p.
        assert_eq!(decoder_size(1279, 799), (1280, 800));
        assert_eq!(decoder_size(1280, 800), (1280, 800));
    }

    #[test]
    fn converts_yuv420p_bt709_limited_to_rgba() {
        // Ireng: Y=16, U=V=128. Putih: Y=235, U=V=128.
        let black = [16u8, 16, 16, 16, 128, 128];
        assert_eq!(
            yuv420p_to_rgba(&black, 2, 2, 2, 2),
            vec![0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255]
        );
        let white = [235u8, 235, 235, 235, 128, 128];
        assert_eq!(
            yuv420p_to_rgba(&white, 2, 2, 2, 2),
            vec![
                255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255
            ]
        );
        // Abang BT.709 limited kira-kira Y=63, U=102, V=240.
        let red = [63u8, 63, 63, 63, 102, 240];
        let rgba = yuv420p_to_rgba(&red, 2, 2, 2, 2);
        assert!(rgba[0] > 250, "{rgba:?}");
        assert!(rgba[1] < 8, "{rgba:?}");
        assert!(rgba[2] < 8, "{rgba:?}");
        assert_eq!(rgba[3], 255);
    }

    #[test]
    fn converts_yuv420p_with_odd_session_size_crop() {
        // Frame coded 4x2, sesi 3x1: output persis 3 piksel.
        let yuv = [235u8, 16, 235, 16, 235, 16, 235, 16, 128, 128, 128, 128];
        let rgba = yuv420p_to_rgba(&yuv, 4, 2, 3, 1);
        assert_eq!(rgba.len(), 3 * 4);
        assert_eq!(&rgba[0..4], &[255, 255, 255, 255]);
        assert_eq!(&rgba[4..8], &[0, 0, 0, 255]);
        assert_eq!(&rgba[8..12], &[255, 255, 255, 255]);
    }

    #[test]
    fn parses_scrcpy_version() {
        assert_eq!(
            parse_version("scrcpy 3.3.4 <https://github.com/Genymobile/scrcpy>"),
            Some(("3.3.4".to_owned(), 3))
        );
    }
}


pub fn prerequisite_status() -> Result<String, String> {
    let (_exe, version, _major, server) = scrcpy_installation()?;
    if find_executable("ffmpeg").is_none() {
        return Err("ffmpeg tidak ditemukan untuk decode embedded".to_owned());
    }
    Ok(format!(
        "scrcpy-server {version} siap ({})",
        server.display()
    ))
}
