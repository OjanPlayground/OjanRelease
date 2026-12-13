const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const dialog = window.__TAURI__.dialog;

const $ = (id) => document.getElementById(id);
const SRC = { package: "Dari paket", filename: "Dari nama file", manual: "Diisi manual" };
const FMT = { apk: "APK", aab: "AAB", ipa: "IPA" };
const PLATFORM = { apk: "Android", aab: "Android", ipa: "iOS" };

let S = { entries: [], settings: { roots: [], files: [], aliases: {} }, tools: {}, report: null, scanning: false, suggested: [] };
let view = [];
let selected = null; // entry path

const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
const dateFmt = new Intl.DateTimeFormat("id-ID", { dateStyle: "medium", timeStyle: "short" });
const fmtDate = (secs) => (secs ? dateFmt.format(new Date(secs * 1000)) : "—");
const fmtSize = (b) => (b >= 1e6 ? `${(b / 1e6).toLocaleString("id-ID", { maximumFractionDigits: 1 })} MB` : `${Math.ceil(b / 1e3)} KB`);

// Manual values win; otherwise package metadata, then file-name fallback.
const field = (e, k) => (e.manual[k] ? { value: e.manual[k], source: "manual" } : e.meta[k] || null);
const appKey = (e) => e.meta.app_id?.value || e.meta.app_name?.value || e.file_name;
const appLabel = (e) => S.settings.aliases[appKey(e)] || e.meta.app_name?.value || e.meta.app_id?.value || e.file_name;
const srcTag = (f) => (f ? `<span class="tag src-${f.source}">${SRC[f.source]}</span>` : "");

function toast(msg) {
  const t = $("toast");
  t.textContent = msg;
  t.classList.add("show");
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => t.classList.remove("show"), 1800);
}

async function call(cmd, args) {
  try {
    return await invoke(cmd, args);
  } catch (err) {
    toast(String(err));
    throw err;
  }
}

async function refresh(snap) {
  S = snap || (await invoke("get_state"));
  renderFilters();
  render();
  renderDialog();
}

// ---------- list ----------

function haystack(e) {
  return [appLabel(e), appKey(e), e.meta.app_name?.value, e.meta.app_id?.value, e.file_name, field(e, "version")?.value, field(e, "build")?.value, e.format, e.note]
    .join(" ")
    .toLowerCase();
}

function renderFilters() {
  const sel = $("fApp");
  const cur = sel.value;
  const apps = new Map();
  for (const e of S.entries) {
    const key = S.settings.aliases[appKey(e)] ? `alias:${appLabel(e)}` : `key:${appKey(e)}`;
    const label = S.settings.aliases[appKey(e)] ? appLabel(e) : appLabel(e) === appKey(e) ? appKey(e) : `${appLabel(e)} — ${appKey(e)}`;
    apps.set(key, label);
  }
  const opts = [...apps].sort((a, b) => a[1].localeCompare(b[1], "id"));
  sel.innerHTML = `<option value="">Semua aplikasi</option>` + opts.map(([k, l]) => `<option value="${esc(k)}">${esc(l)}</option>`).join("");
  sel.value = apps.has(cur) ? cur : "";
}

function matchesApp(e, f) {
  if (!f) return true;
  const alias = S.settings.aliases[appKey(e)];
  return f.startsWith("alias:") ? alias === f.slice(6) : !alias && appKey(e) === f.slice(4);
}

function render() {
  const tokens = $("q").value.toLowerCase().split(/\s+/).filter(Boolean);
  const fApp = $("fApp").value;
  const fFmt = $("fFmt").value;
  view = S.entries
    .filter((e) => (!fFmt || e.format === fFmt) && matchesApp(e, fApp))
    .filter((e) => {
      const h = haystack(e);
      return tokens.every((t) => h.includes(t));
    })
    .sort((a, b) => b.modified - a.modified || a.path.localeCompare(b.path));

  if (selected && !view.some((e) => e.path === selected)) selected = null;
  $("rows").innerHTML = view
    .map((e) => {
      const v = field(e, "version");
      const b = field(e, "build");
      const tags = (e.missing ? `<span class="tag warn">File tidak ditemukan</span>` : "") + (e.meta.issue && !e.missing && !/belum tersedia/.test(e.meta.issue) ? `<span class="tag err">Metadata tidak terbaca</span>` : "");
      return `<tr data-path="${esc(e.path)}" tabindex="${e.path === selected ? 0 : -1}" aria-selected="${e.path === selected}" class="${e.missing ? "missing" : ""}">
        <td class="app">${esc(appLabel(e))}${tags}<small>${esc(e.file_name)}</small></td>
        <td>${esc(v?.value ?? "")}</td>
        <td>${esc(b?.value ?? "")}</td>
        <td>${FMT[e.format] || esc(e.format)} <span class="muted">${PLATFORM[e.format] || ""}</span></td>
        <td class="num">${fmtSize(e.size)}</td>
        <td>${fmtDate(e.modified)}</td>
      </tr>`;
    })
    .join("");
  if (!selected && view.length) $("rows").firstElementChild.tabIndex = 0;

  renderEmpty();
  renderBanners();
  renderDetail();
  const missing = S.entries.filter((e) => e.missing).length;
  $("status").textContent =
    `${view.length} dari ${S.entries.length} file` +
    (missing ? ` · ${missing} file tidak ditemukan` : "") +
    ` · diurutkan menurut tanggal modifikasi file (terbaru)` +
    (S.report ? ` · pindai terakhir ${fmtDate(S.report.finished_at)}` : "");
  $("btnScan").disabled = S.scanning;
}

