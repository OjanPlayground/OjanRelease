mod meta;

use meta::{Meta, Tools};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, State};
use walkdir::WalkDir;

const MAX_NOTE: usize = 2000;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub roots: Vec<String>,
    pub files: Vec<String>,
    pub aapt_path: Option<String>,
    pub bundletool_path: Option<String>,
    /// app key (package/bundle ID, or file-name app name) → user alias.
    pub aliases: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Manual {
    pub version: Option<String>,
    pub build: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub path: String,
    pub file_name: String,
    pub format: String,
    pub size: u64,
    pub modified: i64,
    pub missing: bool,
    pub meta: Meta,
    pub manual: Manual,
    pub note: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Problem {
    pub path: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    pub finished_at: i64,
    pub found: usize,
    pub reread: usize,
    pub missing: usize,
    pub problems: Vec<Problem>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Store {
    settings: Settings,
    entries: BTreeMap<String, Entry>,
    report: Option<Report>,
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn skip_dir(e: &walkdir::DirEntry) -> bool {
    e.file_type().is_dir() && e.file_name().to_str().is_some_and(|n| n.starts_with('.') || n == "node_modules")
}

fn covered(s: &Settings, path: &str) -> bool {
    s.files.iter().any(|f| f == path) || s.roots.iter().any(|r| Path::new(path).starts_with(r))
}

/// Walks the chosen roots (symlinks are not followed) and refreshes entries.
/// Files that vanished keep their record and are flagged `missing`.
pub fn scan(
    settings: &Settings,
    tools: &Tools,
    old: &BTreeMap<String, Entry>,
    mut progress: impl FnMut(usize, usize, &str),
) -> (BTreeMap<String, Entry>, Report) {
    let mut report = Report::default();
    let mut found: BTreeSet<PathBuf> = BTreeSet::new();
    // Paths we could not list: entries under them are not marked missing.
    let mut unreadable: Vec<PathBuf> = Vec::new();

    for root in &settings.roots {
        let rp = Path::new(root);
        if !rp.is_dir() {
            report.problems.push(Problem { path: root.clone(), message: "Folder tidak ditemukan.".into() });
            continue;
        }
        let walker = WalkDir::new(rp).follow_links(false).into_iter().filter_entry(|e| e.depth() == 0 || !skip_dir(e));
        for item in walker {
            match item {
                Ok(e) => {
                    if e.file_type().is_file() && meta::format_of(e.path()).is_some() {
                        found.insert(e.into_path());
                    }
                }
                Err(err) => {
                    let p = err.path().map(Path::to_path_buf).unwrap_or_else(|| rp.to_path_buf());
                    let message = err.io_error().map_or_else(|| err.to_string(), meta::io_message);
                    report.problems.push(Problem { path: p.display().to_string(), message });
                    unreadable.push(p);
                }
            }
        }
    }
    for f in &settings.files {
        if Path::new(f).is_file() {
            found.insert(PathBuf::from(f));
        }
    }

    let total = found.len();
    let mut entries = old.clone();
    for (i, p) in found.iter().enumerate() {
        let key = p.to_string_lossy().into_owned();
        progress(i, total, &key);
        let prev = old.get(&key);
        let mut e = prev.cloned().unwrap_or_else(|| Entry {
            path: key.clone(),
            file_name: p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            format: meta::format_of(p).unwrap_or("").into(),
            ..Default::default()
        });
        e.missing = false;
        let (size, modified) = fs::metadata(p).map_or((0, 0), |md| {
            let m = md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
            (md.len(), m)
        });
        // Files whose metadata failed are retried every scan (tool may be configured now).
        let unchanged = prev.is_some_and(|o| !o.missing && o.size == size && o.modified == modified && o.meta.issue.is_none());
        e.size = size;
        e.modified = modified;
        if !unchanged {
            e.meta = meta::read_meta(p, tools);
            report.reread += 1;
        }
        entries.insert(key, e);
    }
    progress(total, total, "");

    for (k, e) in entries.iter_mut() {
        let p = Path::new(k);
        if !found.contains(p) && !unreadable.iter().any(|u| p.starts_with(u)) {
            e.missing = true;
        }
    }
    report.found = total;
    report.missing = entries.values().filter(|e| e.missing).count();
    report.finished_at = now();
    (entries, report)
}

// ---------- app state & commands ----------

struct AppState {
    store: Mutex<Store>,
    scanning: AtomicBool,
    file: PathBuf,
}

impl AppState {
    fn lock(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Write-then-rename so a crash never leaves a half-written catalog.
    fn save(&self, s: &Store) -> Result<(), String> {
        let tmp = self.file.with_extension("json.tmp");
        let data = serde_json::to_vec_pretty(s).map_err(|e| e.to_string())?;
        fs::write(&tmp, data).and_then(|_| fs::rename(&tmp, &self.file)).map_err(|e| format!("Gagal menyimpan katalog: {e}"))
    }
}

fn tools_for(s: &Settings) -> Tools {
    Tools {
        aapt: s.aapt_path.as_ref().map(PathBuf::from).or_else(meta::detect_aapt),
        bundletool: s.bundletool_path.as_ref().map(PathBuf::from).or_else(meta::detect_bundletool),
    }
}

#[derive(Serialize)]
struct ToolStatus {
    aapt: Option<String>,
    bundletool: Option<String>,
}

#[derive(Serialize)]
struct Snapshot {
    entries: Vec<Entry>,
    settings: Settings,
    report: Option<Report>,
    scanning: bool,
    tools: ToolStatus,
    suggested: Vec<String>,
}

fn snapshot(state: &AppState) -> Snapshot {
    let s = state.lock();
    let t = tools_for(&s.settings);
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    Snapshot {
        entries: s.entries.values().cloned().collect(),
        settings: s.settings.clone(),
        report: s.report.clone(),
        scanning: state.scanning.load(Ordering::SeqCst),
        tools: ToolStatus {
            aapt: t.aapt.map(|p| p.display().to_string()),
            bundletool: t.bundletool.map(|p| p.display().to_string()),
        },
        suggested: ["Desktop", "Downloads"].iter().map(|d| home.join(d)).filter(|p| p.is_dir()).map(|p| p.display().to_string()).collect(),
    }
}

fn mutate(state: &AppState, f: impl FnOnce(&mut Store) -> Result<(), String>) -> Result<Snapshot, String> {
    {
        let mut s = state.lock();
        f(&mut s)?;
        state.save(&s)?;
    }
    Ok(snapshot(state))
}

fn clean(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

#[tauri::command]
fn get_state(state: State<AppState>) -> Snapshot {
    snapshot(&state)
}

#[tauri::command]
fn add_sources(state: State<AppState>, folders: Vec<String>, files: Vec<String>) -> Result<Snapshot, String> {
    mutate(&state, |s| {
        for f in folders {
            if !Path::new(&f).is_dir() {
                return Err(format!("Bukan folder: {f}"));
            }
            if !s.settings.roots.contains(&f) {
                s.settings.roots.push(f);
            }
        }
        for f in files {
            if !Path::new(&f).is_file() || meta::format_of(Path::new(&f)).is_none() {
                return Err(format!("Bukan file APK, AAB, atau IPA: {f}"));
            }
            if !s.settings.files.contains(&f) {
                s.settings.files.push(f);
            }
        }
        Ok(())
    })
}

#[tauri::command]
fn remove_source(state: State<AppState>, path: String) -> Result<Snapshot, String> {
    mutate(&state, |s| {
        s.settings.roots.retain(|r| r != &path);
        s.settings.files.retain(|f| f != &path);
        let settings = s.settings.clone();
        s.entries.retain(|k, _| covered(&settings, k));
        Ok(())
    })
}

#[tauri::command]
fn start_scan(app: AppHandle, state: State<AppState>) -> Result<(), String> {
    if state.scanning.swap(true, Ordering::SeqCst) {
        return Err("Pemindaian sedang berjalan.".into());
    }
    let (settings, old) = {
        let s = state.lock();
        (s.settings.clone(), s.entries.clone())
    };
    std::thread::spawn(move || {
        let tools = tools_for(&settings);
        let mut last = Instant::now() - Duration::from_secs(1);
        let (entries, report) = scan(&settings, &tools, &old, |done, total, file| {
            if done == total || last.elapsed() >= Duration::from_millis(50) {
                last = Instant::now();
                let _ = app.emit("scan-progress", serde_json::json!({ "done": done, "total": total, "file": file }));
            }
        });
        let st = app.state::<AppState>();
        {
            let mut s = st.lock();
            // Keep notes/manual values typed during the scan, and drop sources removed meanwhile.
            let mut merged = BTreeMap::new();
            for (k, mut e) in entries {
                if !covered(&s.settings, &k) {
                    continue;
                }
                if let Some(cur) = s.entries.get(&k) {
                    e.note = cur.note.clone();
                    e.manual = cur.manual.clone();
                }
                merged.insert(k, e);
            }
            s.entries = merged;
            s.report = Some(report);
            if let Err(e) = st.save(&s) {
                eprintln!("{e}");
            }
        }
        st.scanning.store(false, Ordering::SeqCst);
        let _ = app.emit("scan-done", ());
    });
    Ok(())
}

#[tauri::command]
fn set_note(state: State<AppState>, path: String, note: String) -> Result<Snapshot, String> {
    mutate(&state, |s| {
        let e = s.entries.get_mut(&path).ok_or("File tidak ada di katalog.")?;
        e.note = note.trim().chars().take(MAX_NOTE).collect();
        Ok(())
    })
}

#[tauri::command]
fn set_manual(state: State<AppState>, path: String, version: Option<String>, build: Option<String>) -> Result<Snapshot, String> {
    mutate(&state, |s| {
        let e = s.entries.get_mut(&path).ok_or("File tidak ada di katalog.")?;
        e.manual = Manual { version: clean(version), build: clean(build) };
        Ok(())
    })
}

#[tauri::command]
fn set_alias(state: State<AppState>, key: String, alias: Option<String>) -> Result<Snapshot, String> {
    mutate(&state, |s| {
        match clean(alias) {
            Some(a) => s.settings.aliases.insert(key, a),
            None => s.settings.aliases.remove(&key),
        };
        Ok(())
    })
}

#[tauri::command]
fn set_tool_path(state: State<AppState>, kind: String, path: Option<String>) -> Result<Snapshot, String> {
    let path = clean(path);
    if let Some(p) = &path {
        if !Path::new(p).is_file() {
            return Err(format!("File tool tidak ditemukan: {p}"));
        }
    }
    mutate(&state, |s| {
        match kind.as_str() {
            "aapt" => s.settings.aapt_path = path,
            "bundletool" => s.settings.bundletool_path = path,
            _ => return Err("Jenis tool tidak dikenal.".into()),
        }
        Ok(())
    })
}

fn catalog_path(state: &AppState, path: &str) -> Result<(), String> {
    if !state.lock().entries.contains_key(path) {
        return Err("File tidak ada di katalog.".into());
    }
    Ok(())
}

#[tauri::command]
fn reveal(state: State<AppState>, path: String) -> Result<(), String> {
    catalog_path(&state, &path)?;
    if !Path::new(&path).exists() {
        return Err("File tidak ditemukan di lokasi ini.".into());
    }
    Command::new("/usr/bin/open").arg("-R").arg(&path).status().map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
fn copy_path(state: State<AppState>, path: String) -> Result<(), String> {
    catalog_path(&state, &path)?;
    let mut child = Command::new("/usr/bin/pbcopy").stdin(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    child.stdin.take().unwrap().write_all(path.as_bytes()).map_err(|e| e.to_string())?;
    child.wait().map_err(|e| e.to_string())?;
    Ok(())
}

fn load_store(file: &Path) -> Store {
    let Ok(bytes) = fs::read(file) else { return Store::default() };
    serde_json::from_slice(&bytes).unwrap_or_else(|_| {
        // Keep the unreadable catalog aside instead of overwriting it.
        let _ = fs::rename(file, file.with_extension(format!("corrupt-{}.json", now())));
        Store::default()
    })
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            fs::create_dir_all(&dir)?;
            let file = dir.join("catalog.json");
            app.manage(AppState { store: Mutex::new(load_store(&file)), scanning: AtomicBool::new(false), file });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            add_sources,
            remove_source,
            start_scan,
            set_note,
            set_manual,
            set_alias,
            set_tool_path,
            reveal,
            copy_path
        ])
        .run(tauri::generate_context!())
        .expect("gagal menjalankan OjanRelease");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(roots: &[&Path]) -> Settings {
        Settings { roots: roots.iter().map(|p| p.display().to_string()).collect(), ..Default::default() }
    }

    #[test]
    fn same_name_in_two_folders_and_missing_after_scan() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a"), d.path().join("b/deep"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let name = "abanggas-customer-20261209-132937-v3.3.1+107.apk";
        fs::write(a.join(name), b"PK1").unwrap();
        fs::write(b.join(name), b"PK22").unwrap();
        fs::write(a.join("readme.txt"), b"x").unwrap();
        fs::create_dir_all(d.path().join(".hidden")).unwrap();
        fs::write(d.path().join(".hidden/x.apk"), b"x").unwrap();

        let s = settings(&[d.path()]);
        let (entries, r) = scan(&s, &Tools::default(), &BTreeMap::new(), |_, _, _| {});
        assert_eq!(r.found, 2);
        assert_eq!(entries.len(), 2, "same file name in two folders stays two entries");
        assert!(entries.values().all(|e| e.meta.build.as_ref().unwrap().value == "107"));

        let mut entries = entries;
        let key = a.join(name).display().to_string();
        entries.get_mut(&key).unwrap().note = "Dikirim ke QA".into();
        fs::remove_file(a.join(name)).unwrap();
        let (entries, r) = scan(&s, &Tools::default(), &entries, |_, _, _| {});
        assert_eq!(r.missing, 1);
        let e = &entries[&key];
        assert!(e.missing, "vanished file is flagged, not dropped");
        assert_eq!(e.note, "Dikirim ke QA");

        // File comes back → no longer missing.
        fs::write(a.join(name), b"PK1").unwrap();
        let (entries, _) = scan(&s, &Tools::default(), &entries, |_, _, _| {});
        assert!(!entries[&key].missing);
    }

    #[test]
    fn symlinks_are_not_followed() {
        let d = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::write(outside.path().join("o.apk"), b"x").unwrap();
        std::os::unix::fs::symlink(outside.path(), d.path().join("link")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("o.apk"), d.path().join("o.apk")).unwrap();
        let (entries, _) = scan(&settings(&[d.path()]), &Tools::default(), &BTreeMap::new(), |_, _, _| {});
        assert!(entries.is_empty());
    }

    #[test]
    fn changed_file_is_reread_and_unchanged_is_kept() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("x-v1.0.0+1.ipa");
        fs::write(&f, b"bad").unwrap();
        let s = settings(&[d.path()]);
        let (e1, r1) = scan(&s, &Tools::default(), &BTreeMap::new(), |_, _, _| {});
        assert_eq!(r1.reread, 1);
        assert!(e1.values().next().unwrap().meta.issue.is_some(), "corrupt IPA reported, scan continues");
        fs::write(&f, b"badder").unwrap();
        let (e2, _) = scan(&s, &Tools::default(), &e1, |_, _, _| {});
        assert_eq!(e2.values().next().unwrap().size, 6);
    }

    /// Read-only check against real files: `OJAN_REAL_DIR=~/Desktop cargo test real_dir -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_dir() {
        let dir = std::env::var("OJAN_REAL_DIR").expect("set OJAN_REAL_DIR");
        let s = Settings { roots: vec![dir], ..Default::default() };
        let t0 = Instant::now();
        let (entries, r) = scan(&s, &tools_for(&s), &BTreeMap::new(), |_, _, _| {});
        for e in entries.values() {
            let f = |x: &Option<meta::Field>| x.as_ref().map_or("-".into(), |f| format!("{} [{}]", f.value, f.source));
            println!("{:<55} {} | {} | {} | {}", e.file_name, f(&e.meta.app_id), f(&e.meta.version), f(&e.meta.build), e.meta.issue.as_deref().unwrap_or("ok"));
        }
        println!("{} file, {} masalah, {:?}", r.found, r.problems.len(), t0.elapsed());
        if let Ok(out) = std::env::var("OJAN_DUMP") {
            fs::write(out, serde_json::to_vec(&entries.values().collect::<Vec<_>>()).unwrap()).unwrap();
        }
    }

    #[test]
    fn missing_root_is_reported() {
        let s = Settings { roots: vec!["/nonexistent/ojanrelease".into()], ..Default::default() };
        let (_, r) = scan(&s, &Tools::default(), &BTreeMap::new(), |_, _, _| {});
        assert_eq!(r.problems.len(), 1);
    }
}
