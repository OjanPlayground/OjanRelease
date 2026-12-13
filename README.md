# OjanRelease

Katalog lokal untuk file rilis Android dan iOS (`.apk`, `.aab`, `.ipa`) di Mac. Anda bisa mencari berdasarkan aplikasi, versi, build, ID paket, atau nama file, lalu menampilkan file di Finder atau menyalin path-nya.

Dibuat dengan Tauri v2 (Rust) dan UI HTML/CSS/JS vanilla. Target macOS 26.

## Menjalankan

Kebutuhan: Rust (stable), Node.js 20+.

```bash
npm install
npm run dev      # mode development
npm test         # tes Rust
npm run build    # bundle: src-tauri/target/release/bundle/macos/OjanRelease.app
```

Tes baca-saja terhadap folder sungguhan (tidak mengubah file):

```bash
cd src-tauri && OJAN_REAL_DIR=~/Desktop cargo test --release real_dir -- --ignored --nocapture
```

## Cara kerja

- Saat pertama dibuka, pilih lokasi (Desktop dan Downloads ditawarkan sebagai saran). Pemindaian hanya berjalan di lokasi yang Anda pilih, rekursif, tanpa mengikuti symlink, dan melewati folder tersembunyi serta `node_modules`.
- **IPA**: membaca `Payload/<App>.app/Info.plist` (plist XML maupun biner) dari arsip. Hanya satu entri yang dibaca, maksimal 1 MB.
- **APK**: `aapt`/`aapt2 dump badging`. **AAB**: `bundletool dump manifest`.
- Jika metadata paket tidak bisa dibaca, versi dan build diisi dari nama file (contoh: `abanggas-customer-20261209-132937-v3.3.1+107.apk`). Setiap nilai diberi label sumbernya: *Dari paket*, *Dari nama file*, atau *Diisi manual*.
- File yang hilang ditandai “File tidak ditemukan”. Catatannya tetap disimpan.
- Alias menyatukan bundle ID iOS dan package ID Android di bawah satu nama aplikasi. File tidak pernah digabung hanya karena namanya mirip.
- Data (katalog, alias, catatan, lokasi, path tool) disimpan di `~/Library/Application Support/com.ojan.release/catalog.json`.
- File rilis hanya dibaca. Aplikasi tidak memindahkan, menyalin, mengubah, mengunggah, atau memasang paket.

## Tool metadata opsional

Katalog tetap berfungsi tanpa tool ini. OjanRelease tidak mengunduh atau memasangnya.

| Tool | Dideteksi otomatis di |
|------|-----------------------|
| `aapt2` / `aapt` | `$ANDROID_HOME`, `$ANDROID_SDK_ROOT`, `~/Library/Android/sdk/build-tools/*/`, `PATH`, `/opt/homebrew/bin`, `/usr/local/bin` |
| `bundletool` | `PATH`, `/opt/homebrew/bin`, `/usr/local/bin` |

Jika tidak terdeteksi, buka **Lokasi & tool** lalu pilih file tool-nya. Untuk bundletool, Anda bisa memilih executable atau `bundletool-all-*.jar`. File JAR dijalankan dengan `java -jar` (memakai `$JAVA_HOME/bin/java` atau `/usr/bin/java`). Setelah mengatur tool, klik **Pindai ulang**. File yang sebelumnya gagal dibaca akan dibaca ulang.

## Pintasan keyboard

`⌘F` cari · `↓`/`↑` pindah baris · `Enter` tampilkan di Finder · `⌘C` salin path · `⌘R` pindai ulang · `Esc` kosongkan pencarian.

## File utama

- `src-tauri/src/meta.rs`: pembacaan metadata (plist, aapt, bundletool, fallback nama file) beserta tesnya
- `src-tauri/src/lib.rs`: pemindaian, katalog, command Tauri, beserta tesnya
- `src/index.html`, `src/main.js`, `src/style.css`: UI