function renderEmpty() {
  const el = $("empty");
  const noSources = !S.settings.roots.length && !S.settings.files.length;
  let html = "";
  if (noSources) html = `<p>Belum ada lokasi yang dipilih.</p><button type="button" data-act="sources">Pilih lokasi</button>`;
  else if (!S.entries.length) html = S.scanning ? `<p>Memindai…</p>` : `<p>Belum ada file APK, AAB, atau IPA di lokasi yang dipilih.</p><button type="button" data-act="scan">Pindai ulang</button>`;
  else if (!view.length) html = `<p>Tidak ada file yang cocok dengan pencarian atau filter.</p>`;
  el.innerHTML = html;
  el.hidden = !html;
}

function renderBanners() {
  const out = [];
  const has = (f) => S.entries.some((e) => e.format === f && !e.missing);
  if (has("apk") && !S.tools.aapt) out.push(`<div class="banner">aapt/aapt2 belum terdeteksi. Versi dan build APK diambil dari nama file. <button type="button" class="link" data-act="sources">Atur tool</button></div>`);
  if (has("aab") && !S.tools.bundletool) out.push(`<div class="banner">bundletool belum terdeteksi. Versi dan build AAB diambil dari nama file. <button type="button" class="link" data-act="sources">Atur tool</button></div>`);
  const probs = S.report?.problems || [];
  if (probs.length) {
    out.push(`<div class="banner err">${probs.length} lokasi tidak bisa dibaca saat pemindaian terakhir.
      <details><summary>Lihat detail</summary><ul>${probs.map((p) => `<li><code>${esc(p.path)}</code>: ${esc(p.message)}</li>`).join("")}</ul></details></div>`);
  }
  $("banners").innerHTML = out.join("");
}

// ---------- detail ----------

function renderDetail() {
  const el = $("detail");
  const e = S.entries.find((x) => x.path === selected);
  if (!e) {
    el.innerHTML = `<p class="muted">Pilih file untuk melihat metadata, path, dan catatan.</p>`;
    return;
  }
  const ios = e.format === "ipa";
  const row = (label, f) => `<dt>${label}</dt><dd>${f ? `${esc(f.value)} ${srcTag(f)}` : `<span class="muted">Tidak diketahui</span>`}</dd>`;
  const key = appKey(e);
  el.innerHTML = `
    <h2>${esc(appLabel(e))}</h2>
    <p class="sub muted">${esc(e.file_name)}</p>
    ${e.missing ? `<div class="box warn"><strong>File tidak ditemukan.</strong> File sudah dipindahkan atau dihapus sejak pemindaian. Catatan lokal tetap disimpan.</div>` : ""}
    ${e.meta.issue ? `<div class="box ${/belum tersedia/.test(e.meta.issue) ? "warn" : "err"}">${esc(e.meta.issue)}</div>` : ""}
    <dl>
      <dt>Format</dt><dd>${FMT[e.format]} · ${PLATFORM[e.format]}</dd>
      ${row(ios ? "Bundle ID" : "Package ID", e.meta.app_id)}
      ${row("Nama aplikasi", e.meta.app_name)}
      ${row(ios ? "Versi<br><small>CFBundleShortVersionString</small>" : "Versi<br><small>versionName</small>", field(e, "version"))}
      ${row(ios ? "Build<br><small>CFBundleVersion</small>" : "Build<br><small>versionCode</small>", field(e, "build"))}
      <dt>Ukuran</dt><dd>${fmtSize(e.size)}</dd>
      <dt>Tanggal file</dt><dd>${fmtDate(e.modified)}<br><small class="muted">Tanggal modifikasi file, bukan tanggal rilis</small></dd>
      <dt>Path</dt><dd><code>${esc(e.path)}</code></dd>
    </dl>
    <div class="row">
      <button type="button" data-act="reveal" ${e.missing ? "disabled" : ""}>Tampilkan di Finder</button>
      <button type="button" class="secondary" data-act="copy">Salin path</button>
    </div>

    <section>
      <h3><label for="note">Catatan lokal</label></h3>
      <textarea id="note" maxlength="2000" placeholder="Mis. Dikirim ke QA, Kandidat rilis">${esc(e.note)}</textarea>
      <div class="row"><button type="button" class="secondary" data-act="note">Simpan catatan</button></div>
    </section>

    <section>
      <h3><label for="alias">Alias aplikasi</label></h3>
      <p class="muted">Untuk <code>${esc(key)}</code>. Beri alias yang sama pada bundle ID iOS dan package ID Android agar tampil sebagai satu aplikasi.</p>
      <div class="row"><input id="alias" value="${esc(S.settings.aliases[key] || "")}" placeholder="Mis. AbangGas Customer"><button type="button" class="secondary" data-act="alias">Simpan alias</button></div>
    </section>

    <section>
      <h3>Isi manual</h3>
      <p class="muted">Menimpa versi/build yang tampil. Kosongkan untuk kembali ke metadata.</p>
      <div class="manual">
        <input id="mVersion" aria-label="Versi manual" placeholder="Versi" value="${esc(e.manual.version || "")}">
        <input id="mBuild" aria-label="Build manual" placeholder="Build" value="${esc(e.manual.build || "")}">
        <button type="button" class="secondary" data-act="manual">Simpan</button>
      </div>
    </section>`;
}

