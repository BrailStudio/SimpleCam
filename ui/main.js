const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const { open } = window.__TAURI__.dialog;
const appWindow = window.__TAURI__.window.getCurrentWindow();
const $ = (id) => document.getElementById(id);
const qa = (sel) => document.querySelectorAll(sel);

const RES = [
  ["Original size", 0], ["144p", 144], ["240p", 240], ["360p", 360], ["480p", 480],
  ["720p HD", 720], ["1080p Full HD", 1080], ["1440p 2K", 1440], ["2160p 4K", 2160],
];
const FPS = [5, 10, 15, 24, 30, 60, 120];
const COUNTDOWN = [0, 3, 5, 10];
const BUILTIN = {
  "Tiny share": { res: 3, fps: 2, quality: "low", codec: "h264", bitrate: 0 },
  "Lecture 720p15": { res: 5, fps: 2, quality: "low", codec: "h264", bitrate: 0 },
  "Standard 720p30": { res: 5, fps: 4, quality: "medium", codec: "h264", bitrate: 0 },
  "Tutorial 1080p30": { res: 6, fps: 4, quality: "medium", codec: "h264", bitrate: 0 },
  "Gaming 1080p60": { res: 6, fps: 5, quality: "high", codec: "h264", bitrate: 0 },
  "Ultra 4K30": { res: 8, fps: 4, quality: "high", codec: "hevc", bitrate: 0 },
};
const THEME_LIST = [
  ["oled", "OLED Pitch Black", "#000000", "#0D0D0D", "#1F1F1F", "#FFFFFF", "#8E8E93", "#0A84FF"],
  ["mono", "Monochrome Noir", "#050505", "#111111", "#262626", "#FAFAFA", "#A1A1AA", "#FFFFFF"],
  ["gold", "Black & Gold Luxury", "#080808", "#141414", "#2A2416", "#F5F5F0", "#A8A29E", "#D4AF37"],
  ["neon", "Void Black & Neon", "#030305", "#0C0D14", "#1C1F2E", "#F0F4F8", "#94A3B8", "#00F0FF"],
  ["material", "Material Neutral Dark", "#121212", "#1E1E1E", "#2C2C2C", "#E0E0E0", "#9E9E9E", "#BB86FC"],
  ["slate", "Midnight Slate", "#0B0F19", "#161B26", "#262F40", "#F8FAFC", "#94A3B8", "#8B5CF6"],
  ["nord", "Nord Cool Muted", "#2E3440", "#3B4252", "#4C566A", "#ECEFF4", "#D8DEE9", "#88C0D0"],
  ["earth", "Moody Earth & Jewel", "#120E0D", "#1D1715", "#332926", "#F3EDE7", "#B5A89E", "#C88A55"],
  ["light", "Light", "#F6F6F7", "#FFFFFF", "#E2E2E5", "#18181B", "#76767E", "#18181B"],
];
const THEME_MAP = Object.fromEntries(THEME_LIST.map(([id, name, bg, panel, line, text, muted, accent]) => [id, { id, name, bg, panel, line, text, muted, accent, light: id === "light" }]));
const LEGACY_THEMES = { black: "oled", graphite: "material", midnight: "slate", purple: "slate" };
const ACCENTS = ["#ffffff", "#8b5cf6", "#3b82f6", "#22c55e", "#f97316", "#ef4444", "#ec4899"];
const REGION_SIZES = [["640\u00d7360", 640, 360], ["800\u00d7600", 800, 600], ["1280\u00d7720", 1280, 720], ["1920\u00d71080", 1920, 1080]];
const LIMITS = [["30 s", 30], ["1 min", 60], ["5 min", 300], ["10 min", 600], ["30 min", 1800], ["1 h", 3600]];
const KEY_DEFAULT_HK = { hkMonitor: "Ctrl+F9", hkWindow: "Ctrl+Alt+F9", hkRegion: "Ctrl+Shift+F9", hkPause: "Ctrl+F10", hkShot: "Ctrl+F8", hkMute: "Ctrl+F7" };

const DEF = {
  v: 2, source: "screen", monitor: 0, window: "", regionX: 0, regionY: 0, regionW: 1280, regionH: 720,
  cursor: true, border: false, folder: "", openAfter: false, nameTemplate: "", dateFolders: false,
  limitOn: false, limitSecs: 60, limitMbOn: false, limitMb: 500, countdown: 0,
  minimize: false, onTop: false, closeToTray: false, beep: false,
  res: 6, fps: 4, codec: "h264", quality: "medium", bitrate: 0,
  audioSystem: false, sysGain: 100, audioMic: false, micDevice: "", micGain: 100, audioKbps: 160,
  timestamp: false, elapsedOverlay: false, caption: "", overlayPos: "br", overlayScale: 1,
  cursorFx: false, clickFx: false, followCursor: false, showKeys: false,
  camOn: false, camDevice: "", camPos: "br", camSize: 20, camMirror: true,
  markPath: "", markPos: "br", markSize: 15, markOpacity: 80,
  audioCodec: "aac", schedMin: 0, schedAt: "", splitOn: false, splitMin: 10, autostart: false, minFreeMb: 500,
  theme: "mono", accent: "#FFFFFF", uiScale: 100, profiles: [], regions: [],
  ...KEY_DEFAULT_HK,
};
let s = { ...DEF };
let monitors = [], windows = [], library = [];
let recording = false, paused = false, counting = null, lastFile = null, elapsed = 0;
let startAfterRegion = false, saveTimer = null, cliSeconds = 0, muteMic = false, muteSys = false;
let schedTimer = null, schedTick = null, userStop = false, camStream = null, camTimer = null;
const camCanvas = document.createElement("canvas");

