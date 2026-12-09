# OrenDex Rust

OrenDex adalah desktop Android ala Samsung DeX untuk Linux. Aplikasi desktop
ditulis dengan Rust (`eframe`/`egui`) dan memakai ADB + scrcpy. Aplikasi
pendamping Android menyediakan label aplikasi, ikon asli, dan notifikasi
melalui server lokal di HP.

OrenDex bukan Samsung DeX. Implementasinya clean-room: tidak membongkar,
mendecompile, menyalin kode/aset, atau mengambil komponen internal
Android-Dex maupun Samsung DeX. Perilaku publik yang terlihat pengguna
diamati sebagai referensi alur, lalu diimplementasikan sendiri dengan
protokol open-source scrcpy. Tampilannya menyerupai menu DeX: desktop,
taskbar bawah, app drawer di atas taskbar, panel notifikasi, quick
settings, media, dan pengaturan jendela.

## Fitur desktop

- Daftar dan pilihan device ADB.
- Koneksi Wi-Fi ADB dengan `adb connect` dan pairing.
- Membuka jendela maximized (`app_id` Wayland `orendex`, judul `OrenDex`),
  lalu meminta fullscreen setelah frame pertama supaya jendela tidak hilang
  di niri/Wayland. Bila fullscreen gagal, OrenDex tetap maximized dan
  statusnya tampil. F11/Esc untuk toggle/keluar fullscreen, `--windowed`
  bila ingin tetap maximized.
- Desktop wallpaper gradient mesh halus tanpa lingkaran besar, ikon pin
  dengan hover, taskbar translucent,
  Back/Home/Recents.
- App drawer besar beranimasi dengan pencarian, jumlah aplikasi, dan grid
  ikon + label responsif. Companion memakai `QUERY_ALL_PACKAGES` supaya
  aplikasi user tidak tersembunyi package visibility Android 11+, lalu
  hasilnya digabung dengan daftar ADB sebagai pengaman.
- Label dan ikon asli dari companion; fallback daftar aplikasi lewat ADB dan
  ikon inisial bila companion belum aktif.
- Boot/connection screen otomatis memeriksa ADB/device, memulai companion
  bila terpasang, forward port companion `28741`, dan memeriksa embedded
  display sebelum masuk desktop. Error ditampilkan dengan tombol coba lagi.
- Setiap aplikasi dibuka sebagai jendela embedded di dalam OrenDex, bukan
  jendela scrcpy eksternal. Jendela dapat digeser, diubah ukurannya,
  diminimalkan, dimaksimalkan/dipulihkan, difokuskan dari taskbar, dan
  ditutup. Loading state, error, tombol Coba lagi, dan fallback eksternal
  eksplisit tampil di dalam jendela. `START_APP` dikirim setelah session
  packet virtual display pertama supaya tidak ditolak server.
- Mirror layar HP dan desktop virtual juga tampil embedded.
- Input klik/drag/swipe, scroll, Back/Home/Recents, keyboard dasar, dan teks
  diteruskan melalui control socket scrcpy.
- Panel pengelola sambungan menampilkan status companion HTTP/ADB forward
  `28741`, status embedded display/scrcpy-server, model device, tombol
  Putuskan/Lupakan Device, dan Sambung Ulang Penuh.
- Pilihan resolusi, DPI, ukuran jendela embedded, mode keyboard, dan mode
  mouse. Audio embedded belum diteruskan; audio hanya tersedia pada fallback
  eksternal eksplisit.
- Panel notifikasi dari companion, dimuat ulang otomatis tiap 15 detik
  selama panel terbuka.
- Clipboard teks laptop↔HP lewat control socket scrcpy (panel 📋);
  butuh jendela embedded aktif. Perubahan clipboard HP dikirim otomatis
  selama sesi embedded berjalan.
- Seret file ke jendela OrenDex untuk mengirimnya ke
  `Download/OrenDex` di HP lewat ADB.
- Tombol 📷 di jendela embedded menyimpan screenshot PNG ke folder
  Pictures laptop.