function select(path, focus) {
  selected = path;
  for (const tr of $("rows").children) {
    const on = tr.dataset.path === path;
    tr.setAttribute("aria-selected", on);
    tr.tabIndex = on ? 0 : -1;
    if (on && focus) tr.focus();
  }
  renderDetail();
}

$("rows").addEventListener("click", (ev) => {
  const tr = ev.target.closest("tr");
  if (tr) select(tr.dataset.path, true);
});
$("rows").addEventListener("dblclick", () => selected && reveal());
$("rows").addEventListener("keydown", (ev) => {
  const rows = [...$("rows").children];
  const i = rows.findIndex((r) => r.dataset.path === selected);
  const go = (j) => rows[j] && (ev.preventDefault(), select(rows[j].dataset.path, true));
  if (ev.key === "ArrowDown") go(i < 0 ? 0 : Math.min(i + 1, rows.length - 1));
  else if (ev.key === "ArrowUp") go(Math.max(i - 1, 0));
  else if (ev.key === "Home") go(0);
  else if (ev.key === "End") go(rows.length - 1);
  else if (ev.key === "Enter" && selected) (ev.preventDefault(), reveal());
  else if (ev.key === "c" && ev.metaKey && selected && !window.getSelection().toString()) (ev.preventDefault(), copyPath());
});
$("rows").addEventListener("focusin", (ev) => {
  const tr = ev.target.closest("tr");
  if (tr && tr.dataset.path !== selected) select(tr.dataset.path, false);
});

const reveal = () => call("reveal", { path: selected });
const copyPath = () => call("copy_path", { path: selected }).then(() => toast("Path disalin"));

document.addEventListener("click", async (ev) => {
  const act = ev.target.closest("[data-act]")?.dataset.act;
  if (!act) return;
  const e = S.entries.find((x) => x.path === selected);
  if (act === "sources") openDialog();
  else if (act === "scan") startScan();
  else if (act === "reveal") reveal();
  else if (act === "copy") copyPath();
  else if (act === "note") refresh(await call("set_note", { path: e.path, note: $("note").value })).then(() => toast("Catatan disimpan"));
  else if (act === "alias") refresh(await call("set_alias", { key: appKey(e), alias: $("alias").value })).then(() => toast("Alias disimpan"));
  else if (act === "manual") refresh(await call("set_manual", { path: e.path, version: $("mVersion").value, build: $("mBuild").value })).then(() => toast("Nilai manual disimpan"));
});

// ---------- search & shortcuts ----------

$("q").addEventListener("input", render);
$("fApp").addEventListener("change", render);
$("fFmt").addEventListener("change", render);
$("q").addEventListener("keydown", (ev) => {
  if (ev.key === "ArrowDown" || ev.key === "Enter") {
    ev.preventDefault();
    const first = $("rows").firstElementChild;
    if (first) select(first.dataset.path, true);
  } else if (ev.key === "Escape") {
    $("q").value = "";
    render();
  }
});
document.addEventListener("keydown", (ev) => {
  if (ev.metaKey && ev.key === "f") {
    ev.preventDefault();
    $("q").focus();
    $("q").select();
  } else if (ev.metaKey && ev.key === "r") {
    ev.preventDefault();
    startScan();
  }
});