// ---------- small helpers ----------
const save = () => {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => invoke("save_settings", { json: JSON.stringify(s) }).catch(() => {}), 300);
};
const log = (m) => invoke("log_event", { msg: m }).catch(() => {});
const p2 = (n) => String(n).padStart(2, "0");
const fmtTime = (t) => `${p2(Math.floor(t / 3600))}:${p2(Math.floor(t / 60) % 60)}:${p2(t % 60)}`;
const fmtSize = (b) => (b > 1073741824 ? (b / 1073741824).toFixed(2) + " GB" : b > 1048576 ? (b / 1048576).toFixed(1) + " MB" : Math.round(b / 1024) + " KB");

function toast(msg, kind = "", ms = 3800) {
  const t = document.createElement("div");
  t.className = "toast " + kind;
  t.textContent = msg;
  $("toasts").appendChild(t);
  setTimeout(() => t.remove(), ms);
}
function setStatus(text, kind = "") {
  $("status").textContent = text;
  if (kind === "err") { toast(text, "err"); log("ERROR " + text); }
}
function beep(freq) {
  if (!s.beep) return;
  try {
    const c = new (window.AudioContext || window.webkitAudioContext)();
    const o = c.createOscillator(), g = c.createGain();
    o.frequency.value = freq; g.gain.value = 0.08;
    o.connect(g); g.connect(c.destination); o.start();
    setTimeout(() => { o.stop(); c.close(); }, 140);
  } catch {}
}

let modalResolve = null;
function modal({ title, msg = "", input = null, ok = "OK", cancel = "Cancel" }) {
  $("m-title").textContent = title; $("m-msg").textContent = msg;
  const inp = $("m-input"); inp.hidden = input === null; if (input !== null) inp.value = input;
  $("m-ok").textContent = ok; $("m-cancel").textContent = cancel;
  $("modal").hidden = false; if (input !== null) setTimeout(() => inp.focus(), 30);
  return new Promise((res) => (modalResolve = res));
}
function closeModal(v) { $("modal").hidden = true; if (modalResolve) modalResolve(v); modalResolve = null; }

function fill(sel, items, selected) {
  sel.innerHTML = "";
  items.forEach(([value, label]) => {
    const o = document.createElement("option");
    o.value = value; o.textContent = label; sel.appendChild(o);
  });
  sel.value = String(selected);
}