- Indikator RAM proses OrenDex di taskbar dan RAM/FPS embedded di
  pengelola sambungan.
- Quick settings Wi-Fi, Bluetooth, mode pesawat, kecerahan, dan volume media.
- Kontrol media previous/play-pause/next dan volume.
- Macro dasar tap/swipe/keyevent/text/sleep lewat ADB dengan profil lokal.

Macro OrenDex bukan overlay gaming, FPS mouse lock, atau gyro aim. Macro
hanya mengirim urutan input ADB ke HP.

## Syarat desktop

- Linux
- `adb`
- `scrcpy` 3.x atau lebih baru beserta file `scrcpy-server` dari instalasi
  yang sama
- `ffmpeg` untuk decode H.264 embedded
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

Buka aplikasi langsung sebagai jendela embedded setelah boot selesai
(berguna untuk shortcut desktop dan pengujian otomatis tanpa klik mouse):

```bash
./target/release/orendex-rust --open-app com.sec.android.gallery3d
./target/release/orendex-rust --open-app com.sec.android.gallery3d/.GalleryActivity
```

Pilih device tertentu:

```bash
ORENDEX_SERIAL=<serial-adb> ./target/release/orendex-rust
```

## Companion Android

Companion berada di folder `companion/` dengan package
`com.qiiin.orendex`. Companion menjalankan server hanya pada
`127.0.0.1:28741` di HP. Desktop mengaksesnya lewat:

```bash
adb forward tcp:28741 tcp:28741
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
- Jendela aplikasi adalah display virtual scrcpy-server yang dirender sebagai
  texture egui di dalam OrenDex. OrenDex menjalankan server yang cocok dengan
  versi `scrcpy` lokal, memakai ADB reverse dengan port lokal unik per sesi,
  membaca stream H.264, mendecode lewat ffmpeg, dan mengirim input melalui
  control socket. Port lokal embedded tidak memakai port companion `28741`.
- Fallback scrcpy eksternal hanya dibuka bila pengguna menekan tombolnya atau
  mengaktifkan fallback otomatis di pengaturan.
- Input embedded memakai protokol SDK scrcpy, bukan UHID. UHID hanya berlaku
  pada fallback eksternal.
- Beberapa perintah quick settings dapat ditolak ROM Android tertentu.
- Companion tidak dipasang otomatis oleh aplikasi desktop.
- Clipboard tidak bekerja tanpa jendela embedded aktif, karena jalurnya
  control socket scrcpy, bukan companion. Kirim file hanya satu arah
  laptop→HP lewat drag-and-drop; belum ada penjelajah file HP.
### Root opsional (Magisk)

Companion dapat memakai root secara opsional bila HP memiliki Magisk/`su`.
Aktifkan dari tombol **Aktifkan / cek root** di companion atau **Aktifkan /
Cek Root** di Pengelola sambungan OrenDex, lalu setujui prompt Magisk di HP.
Status root tampil di boot screen dan Pengelola sambungan.

Root hanya menjalankan aksi tetap yang sudah ditentukan OrenDex: memeriksa
`uid`, mengaktifkan listener notifikasi OrenDex, membangunkan HP, menyiapkan
folder `Download/OrenDex`, screenshot ke folder tersebut, restart companion,
dan query tetap daftar aplikasi launchable untuk menemukan aplikasi yang
disembunyikan package visibility. Tidak ada endpoint shell bebas dan tidak ada
parameter perintah dari jaringan. Companion tetap bind ke `127.0.0.1:28741`
dan hanya diakses desktop lewat ADB forward lokal.

Bila `su` tidak ada atau izin ditolak, OrenDex tetap berjalan non-root:
daftar aplikasi/ikon companion, notifikasi dengan akses manual, embedded
display, input, clipboard, dan fallback ADB tetap tersedia. Sambung Ulang
Penuh memakai aksi restart companion root hanya bila root sebelumnya sudah
diizinkan; bila tidak, companion dimulai lewat jalur ADB biasa.
- Data companion hanya melewati localhost HP dan ADB forward lokal.