// ---------- scanning ----------

async function startScan() {
  if (S.scanning) return;
  await call("start_scan");
  S.scanning = true;
  $("btnScan").disabled = true;
  $("progress").hidden = false;
  $("pbar").removeAttribute("value");
  $("ptext").textContent = "Mencari file…";
}

listen("scan-progress", ({ payload: p }) => {
  $("progress").hidden = false;
  $("pbar").max = Math.max(p.total, 1);
  $("pbar").value = p.done;
  $("ptext").textContent = `Memindai ${p.done}/${p.total}${p.file ? ` · ${p.file.split("/").pop()}` : ""}`;
});
listen("scan-done", async () => {
  $("progress").hidden = true;
  await refresh();
  toast(`Pemindaian selesai: ${S.report?.found ?? 0} file`);
});

$("btnScan").addEventListener("click", startScan);

// ---------- sources & tools dialog ----------

function renderDialog() {
  const { roots, files } = S.settings;
  $("suggested").innerHTML = S.suggested
    .filter((p) => !roots.includes(p))
    .map((p) => `<button type="button" class="secondary" data-add="${esc(p)}">+ ${esc(p.split("/").pop())} <span class="muted">(disarankan)</span></button>`)
    .join("");
  $("sources").innerHTML =
    [...roots.map((p) => ["Folder", p]), ...files.map((p) => ["File", p])]
      .map(([k, p]) => `<li><span><strong>${k}</strong> ${esc(p)}</span><button type="button" class="secondary" data-remove="${esc(p)}">Hapus</button></li>`)
      .join("") || `<li class="muted">Belum ada lokasi.</li>`;
  const tool = (kind, name, auto, manual, hint) => `
    <div class="tool">
      <strong>${name}</strong>: ${auto ? `<code>${esc(auto)}</code> ${manual ? "(dipilih manual)" : "(terdeteksi)"}` : `<span class="muted">belum tersedia</span>`}
      <div class="row">
        <button type="button" class="secondary" data-tool="${kind}">Pilih ${hint}…</button>
        ${manual ? `<button type="button" class="secondary" data-tool-reset="${kind}">Pakai deteksi otomatis</button>` : ""}
      </div>
    </div>`;
  $("tools").innerHTML =
    tool("aapt", "aapt / aapt2 (APK)", S.tools.aapt, S.settings.aapt_path, "file aapt") +
    tool("bundletool", "bundletool (AAB)", S.tools.bundletool, S.settings.bundletool_path, "bundletool atau .jar");
  $("btnStart").disabled = S.scanning || (!roots.length && !files.length);
}

function openDialog() {
  renderDialog();
  if (!$("dlg").open) $("dlg").showModal();
}

$("btnSources").addEventListener("click", openDialog);
$("btnClose").addEventListener("click", () => $("dlg").close());
$("btnStart").addEventListener("click", () => {
  $("dlg").close();
  startScan();
});
$("btnAddFolder").addEventListener("click", async () => {
  const picked = await dialog.open({ directory: true, multiple: true, title: "Pilih folder rilis" });
  if (picked?.length) refresh(await call("add_sources", { folders: [].concat(picked), files: [] }));
});
$("btnAddFiles").addEventListener("click", async () => {
  const picked = await dialog.open({ multiple: true, title: "Impor file rilis", filters: [{ name: "File rilis", extensions: ["apk", "aab", "ipa"] }] });
  if (picked?.length) refresh(await call("add_sources", { folders: [], files: [].concat(picked) }));
});
$("dlg").addEventListener("click", async (ev) => {
  const add = ev.target.closest("[data-add]")?.dataset.add;
  const rm = ev.target.closest("[data-remove]")?.dataset.remove;
  const tool = ev.target.closest("[data-tool]")?.dataset.tool;
  const reset = ev.target.closest("[data-tool-reset]")?.dataset.toolReset;
  if (add) refresh(await call("add_sources", { folders: [add], files: [] }));
  if (rm) refresh(await call("remove_source", { path: rm }));
  if (tool) {
    const p = await dialog.open({ multiple: false, directory: false, title: tool === "aapt" ? "Pilih aapt atau aapt2" : "Pilih bundletool atau bundletool.jar" });
    if (p) refresh(await call("set_tool_path", { kind: tool, path: p }));
  }
  if (reset) refresh(await call("set_tool_path", { kind: reset, path: null }));
});

// ---------- boot ----------

refresh().then(() => {
  if (S.scanning) $("progress").hidden = false;
  if (!S.settings.roots.length && !S.settings.files.length) {
    $("dlgTitle").textContent = "Selamat datang di OjanRelease";
    openDialog();
  } else {
    $("q").focus();
  }
});
