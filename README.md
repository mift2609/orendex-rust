# OrenDex Rust

OrenDex adalah desktop Android ala Samsung DeX untuk Linux. Aplikasi desktop
ditulis dengan Rust (`eframe`/`egui`) dan memakai ADB + scrcpy. Aplikasi
pendamping Android menyediakan label aplikasi, ikon asli, dan notifikasi
melalui server lokal di HP.

OrenDex bukan Samsung DeX dan tidak menyalin kode/aset Android-Dex. Tampilan
dan alur penggunaannya dibuat menyerupai menu DeX: desktop, taskbar bawah,
app drawer di atas taskbar, panel notifikasi, quick settings, media, dan
pengaturan jendela.

## Fitur desktop

- Daftar dan pilihan device ADB.
- Koneksi Wi-Fi ADB dengan `adb connect` dan pairing.
- Desktop, ikon aplikasi pin, taskbar translucent, Back/Home/Recents.
- App drawer besar dengan pencarian dan grid ikon + label.
- Label dan ikon asli dari companion; fallback daftar aplikasi lewat ADB dan
  ikon inisial bila companion belum aktif.
- Setiap aplikasi dibuka sebagai jendela scrcpy display virtual sendiri.
- Mirror layar HP dan desktop virtual.
- Pilihan resolusi, DPI, fullscreen, audio, mode keyboard, dan mode mouse.
- Panel notifikasi dari companion.
- Quick settings Wi-Fi, Bluetooth, mode pesawat, kecerahan, dan volume media.
- Kontrol media previous/play-pause/next dan volume.
- Macro dasar tap/swipe/keyevent/text/sleep lewat ADB dengan profil lokal.

Macro OrenDex bukan overlay gaming, FPS mouse lock, atau gyro aim. Macro
hanya mengirim urutan input ADB ke HP.

## Syarat desktop

- Linux
- `adb`
- `scrcpy`
- HP Android dengan USB debugging atau Wireless debugging aktif

## Build desktop

Build sebaiknya dilakukan di mesin build terpisah:

```bash
cargo test --release
cargo build --release
./target/release/orendex-rust
```

Cek daftar aplikasi dari terminal:

```bash
./target/release/orendex-rust --list-apps
```

Pilih device tertentu:

```bash
ORENDEX_SERIAL=<serial-adb> ./target/release/orendex-rust
```

## Companion Android

Companion berada di folder `companion/` dengan package
`com.qiiin.orendex`. Companion menjalankan server hanya pada
`127.0.0.1:27183` di HP. Desktop mengaksesnya lewat:

```bash
adb forward tcp:27183 tcp:27183
```

Endpoint lokal:

- `/health` — status server.
- `/apps` — TSV package, activity, label asli, ikon PNG base64.
- `/notifications` — TSV package, judul, teks, waktu notifikasi.

Build APK debug:

```bash
cd companion
gradle assembleDebug
```

APK hasil build berada di:

```text
companion/app/build/outputs/apk/debug/app-debug.apk
```

Install manual hanya bila pengguna setuju:

```bash
adb install -r companion/app/build/outputs/apk/debug/app-debug.apk
```

Setelah install:

1. Buka **OrenDex Companion** di HP.
2. Tekan **Buka akses notifikasi**.
3. Aktifkan akses notifikasi untuk OrenDex Companion.
4. Kembali ke desktop OrenDex dan tekan **Segarkan**.

Tanpa izin notifikasi, daftar aplikasi dan ikon tetap dapat dibaca, tetapi
panel notifikasi kosong. Tanpa companion, desktop tetap bekerja dengan daftar
aplikasi dari ADB dan ikon inisial.

## Batasan

- OrenDex tidak mengganti SystemUI, launcher, framework, atau window manager
  Samsung. Karena itu perilakunya tidak 100% sama dengan Samsung DeX asli.
- Jendela aplikasi adalah jendela scrcpy dengan display virtual; pengelolaan
  jendela mengikuti desktop Linux dan scrcpy.
- Beberapa perintah quick settings dapat ditolak ROM Android tertentu.
- Companion tidak dipasang otomatis oleh aplikasi desktop.
- Data companion hanya melewati localhost HP dan ADB forward lokal.