// ---------- theme ----------
function lum(hex) {
  const n = parseInt(hex.slice(1), 16);
  const [r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  return 0.299 * r + 0.587 * g + 0.114 * b;
}
function resolveTheme() {
  let id = LEGACY_THEMES[s.theme] || s.theme;
  if (id === "system") id = window.matchMedia("(prefers-color-scheme: light)").matches ? "light" : "mono";
  return THEME_MAP[id] || THEME_MAP.mono;
}
function applyTheme() {
  if (LEGACY_THEMES[s.theme]) s.theme = LEGACY_THEMES[s.theme];
  const t = resolveTheme();
  const r = document.documentElement;
  r.dataset.theme = t.id;
  const set = (k, v) => r.style.setProperty(k, v);
  const accent = s.accent || t.accent;
  set("--bg", t.bg); set("--panel", t.panel); set("--line", t.line); set("--text", t.text); set("--muted", t.muted);
  set("--accent", accent); set("--on-accent", lum(accent) > 150 ? "#000" : "#fff");
  r.style.colorScheme = t.light ? "light" : "dark";
  document.body.style.zoom = (s.uiScale || 100) / 100;
  qa("#themes .tile").forEach((d) => d.classList.toggle("on", d.dataset.id === s.theme));
  qa("#accents .sw-dot").forEach((d) => d.classList.toggle("on", d.dataset.id === s.accent));
  const pick = document.querySelector("#accents input[type=color]");
  if (pick && /^#[0-9a-f]{6}$/i.test(accent)) pick.value = accent;
}
function chooseTheme(id) {
  s.theme = id;
  s.accent = (THEME_MAP[id] || THEME_MAP.mono).accent;
  save(); applyTheme();
}
function buildSwatches() {
  const th = $("themes"); th.innerHTML = "";
  [...THEME_LIST.map(([id]) => THEME_MAP[id]), { id: "system", name: "Follow system", bg: "#050505", panel: "#111", line: "#333", text: "#fafafa", accent: "#ffffff" }].forEach((t) => {
    const b = document.createElement("button");
    b.className = "tile"; b.dataset.id = t.id; b.title = t.name;
    b.style.background = t.bg; b.style.color = t.text; b.style.border = `2px solid ${t.line}`;
    const dot = document.createElement("i"); dot.style.background = t.accent;
    const lab = document.createElement("span"); lab.textContent = t.name;
    b.append(dot, lab);
    b.addEventListener("click", () => chooseTheme(t.id));
    th.appendChild(b);
  });
  const ac = $("accents"); ac.innerHTML = "";
  ACCENTS.forEach((c) => {
    const b = document.createElement("button");
    b.className = "sw-dot"; b.dataset.id = c; b.style.background = c; b.title = c;
    b.addEventListener("click", () => { s.accent = c; save(); applyTheme(); });
    ac.appendChild(b);
  });
  const pick = document.createElement("input");
  pick.type = "color"; pick.value = "#ffffff"; pick.title = "Custom color";
  pick.addEventListener("input", () => { s.accent = pick.value; save(); applyTheme(); });
  ac.appendChild(pick);
}

// ---------- options sent to Rust ----------
const opts = () => ({
  source: s.source, monitor: s.monitor, window: s.window,
  regionX: s.regionX, regionY: s.regionY, regionW: s.regionW, regionH: s.regionH,
  height: RES[s.res][1], fps: FPS[s.fps], quality: s.quality, codec: s.codec,
  bitrateKbps: s.bitrate || 0, cursor: s.cursor, border: s.border, compat: true, folder: s.folder,
  audioMic: s.audioMic, micDevice: s.micDevice, audioSystem: s.audioSystem,
  micGain: s.micGain, sysGain: s.sysGain, audioKbps: s.audioKbps,
  timestamp: s.timestamp, elapsedOverlay: s.elapsedOverlay, caption: s.caption,
  overlayPos: s.overlayPos, overlayScale: s.overlayScale,
  limitSecs: cliSeconds > 0 ? cliSeconds : s.splitOn ? s.splitMin * 60 : s.limitOn ? s.limitSecs : 0, limitMb: s.limitMbOn ? s.limitMb : 0,
  cursorFx: s.cursorFx, clickFx: s.clickFx, followCursor: s.followCursor, showKeys: s.showKeys,
  camOn: s.camOn, camPos: s.camPos, camSize: s.camSize, markPath: s.markPath, markPos: s.markPos,
  markSize: s.markSize, markOpacity: s.markOpacity, audioFlac: s.audioCodec === "flac", minFreeMb: s.minFreeMb,
  nameTemplate: s.nameTemplate, dateFolders: s.dateFolders,
});

async function refreshSummary() {
  try {
    const o = await invoke("compute_output", { opts: opts() });
    $("summary").textContent = `${o.width}\u00d7${o.height} \u00b7 ${FPS[s.fps]} fps \u00b7 ${Math.round(o.bitrate / 1000)} kbit/s \u00b7 MP4`;
  } catch {}
}

async function loadWindows() {
  windows = (await invoke("list_windows")).filter((w) => w.title !== "SimpleCam");
  if (!windows.some((w) => w.title === s.window)) s.window = windows[0]?.title ?? "";
  const sel = $("window"); sel.innerHTML = "";
  windows.forEach((w) => {
    const o = document.createElement("option");
    o.value = w.title;
    o.textContent = (w.title.length > 44 ? w.title.slice(0, 43) + "\u2026" : w.title) + ` (${w.width}\u00d7${w.height})`;
    sel.appendChild(o);
  });
  sel.value = s.window;
}

function syncInputs() {
  qa("[data-key]").forEach((el) => {
    const k = el.dataset.key;
    if (el.type === "checkbox") el.checked = !!s[k];
    else if (el.id !== "window") el.value = s[k];
  });
  qa("#modes button").forEach((b) => b.classList.toggle("on", b.dataset.mode === s.source));
  $("hint").textContent = recording ? "" : `Press the button or ${s.hkMonitor}`;
}

// ---------- render ----------
function render() {
  const locked = recording || counting !== null || schedTimer !== null;
  qa("[data-key],#browse,#refresh,#pick,#modes button,#defaults,#profile,#prof-save,#prof-del").forEach((el) => {
    if (!el.dataset.free) el.disabled = locked;
  });
  qa("#modes button").forEach((b) => b.classList.toggle("on", b.dataset.mode === s.source));
  $("r-monitor").hidden = s.source === "window";
  $("r-window").hidden = s.source !== "window";
  $("r-region").hidden = s.source !== "region";
  $("limitSecs").disabled = locked || !s.limitOn;
  $("limitMb").disabled = locked || !s.limitMbOn;
  $("mic").disabled = locked || !s.audioMic;
  $("sysGainV").textContent = s.sysGain + "%";
  $("micGainV").textContent = s.micGain + "%";
  $("btn-rec").classList.toggle("on", recording);
  $("btn-pause").disabled = !recording;
  $("btn-pause").textContent = paused ? "Resume" : "Pause";
  $("btn-stop").disabled = !recording && counting === null && schedTimer === null;
  $("btn-mutemic").disabled = !recording || !s.audioMic;
  $("btn-mutesys").disabled = !recording || !s.audioSystem;
  $("btn-mutemic").classList.toggle("on", muteMic);
  $("btn-mutesys").classList.toggle("on", muteSys);
  $("btn-mutemic").textContent = muteMic ? "Unmute mic" : "Mute mic";
  $("btn-mutesys").textContent = muteSys ? "Unmute system" : "Mute system";
  $("timer").classList.toggle("on", recording);
  $("timer").textContent = fmtTime(elapsed);
  $("hint").textContent = recording ? (paused ? "Paused" : "Recording") : counting !== null ? "Starting\u2026" : `Press the button or ${s.hkMonitor}`;
  const b = $("badge");
  b.className = "badge" + (recording ? (paused ? " paused" : " rec") : "");
  b.textContent = recording ? (paused ? "Paused" : "Recording") : counting !== null ? "Starting" : schedTimer !== null ? "Scheduled" : "Ready";
  if (!recording) $("meter").firstElementChild.style.width = "0";
  appWindow.setTitle(recording ? `${paused ? "\u23f8" : "\u25cf"} ${fmtTime(elapsed)} \u2013 SimpleCam` : "SimpleCam").catch(() => {});
}

// ---------- recording ----------
function showOverlay(n) { $("overlay-num").textContent = n; $("overlay").hidden = n === null; }
function cancelCount() { if (counting !== null) clearInterval(counting); counting = null; showOverlay(null); }

async function startNow() {
  try {
    lastFile = await invoke("start_recording", { opts: opts() });
    recording = true; paused = false; elapsed = 0; muteMic = false; muteSys = false; userStop = false;
    if (s.camOn) camSendStart();
    setStatus("Recording to " + lastFile);
    beep(880);
    if (s.minimize) await appWindow.minimize();
  } catch (e) { cliSeconds = 0; setStatus(String(e), "err"); }
  render();
}
function begin() {
  const n = COUNTDOWN[s.countdown];
  if (!n) return startNow();
  let left = n;
  showOverlay(left);
  counting = setInterval(() => {
    left -= 1;
    if (left <= 0) { cancelCount(); startNow(); } else showOverlay(left);
  }, 1000);
  render();
}
async function finished(path) {
  const secs = elapsed;
  recording = false; paused = false; cliSeconds = 0; lastFile = path || lastFile;
  camSendStop(); invoke("webcam_clear").catch(() => {}); updateDisk();
  setStatus("Saved " + lastFile);
  toast(`Saved \u00b7 ${fmtTime(secs)}`, "ok");
  beep(440);
  if (s.openAfter && lastFile) invoke("play_file", { path: lastFile });
  if (s.minimize) { try { await appWindow.unminimize(); await appWindow.setFocus(); } catch {} }
  render();
  if (!$("page-library").hidden) loadLibrary();
}
async function stop() {
  if (cancelSchedule()) return;
  userStop = true;
  if (counting !== null) { cancelCount(); setStatus("Cancelled"); return render(); }
  if (!recording) return;
  try { await finished(await invoke("stop_recording")); }
  catch (e) { recording = false; setStatus(String(e), "err"); render(); }
}
async function togglePause() {
  if (!recording) return;
  try {
    await invoke(paused ? "resume_recording" : "pause_recording");
    paused = !paused;
  } catch (e) { setStatus(String(e), "err"); }
  render();
}
async function toggleMute(which) {
  if (!recording) return;
  if (which === "mic") muteMic = !muteMic; else muteSys = !muteSys;
  await invoke("set_mute", { mic: muteMic, sys: muteSys }).catch(() => {});
  render();
}
async function screenshot() {
  try { await invoke("take_screenshot", { opts: opts() }); }
  catch (e) { setStatus(String(e), "err"); }
}
async function pickRegion() {
  try { await invoke("pick_region", { monitor: s.monitor }); }
  catch (e) { startAfterRegion = false; setStatus(String(e), "err"); }
}
async function go(mode, fromHotkey = false) {
  if (recording || counting !== null || schedTimer !== null) return stop();
  startAfterRegion = false;
  if (mode === "region") { startAfterRegion = true; s.source = "region"; render(); return pickRegion(); }
  if (mode === "window") {
    if (fromHotkey) {
      const t = await invoke("foreground_window_title").catch(() => null);
      await loadWindows();
      if (t && windows.some((w) => w.title === t)) s.window = t;
    }
    if (!s.window) return setStatus("No window to record. Open one and press refresh.", "err");
  }
  s.source = mode; save(); render();
  const delay = scheduleDelay();
  if (delay > 0) return schedule(delay);
  begin();
}

async function poll() {
  if (!recording) return;
  try {
    const st = await invoke("recording_status");
    if (!st.recording) return;
    elapsed = st.elapsed; paused = st.paused;
    render();
  } catch {}
}
async function pollLevel() {
  if (!recording) return;
  try {
    const lv = await invoke("audio_level");
    $("meter").firstElementChild.style.width = Math.min(100, lv * 320) + "%";
  } catch {}
}

// ---------- profiles & regions ----------
function fillProfiles(selected = "") {
  const sel = $("profile"); sel.innerHTML = "";
  const add = (v, t, parent) => { const o = document.createElement("option"); o.value = v; o.textContent = t; parent.appendChild(o); };
  add("", "Custom", sel);
  const g1 = document.createElement("optgroup"); g1.label = "Built-in";
  Object.keys(BUILTIN).forEach((n) => add("b:" + n, n, g1)); sel.appendChild(g1);
  if (s.profiles.length) {
    const g2 = document.createElement("optgroup"); g2.label = "My profiles";
    s.profiles.forEach((p) => add("u:" + p.name, p.name, g2)); sel.appendChild(g2);
  }
  sel.value = selected;
}
function applyProfile(v) {
  let p = null;
  if (v.startsWith("b:")) p = BUILTIN[v.slice(2)];
  if (v.startsWith("u:")) p = s.profiles.find((x) => x.name === v.slice(2));
  if (!p) return;
  Object.assign(s, { res: p.res, fps: p.fps, quality: p.quality, codec: p.codec, bitrate: p.bitrate });
  save(); syncInputs(); render(); refreshSummary();
}
async function saveProfile() {
  const name = (await modal({ title: "Save profile", msg: "Name for the current video settings", input: "" }))?.trim();
  if (!name) return;
  const p = { name, res: s.res, fps: s.fps, quality: s.quality, codec: s.codec, bitrate: s.bitrate };
  s.profiles = [...s.profiles.filter((x) => x.name !== name), p];
  save(); fillProfiles("u:" + name); toast("Profile saved", "ok");
}
async function deleteProfile() {
  const v = $("profile").value;
  if (!v.startsWith("u:")) return toast("Select one of your own profiles first");
  s.profiles = s.profiles.filter((x) => x.name !== v.slice(2));
  save(); fillProfiles(""); toast("Profile deleted");
}
function renderRegions() {
  const chips = $("region-chips"); chips.innerHTML = "";
  const addChip = (label, x, y, w, h) => {
    const b = document.createElement("button"); b.className = "chip"; b.textContent = label;
    b.addEventListener("click", () => {
      if (recording) return;
      if (x !== null) { s.regionX = x; s.regionY = y; }
      s.regionW = w; s.regionH = h; save(); syncInputs(); refreshSummary();
    });
    chips.appendChild(b);
  };
  REGION_SIZES.forEach(([l, w, h]) => addChip(l, null, null, w, h));
  s.regions.forEach((r) => addChip(r.name, r.x, r.y, r.w, r.h));
  const list = $("region-list"); list.innerHTML = "";
  if (!s.regions.length) { const e = document.createElement("span"); e.className = "muted small"; e.textContent = "No saved regions yet."; list.appendChild(e); }
  s.regions.forEach((r) => {
    const row = document.createElement("div"); row.className = "it";
    const t = document.createElement("span"); t.textContent = `${r.name} \u2013 ${r.w}\u00d7${r.h} at ${r.x},${r.y}`;
    const d = document.createElement("button"); d.className = "btn"; d.textContent = "Delete";
    d.addEventListener("click", () => { s.regions = s.regions.filter((x) => x !== r); save(); renderRegions(); });
    row.append(t, d); list.appendChild(row);
  });
}
async function saveRegion() {
  const name = (await modal({ title: "Save region", msg: "Name for the current region", input: "" }))?.trim();
  if (!name) return;
  s.regions = [...s.regions.filter((x) => x.name !== name), { name, x: s.regionX, y: s.regionY, w: s.regionW, h: s.regionH }];
  save(); renderRegions(); toast("Region saved", "ok");
}

// ---------- library ----------
async function loadLibrary() {
  try { library = await invoke("list_recordings", { folder: s.folder }); } catch { library = []; }
  renderLibrary();
}
function renderLibrary() {
  const q = $("lib-search").value.trim().toLowerCase(), kind = $("lib-kind").value, sort = $("lib-sort").value;
  let items = library.filter((f) => (kind === "all" || f.kind === kind) && f.name.toLowerCase().includes(q));
  const cmp = { new: (a, b) => b.modified - a.modified, old: (a, b) => a.modified - b.modified, big: (a, b) => b.size - a.size, name: (a, b) => a.name.localeCompare(b.name) };
  items.sort(cmp[sort]);
  const total = items.reduce((n, f) => n + f.size, 0);
  $("lib-count").textContent = `${items.length} files \u00b7 ${fmtSize(total)}`;
  const list = $("lib-list"); list.innerHTML = "";
  if (!items.length) { const e = document.createElement("div"); e.className = "empty"; e.textContent = "Nothing here yet. Record something!"; list.appendChild(e); return; }
  items.forEach((f) => {
    const row = document.createElement("div"); row.className = "item";
    const info = document.createElement("div");
    const nm = document.createElement("div"); nm.className = "nm"; nm.textContent = f.name;
    const mt = document.createElement("div"); mt.className = "mt";
    mt.textContent = `${f.kind === "image" ? "Screenshot" : "Video"} \u00b7 ${fmtSize(f.size)} \u00b7 ${new Date(f.modified * 1000).toLocaleString()}`;
    info.append(nm, mt);
    const ac = document.createElement("div"); ac.className = "ac";
    const mk = (t, fn) => { const b = document.createElement("button"); b.className = "btn"; b.textContent = t; b.addEventListener("click", fn); ac.appendChild(b); };
    mk("Play", () => invoke("play_file", { path: f.path }));
    mk("Folder", () => invoke("open_path", { path: f.path }));
    mk("Rename", async () => {
      const base = f.name.replace(/\.[^.]+$/, "");
      const n = await modal({ title: "Rename", input: base });
      if (!n || n === base) return;
      try { await invoke("rename_file", { folder: s.folder, path: f.path, newName: n }); loadLibrary(); } catch (e) { toast(String(e), "err"); }
    });
    mk("Copy path", () => navigator.clipboard.writeText(f.path).then(() => toast("Path copied", "ok")).catch(() => {}));
    mk("Delete", async () => {
      if (await modal({ title: "Delete file?", msg: f.name, ok: "Delete" })) {
        try { await invoke("delete_file", { folder: s.folder, path: f.path }); loadLibrary(); } catch (e) { toast(String(e), "err"); }
      }
    });
    row.append(info, ac); list.appendChild(row);
  });
}

// ---------- hotkeys, data, misc ----------
async function applyHotkeys() {
  try {
    await invoke("set_hotkeys", { monitor: s.hkMonitor, window: s.hkWindow, region: s.hkRegion, pause: s.hkPause, shot: s.hkShot, mute: s.hkMute });
  } catch (e) { setStatus("Shortcut problem: " + e, "err"); }
}
function showPage(id) {
  qa(".page").forEach((p) => (p.hidden = p.id !== "page-" + id));
  qa(".nav").forEach((n) => n.classList.toggle("on", n.dataset.page === id));
  if (id === "library") loadLibrary();
}
// ---------- schedule, disk, webcam ----------
function scheduleDelay() {
  if (s.schedMin > 0) return s.schedMin * 60000;
  if (s.schedAt) {
    const [h, m] = s.schedAt.split(":").map(Number);
    const t = new Date(); t.setHours(h, m, 0, 0);
    if (t <= new Date()) t.setDate(t.getDate() + 1);
    return t - new Date();
  }
  return 0;
}
function schedule(delay) {
  const at = Date.now() + delay;
  s.schedMin = 0; s.schedAt = ""; save(); syncInputs();
  schedTimer = setTimeout(() => { clearInterval(schedTick); schedTimer = null; schedTick = null; render(); begin(); }, delay);
  schedTick = setInterval(() => { $("hint").textContent = `Starts in ${fmtTime(Math.max(0, Math.round((at - Date.now()) / 1000)))}`; }, 500);
  toast(`Recording starts in ${fmtTime(Math.round(delay / 1000))}`);
  render();
}
function cancelSchedule() {
  if (schedTimer === null) return false;
  clearTimeout(schedTimer); clearInterval(schedTick); schedTimer = null; schedTick = null;
  setStatus("Schedule cancelled"); render();
  return true;
}
async function updateDisk() {
  try {
    const b = await invoke("disk_free", { folder: s.folder });
    $("disk-free").textContent = b > 1e18 ? "unknown" : fmtSize(b);
  } catch {}
}
function updateMarkName() { $("mark-name").textContent = s.markPath ? s.markPath.split("\\").pop() : "No image selected"; }

async function camOpen() {
  camClose();
  try {
    camStream = await navigator.mediaDevices.getUserMedia({ video: { deviceId: s.camDevice ? { exact: s.camDevice } : undefined, width: { ideal: 640 }, height: { ideal: 360 } } });
    const v = $("cam-video"); v.srcObject = camStream; await v.play();
    const devs = (await navigator.mediaDevices.enumerateDevices()).filter((d) => d.kind === "videoinput");
    fill($("cam-device"), [["", "Default camera"], ...devs.map((d) => [d.deviceId, d.label || "Camera"])], s.camDevice);
  } catch (e) {
    toast("Camera: " + (e.message || e), "err");
    s.camOn = false; save(); syncInputs(); render();
  }
}
function camClose() {
  camSendStop();
  if (camStream) { camStream.getTracks().forEach((t) => t.stop()); camStream = null; }
  $("cam-video").srcObject = null;
  invoke("webcam_clear").catch(() => {});
}
function sendCamFrame() {
  const v = $("cam-video");
  if (!v.videoWidth) return;
  const w = 320, h = Math.max(2, Math.round((320 * v.videoHeight) / v.videoWidth));
  camCanvas.width = w; camCanvas.height = h;
  const c = camCanvas.getContext("2d", { willReadFrequently: true });
  c.save();
  if (s.camMirror) { c.translate(w, 0); c.scale(-1, 1); }
  c.drawImage(v, 0, 0, w, h);
  c.restore();
  const img = c.getImageData(0, 0, w, h);
  invoke("webcam_frame", new Uint8Array(img.data.buffer), { headers: { w: String(w), h: String(h) } }).catch(() => {});
}
function camSendStart() { camSendStop(); if (camStream) camTimer = setInterval(sendCamFrame, 70); }
function camSendStop() { if (camTimer) clearInterval(camTimer); camTimer = null; }

async function runCli() {
  const a = await invoke("get_cli_args").catch(() => []);
  if (!a.length) return;
  if (a.includes("--minimized")) appWindow.hide();
  const get = (k) => { const i = a.indexOf(k); return i >= 0 ? a[i + 1] : null; };
  if (a.includes("--screenshot")) setTimeout(screenshot, 800);
  const mode = get("--record");
  if (mode) {
    cliSeconds = parseInt(get("--seconds") || "0", 10) || 0;
    setTimeout(() => go(mode === "monitor" ? "screen" : mode), 900);
  }
}

async function init() {
  try {
    const loaded = JSON.parse((await invoke("load_settings")) || "{}");
    if (!loaded.v) { ["fps", "res", "hkMonitor", "hkWindow", "hkRegion", "hkPause"].forEach((k) => delete loaded[k]); }
    Object.assign(s, loaded);
  } catch {}
  s.v = 2;
  if (!s.folder) s.folder = await invoke("default_folder");
  monitors = await invoke("list_monitors");
  if (s.monitor >= monitors.length) s.monitor = 0;
  fill($("monitor"), monitors.map((m) => [m.index, m.name]), s.monitor);
  fill($("res"), RES.map((r, i) => [i, r[0]]), s.res);
  fill($("fps"), FPS.map((f, i) => [i, `${f} fps`]), s.fps);
  const mics = await invoke("list_audio_inputs").catch(() => []);
  fill($("mic"), [["", "Default microphone"], ...mics.map((m) => [m, m])], s.micDevice);
  await loadWindows();
  buildSwatches(); fillProfiles(); renderRegions(); applyTheme(); syncInputs();
  const lc = $("limit-chips");
  LIMITS.forEach(([l, v]) => {
    const b = document.createElement("button"); b.className = "chip"; b.textContent = l;
    b.addEventListener("click", () => { s.limitOn = true; s.limitSecs = v; save(); syncInputs(); render(); });
    lc.appendChild(b);
  });

  qa("[data-key]").forEach((el) => {
    const k = el.dataset.key;
    el.addEventListener(el.dataset.evt || "input", () => {
      const t = el.dataset.type;
      s[k] = t === "bool" ? el.checked : t === "int" ? parseInt(el.value, 10) || 0 : t === "float" ? parseFloat(el.value) : el.value;
      save();
      if (k === "onTop") appWindow.setAlwaysOnTop(s.onTop);
      if (k === "closeToTray") invoke("set_close_to_tray", { on: s.closeToTray });
      if (k.startsWith("hk")) applyHotkeys();
      if (k === "uiScale") applyTheme();
      if (k === "camOn") (s.camOn ? camOpen() : camClose());
      if (k === "camDevice" && s.camOn) camOpen();
      if (k === "autostart") invoke("set_autostart", { on: s.autostart }).catch((e) => toast(String(e), "err"));
      if (k === "folder") updateDisk();
      if (["res", "fps", "quality", "codec", "bitrate"].includes(k)) $("profile").value = "";
      render(); refreshSummary();
    });
  });

  qa(".nav").forEach((n) => n.addEventListener("click", () => showPage(n.dataset.page)));
  qa("#modes button").forEach((b) => b.addEventListener("click", () => { if (recording) return; s.source = b.dataset.mode; save(); render(); refreshSummary(); }));
  $("btn-rec").addEventListener("click", () => (recording || counting !== null || schedTimer !== null ? stop() : go(s.source)));
  $("btn-pause").addEventListener("click", togglePause);
  $("btn-stop").addEventListener("click", stop);
  $("btn-shot").addEventListener("click", screenshot);
  $("btn-mutemic").addEventListener("click", () => toggleMute("mic"));
  $("btn-mutesys").addEventListener("click", () => toggleMute("sys"));
  $("refresh").addEventListener("click", async () => { await loadWindows(); save(); refreshSummary(); });
  $("pick").addEventListener("click", () => { startAfterRegion = false; pickRegion(); });
  $("profile").addEventListener("change", (e) => applyProfile(e.target.value));
  $("prof-save").addEventListener("click", saveProfile);
  $("prof-del").addEventListener("click", deleteProfile);
  $("region-save").addEventListener("click", saveRegion);
  $("browse").addEventListener("click", async () => {
    const dir = await open({ directory: true, defaultPath: s.folder });
    if (typeof dir === "string") { s.folder = dir; syncInputs(); save(); }
  });
  $("mark-choose").addEventListener("click", async () => {
    const f = await open({ filters: [{ name: "PNG image", extensions: ["png"] }] });
    if (typeof f === "string") { s.markPath = f; save(); updateMarkName(); }
  });
  $("mark-clear").addEventListener("click", () => { s.markPath = ""; save(); updateMarkName(); });
  $("lib-refresh").addEventListener("click", loadLibrary);
  $("lib-folder").addEventListener("click", () => invoke("open_path", { path: s.folder }));
  ["lib-search", "lib-kind", "lib-sort"].forEach((id) => $(id).addEventListener("input", renderLibrary));
  $("set-search").addEventListener("input", (e) => {
    const q = e.target.value.trim().toLowerCase();
    qa("#cards .card").forEach((c) => (c.hidden = q && !(c.dataset.tags + " " + c.textContent).toLowerCase().includes(q)));
  });
  $("exp").addEventListener("click", () => navigator.clipboard.writeText(JSON.stringify(s)).then(() => toast("Settings copied to clipboard", "ok")).catch(() => toast("Clipboard blocked", "err")));
  $("imp").addEventListener("click", async () => {
    try {
      const txt = await navigator.clipboard.readText();
      Object.assign(s, JSON.parse(txt)); save(); location.reload();
    } catch { toast("Clipboard does not hold SimpleCam settings", "err"); }
  });
  $("defaults").addEventListener("click", async () => {
    if (await modal({ title: "Reset all settings?", msg: "Your recordings are not touched.", ok: "Reset" })) {
      s = { ...DEF, folder: s.folder }; save(); setTimeout(() => location.reload(), 350);
    }
  });
  $("upd").addEventListener("click", () => invoke("open_url", { url: "https://github.com/BrailStudio/SimpleCam/releases" }));
  $("openlog").addEventListener("click", () => invoke("open_log"));
  $("sysinfo").addEventListener("click", () => {
    const info = `SimpleCam 2.0\n${navigator.userAgent}\nScreen ${screen.width}x${screen.height} @${devicePixelRatio}\nMonitors: ${monitors.map((m) => m.name).join(", ")}\nSettings: ${JSON.stringify(s)}`;
    navigator.clipboard.writeText(info).then(() => toast("System info copied", "ok")).catch(() => {});
  });
  $("m-ok").addEventListener("click", () => closeModal($("m-input").hidden ? true : $("m-input").value));
  $("m-cancel").addEventListener("click", () => closeModal(null));
  $("m-input").addEventListener("keydown", (e) => { if (e.key === "Enter") $("m-ok").click(); if (e.key === "Escape") $("m-cancel").click(); });
  window.matchMedia("(prefers-color-scheme: light)").addEventListener("change", applyTheme);

  await listen("hotkey-monitor", () => go("screen", true));
  await listen("hotkey-window", () => go("window", true));
  await listen("hotkey-region", () => go("region", true));
  await listen("hotkey-pause", togglePause);
  await listen("hotkey-shot", screenshot);
  await listen("hotkey-mute", () => toggleMute("mic"));
  await listen("tray-action", (e) => (e.payload === "rec" ? go("screen") : e.payload === "stop" ? stop() : screenshot()));
  await listen("auto-stopped", async (e) => {
    await finished(e.payload);
    if (s.splitOn && !userStop) {
      const free = await invoke("disk_free", { folder: s.folder }).catch(() => 0);
      if (free > Math.max(s.minFreeMb, 200) * 1048576) setTimeout(startNow, 400);
      else toast("Not enough free disk space to continue", "err");
    }
  });
  await listen("screenshot-saved", (e) => { toast("Screenshot saved", "ok"); log("screenshot " + e.payload); if (!$("page-library").hidden) loadLibrary(); });
  await listen("close-requested", async () => {
    const yes = await modal({ title: "Recording in progress", msg: "Stop recording and exit?", ok: "Stop and exit", cancel: "Keep recording" });
    if (yes) invoke("quit_app");
  });
  await listen("region-selected", (e) => {
    const r = e.payload;
    Object.assign(s, { regionX: r.x, regionY: r.y, regionW: r.w, regionH: r.h, source: "region" });
    save(); syncInputs(); render(); refreshSummary();
    toast(`Region ${r.w}\u00d7${r.h}`);
    if (startAfterRegion) { startAfterRegion = false; begin(); }
  });

  updateMarkName(); updateDisk();
  if (s.camOn) camOpen();
  await applyHotkeys();
  invoke("set_close_to_tray", { on: s.closeToTray });
  if (s.onTop) appWindow.setAlwaysOnTop(true);
  setInterval(poll, 500);
  setInterval(pollLevel, 150);
  render(); refreshSummary();
  setStatus(`Ready. ${s.hkMonitor} monitor \u00b7 ${s.hkWindow} window \u00b7 ${s.hkRegion} region`);
  log("SimpleCam 2.0 started");
  runCli();
}

init().catch((e) => { document.body.insertAdjacentText("afterbegin", "Startup error: " + e); log("STARTUP ERROR " + e); });
