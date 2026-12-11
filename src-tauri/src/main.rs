// Hide the console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, State,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
use windows_capture::{
    capture::{CaptureControl, Context, GraphicsCaptureApiHandler},
    encoder::{
        AudioSettingsBuilder, AudioSettingsSubType, ContainerSettingsBuilder, VideoEncoder,
        VideoSettingsBuilder, VideoSettingsSubType,
    },
    frame::Frame,
    graphics_capture_api::InternalCaptureControl,
    monitor::Monitor,
    settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
        MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
    },
    window::Window,
};

type Err = Box<dyn std::error::Error + Send + Sync>;

// ───────────────────────── pause state ─────────────────────────

static AUDIO_LEVEL: AtomicU32 = AtomicU32::new(0);
static CAM: Mutex<Option<(u32, u32, Vec<u8>)>> = Mutex::new(None);

#[repr(C)]
struct Pt {
    x: i32,
    y: i32,
}

#[link(name = "user32")]
extern "system" {
    fn GetCursorPos(p: *mut Pt) -> i32;
    fn GetAsyncKeyState(vk: i32) -> i16;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetDiskFreeSpaceExW(dir: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> i32;
}

fn cursor_pos() -> Option<(i32, i32)> {
    let mut p = Pt { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut p) } != 0 {
        Some((p.x, p.y))
    } else {
        None
    }
}

fn key_down(vk: i32) -> bool {
    unsafe { GetAsyncKeyState(vk) < 0 }
}

fn disk_free_bytes(path: &str) -> u64 {
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) };
    if ok != 0 { avail } else { u64::MAX }
}

struct Mark {
    w: u32,
    h: u32,
    rgba: Vec<u8>,
}

fn pressed_keys() -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if key_down(0x11) { parts.push("CTRL".into()); }
    if key_down(0x12) { parts.push("ALT".into()); }
    if key_down(0x10) { parts.push("SHIFT".into()); }
    if key_down(0x5B) || key_down(0x5C) { parts.push("WIN".into()); }
    let mut key: Option<String> = None;
    for vk in 0x41i32..=0x5A {
        if key_down(vk) { key = Some(((vk as u8) as char).to_string()); break; }
    }
    if key.is_none() {
        for vk in 0x30i32..=0x39 {
            if key_down(vk) { key = Some(((vk as u8) as char).to_string()); break; }
        }
    }
    if key.is_none() {
        for f in 0..12 {
            if key_down(0x70 + f) { key = Some(format!("F{}", f + 1)); break; }
        }
    }
    if key.is_none() {
        let named: &[(i32, &str)] = &[
            (0x20, "SPACE"), (0x0D, "ENTER"), (0x1B, "ESC"), (0x09, "TAB"), (0x08, "BACKSPACE"),
            (0x2E, "DELETE"), (0x25, "LEFT"), (0x26, "UP"), (0x27, "RIGHT"), (0x28, "DOWN"),
            (0x24, "HOME"), (0x23, "END"), (0x21, "PAGEUP"), (0x22, "PAGEDOWN"), (0x2D, "INSERT"),
            (0x14, "CAPS"), (0x2C, "PRTSC"),
        ];
        for (vk, n) in named {
            if key_down(*vk) { key = Some(n.to_string()); break; }
        }
    }
    let k = key?;
    parts.push(k);
    Some(parts.join(" + "))
}

fn corner(pos: &str, w: usize, h: usize, bw: usize, bh: usize) -> (usize, usize) {
    let m = h / 40 + 4;
    match pos {
        "tl" => (m, m),
        "tr" => (w.saturating_sub(bw + m), m),
        "bl" => (m, h.saturating_sub(bh + m)),
        _ => (w.saturating_sub(bw + m), h.saturating_sub(bh + m)),
    }
}

/// Alpha-blend an RGBA image (scaled, nearest) into a bottom-up BGRA frame.
#[allow(clippy::too_many_arguments)]
fn blit(buf: &mut [u8], w: usize, h: usize, img: &[u8], iw: usize, ih: usize, x0: usize, y0: usize, dw: usize, dh: usize, opacity: u32) {
    if iw == 0 || ih == 0 || dw == 0 || dh == 0 {
        return;
    }
    for dy in 0..dh {
        let y = y0 + dy;
        if y >= h { break; }
        let sy = dy * ih / dh;
        for dx in 0..dw {
            let x = x0 + dx;
            if x >= w { break; }
            let si = (sy * iw + dx * iw / dw) * 4;
            if si + 3 >= img.len() { continue; }
            let a = img[si + 3] as u32 * opacity / 255;
            let di = ((h - 1 - y) * w + x) * 4;
            for c in 0..3 {
                let s = img[si + 2 - c] as u32;
                buf[di + c] = ((s * a + buf[di + c] as u32 * (255 - a)) / 255) as u8;
            }
            buf[di + 3] = 255;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_cursor_fx(buf: &mut [u8], w: usize, h: usize, cx: i32, cy: i32, r: i32, highlight: bool, clicks: bool, left: bool, right: bool) {
    if buf.len() < w * h * 4 {
        return;
    }
    let pressed = clicks && (left || right);
    let ring_r = (r as f32 * 1.25) as i32;
    let thick = (r as f32 / 6.0).max(2.0);
    let outer = if pressed { ring_r + 2 } else { r };
    for y in (cy - outer - 1).max(0)..=(cy + outer + 1).min(h as i32 - 1) {
        for x in (cx - outer - 1).max(0)..=(cx + outer + 1).min(w as i32 - 1) {
            let d = (((x - cx) * (x - cx) + (y - cy) * (y - cy)) as f32).sqrt();
            let layer: Option<([u32; 3], u32)> = if pressed && d <= ring_r as f32 && d >= ring_r as f32 - thick {
                Some((if left { [60, 60, 255] } else { [255, 150, 60] }, 230))
            } else if highlight && d <= r as f32 {
                Some(([0, 230, 255], 90))
            } else {
                None
            };
            if let Some((c, a)) = layer {
                let i = (((h as i32 - 1 - y) as usize) * w + x as usize) * 4;
                for k in 0..3 {
                    buf[i + k] = ((c[k] * a + buf[i + k] as u32 * (255 - a)) / 255) as u8;
                }
            }
        }
    }
}

fn draw_label(buf: &mut [u8], w: usize, h: usize, text: &str) {
    if buf.len() < w * h * 4 || text.is_empty() {
        return;
    }
    let scale = ((h / 260).max(1) * 2).min(14);
    let pad = 3 * scale;
    let bw = text.chars().count() * 6 * scale + pad * 2;
    let bh = 7 * scale + pad * 2;
    let x0 = w.saturating_sub(bw) / 2;
    let y0 = h.saturating_sub(bh + h / 18);
    for y in y0..(y0 + bh).min(h) {
        for x in x0..(x0 + bw).min(w) {
            let i = ((h - 1 - y) * w + x) * 4;
            for c in 0..3 {
                buf[i + c] = (buf[i + c] as u32 * 2 / 5) as u8;
            }
        }
    }
    for (ci, ch) in text.chars().enumerate() {
        let g = glyph(ch);
        for (r, row) in g.iter().enumerate() {
            for col in 0..5 {
                if row & (0x10 >> col) == 0 { continue; }
                for dy in 0..scale {
                    for dx in 0..scale {
                        let px = x0 + pad + ci * 6 * scale + col * scale + dx;
                        let py = y0 + pad + r * scale + dy;
                        if px < w && py < h {
                            let i = ((h - 1 - py) * w + px) * 4;
                            buf[i] = 255; buf[i + 1] = 255; buf[i + 2] = 255;
                        }
                    }
                }
            }
        }
    }
}

#[derive(Default)]
struct PauseState {
    inner: Mutex<(Option<Instant>, Duration)>, // (paused since, total paused)
    mic_muted: AtomicBool,
    sys_muted: AtomicBool,
}

impl PauseState {
    fn is_paused(&self) -> bool {
        self.inner.lock().map(|g| g.0.is_some()).unwrap_or(false)
    }
    fn pause(&self) {
        if let Ok(mut g) = self.inner.lock() {
            if g.0.is_none() {
                g.0 = Some(Instant::now());
            }
        }
    }
    fn resume(&self) {
        if let Ok(mut g) = self.inner.lock() {
            if let Some(t) = g.0.take() {
                g.1 += t.elapsed();
            }
        }
    }
    /// Time since `start` with paused periods removed.
    fn effective(&self, start: Instant) -> Duration {
        let mut paused = Duration::ZERO;
        if let Ok(g) = self.inner.lock() {
            paused = g.1;
            if let Some(t) = g.0 {
                paused += t.elapsed();
            }
        }
        start.elapsed().saturating_sub(paused)
    }
}

// ───────────────────────── audio (mic + system sound) ─────────────────────────

type Queue = Arc<Mutex<VecDeque<f32>>>;

/// Converts any-rate / any-channel float audio into 48 kHz stereo (linear resampling).
struct Conv {
    ratio: f64,
    pos: f64,
    prev: [f32; 2],
    ch: usize,
}

impl Conv {
    fn push(&mut self, data: &[f32], out: &mut VecDeque<f32>) {
        let ch = self.ch.max(1);
        let frames = data.len() / ch;
        if frames == 0 {
            return;
        }
        let frame_at = |i: usize| -> [f32; 2] {
            let l = data[i * ch];
            let r = if ch > 1 { data[i * ch + 1] } else { l };
            [l, r]
        };
        // virtual sequence: s[0] = previous last frame, s[i + 1] = frame i
        let s = |i: usize, prev: [f32; 2]| if i == 0 { prev } else { frame_at(i - 1) };
        while self.pos + 1.0 <= frames as f64 {
            let i = self.pos.floor() as usize;
            let f = (self.pos - i as f64) as f32;
            let a = s(i, self.prev);
            let b = s(i + 1, self.prev);
            out.push_back(a[0] * (1.0 - f) + b[0] * f);
            out.push_back(a[1] * (1.0 - f) + b[1] * f);
            self.pos += self.ratio;
        }
        self.pos -= frames as f64;
        self.prev = frame_at(frames - 1);
    }
}

fn build_stream<T>(
    dev: &cpal::Device,
    cfg: &cpal::StreamConfig,
    q: Queue,
) -> Result<cpal::Stream, Err>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let mut conv = Conv {
        ratio: cfg.sample_rate.0 as f64 / 48_000.0,
        pos: 0.0,
        prev: [0.0; 2],
        ch: cfg.channels as usize,
    };
    let mut tmp: Vec<f32> = Vec::new();
    let stream = dev.build_input_stream(
        cfg,
        move |data: &[T], _| {
            tmp.clear();
            tmp.extend(data.iter().map(|s| f32::from_sample(*s)));
            if let Ok(mut q) = q.lock() {
                conv.push(&tmp, &mut q);
            }
        },
        |e| eprintln!("audio stream error: {e}"),
        None,
    )?;
    Ok(stream)
}

fn open_stream(dev: &cpal::Device, cfg: cpal::SupportedStreamConfig) -> Option<(cpal::Stream, Queue)> {
    let q: Queue = Arc::new(Mutex::new(VecDeque::new()));
    let conf = cfg.config();
    let stream = match cfg.sample_format() {
        SampleFormat::F32 => build_stream::<f32>(dev, &conf, q.clone()),
        SampleFormat::I16 => build_stream::<i16>(dev, &conf, q.clone()),
        SampleFormat::U16 => build_stream::<u16>(dev, &conf, q.clone()),
        SampleFormat::I32 => build_stream::<i32>(dev, &conf, q.clone()),
        _ => return None,
    }
    .ok()?;
    stream.play().ok()?;
    Some((stream, q))
}

fn audio_thread(
    mic: Option<String>,
    sys: bool,
    pause: Arc<PauseState>,
    tx: mpsc::Sender<(i64, Vec<u8>)>,
    stop: Arc<AtomicBool>,
    mic_gain: f32,
    sys_gain: f32,
) {
    let host = cpal::default_host();
    let mut streams: Vec<cpal::Stream> = Vec::new();
    let mut queues: Vec<(Queue, f32, bool)> = Vec::new();

    if let Some(name) = mic {
        let dev = if name.is_empty() {
            host.default_input_device()
        } else {
            host.input_devices()
                .ok()
                .and_then(|mut d| d.find(|x| x.name().map(|n| n == name).unwrap_or(false)))
                .or_else(|| host.default_input_device())
        };
        if let Some(dev) = dev {
            if let Ok(cfg) = dev.default_input_config() {
                if let Some((s, q)) = open_stream(&dev, cfg) {
                    streams.push(s);
                    queues.push((q, mic_gain, true));
                }
            }
        }
    }
    if sys {
        // Input stream on the default OUTPUT device = WASAPI loopback (what you hear).
        if let Some(dev) = host.default_output_device() {
            if let Ok(cfg) = dev.default_output_config() {
                if let Some((s, q)) = open_stream(&dev, cfg) {
                    streams.push(s);
                    queues.push((q, sys_gain, false));
                }
            }
        }
    }

    let t0 = Instant::now();
    let mut sent: u64 = 0;
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(10));
        if pause.is_paused() {
            AUDIO_LEVEL.store(0, Ordering::Relaxed);
            for (qu, _, _) in &queues {
                if let Ok(mut g) = qu.lock() {
                    g.clear();
                }
            }
            continue;
        }
        // wall-clock driven: loopback delivers nothing while silent, so never wait on it
        let target = (pause.effective(t0).as_secs_f64() * 48_000.0) as u64;
        if target <= sent {
            continue;
        }
        let n = (target - sent) as usize;
        let mut mix = vec![0f32; n * 2];
        for (qu, gain, is_mic) in &queues {
            let muted = if *is_mic {
                pause.mic_muted.load(Ordering::Relaxed)
            } else {
                pause.sys_muted.load(Ordering::Relaxed)
            };
            let g_eff = if muted { 0.0 } else { *gain };
            if let Ok(mut g) = qu.lock() {
                let take = g.len().min(n * 2);
                for slot in mix.iter_mut().take(take) {
                    *slot += g.pop_front().unwrap_or(0.0) * g_eff;
                }
                let keep = 48_000 / 4 * 2;
                while g.len() > keep {
                    g.pop_front();
                }
            }
        }
        let rms = (mix.iter().map(|v| v * v).sum::<f32>() / mix.len().max(1) as f32).sqrt();
        AUDIO_LEVEL.store((rms.min(1.0) * 1000.0) as u32, Ordering::Relaxed);
        let mut bytes = Vec::with_capacity(n * 4);
        for v in mix {
            let s = (v.clamp(-1.0, 1.0) * 32767.0) as i16;
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        let ts = (sent as i64) * 10_000_000 / 48_000;
        sent += n as u64;
        if tx.send((ts, bytes)).is_err() {
            break;
        }
    }
    drop(streams);
}

struct AudioHandle {
    stop: Arc<AtomicBool>,
    rx: mpsc::Receiver<(i64, Vec<u8>)>,
    join: Option<std::thread::JoinHandle<()>>,
}

fn start_audio(
    mic: Option<String>,
    sys: bool,
    pause: Arc<PauseState>,
    mic_gain: f32,
    sys_gain: f32,
) -> Option<AudioHandle> {
    if mic.is_none() && !sys {
        return None;
    }
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    let join = std::thread::spawn(move || audio_thread(mic, sys, pause, tx, s2, mic_gain, sys_gain));
    Some(AudioHandle { stop, rx, join: Some(join) })
}

// ───────────────────────── text overlay (timestamp / caption) ─────────────────────────

fn glyph(c: char) -> [u8; 7] {
    match c {
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x11, 0x0A, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '-' => [0, 0, 0, 0x1F, 0, 0, 0],
        ':' => [0, 0x04, 0x04, 0, 0x04, 0x04, 0],
        '.' => [0, 0, 0, 0, 0, 0x0C, 0x0C],
        '/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
        '_' => [0, 0, 0, 0, 0, 0, 0x1F],
        '+' => [0, 0x04, 0x04, 0x1F, 0x04, 0x04, 0],
        _ => [0; 7],
    }
}

fn draw_overlays(buf: &mut [u8], w: usize, h: usize, cfg: &Config, idx: u64) {
    if buf.len() < w * h * 4 {
        return;
    }
    if let Some(m) = &cfg.mark {
        let dw = (w * cfg.mark_size.clamp(2, 100) as usize / 100).max(8);
        let dh = (dw * m.h as usize / (m.w as usize).max(1)).max(1);
        let (x0, y0) = corner(&cfg.mark_pos, w, h, dw, dh);
        blit(buf, w, h, &m.rgba, m.w as usize, m.h as usize, x0, y0, dw, dh, cfg.mark_opacity.clamp(5, 100) * 255 / 100);
    }
    if cfg.cam_on {
        if let Ok(g) = CAM.lock() {
            if let Some((cw, ch, data)) = g.as_ref() {
                let dw = (w * cfg.cam_size.clamp(8, 50) as usize / 100).max(16);
                let dh = (dw * (*ch as usize) / (*cw as usize).max(1)).max(1);
                let (x0, y0) = corner(&cfg.cam_pos, w, h, dw, dh);
                blit(buf, w, h, data, *cw as usize, *ch as usize, x0, y0, dw, dh, 255);
            }
        }
    }
    let mut lines: Vec<String> = Vec::new();
    let cap = cfg.caption.trim().to_uppercase();
    if !cap.is_empty() {
        lines.push(cap);
    }
    if cfg.timestamp {
        lines.push(chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string());
    }
    if cfg.elapsed_overlay {
        let t = idx / cfg.fps.max(1) as u64;
        lines.push(format!("REC {:02}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60));
    }
    if lines.is_empty() || buf.len() < w * h * 4 {
        return;
    }
    let scale = ((h / 320).max(1) * cfg.overlay_scale.clamp(1, 4) as usize).min(12);
    let pad = 2 * scale;
    let line_h = 7 * scale + pad;
    let text_w = lines.iter().map(|l| l.chars().count() * 6 * scale).max().unwrap_or(0);
    let box_w = text_w + pad * 2;
    let box_h = lines.len() * line_h + pad;
    let margin = 6 * scale;
    let (x0, y0) = match cfg.overlay_pos.as_str() {
        "tl" => (margin, margin),
        "tr" => (w.saturating_sub(box_w + margin), margin),
        "bl" => (margin, h.saturating_sub(box_h + margin)),
        _ => (w.saturating_sub(box_w + margin), h.saturating_sub(box_h + margin)),
    };
    for y in y0..(y0 + box_h).min(h) {
        for x in x0..(x0 + box_w).min(w) {
            let i = ((h - 1 - y) * w + x) * 4;
            for c in 0..3 {
                buf[i + c] = (buf[i + c] as u32 * 2 / 5) as u8;
            }
            buf[i + 3] = 255;
        }
    }
    for (li, line) in lines.iter().enumerate() {
        let ty = y0 + pad + li * line_h;
        for (ci, ch) in line.chars().enumerate() {
            let g = glyph(ch);
            let tx = x0 + pad + ci * 6 * scale;
            for (r, row) in g.iter().enumerate() {
                for col in 0..5 {
                    if row & (0x10 >> col) == 0 {
                        continue;
                    }
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let (px, py) = (tx + col * scale + dx, ty + r * scale + dy);
                            if px < w && py < h {
                                let i = ((h - 1 - py) * w + px) * 4;
                                buf[i] = 255;
                                buf[i + 1] = 255;
                                buf[i + 2] = 255;
                                buf[i + 3] = 255;
                            }
                        }
                    }
                }
            }
        }
    }
}

// ───────────────────────── capture handler ─────────────────────────

#[derive(Clone)]
struct Config {
    path: String,
    width: u32,
    height: u32,
    fps: u32,
    bitrate: u32,
    hevc: bool,
    cursor: bool,
    border: bool,
    compat: bool,
    crop: Option<(u32, u32, u32, u32)>, // x, y, w, h inside the captured display
    mic: Option<String>,
    sys_audio: bool,
    timestamp: bool,
    caption: String,
    overlay_pos: String,
    overlay_scale: u32,
    audio_kbps: u32,
    mic_gain: u32,
    sys_gain: u32,
    elapsed_overlay: bool,
    final_path: String,
    cursor_fx: bool,
    click_fx: bool,
    follow: bool,
    show_keys: bool,
    fx_ok: bool,
    origin: (i32, i32),
    cam_on: bool,
    cam_pos: String,
    cam_size: u32,
    mark_pos: String,
    mark_size: u32,
    mark_opacity: u32,
    mark: Option<Arc<Mark>>,
    audio_flac: bool,
    pause: Arc<PauseState>,
}

impl Config {
    fn overlay_on(&self) -> bool {
        self.timestamp || self.elapsed_overlay || self.cam_on || self.mark.is_some() || !self.caption.trim().is_empty()
    }
    fn has_audio(&self) -> bool {
        self.mic.is_some() || self.sys_audio
    }
}

struct Recorder {
    encoder: Option<VideoEncoder>,
    cfg: Config,
    start: Option<Instant>,
    next_idx: u64,
    last: Vec<u8>, // last clean frame (no overlay)
    cur: Vec<u8>,
    work: Vec<u8>,
    have_last: bool,
    audio: Option<AudioHandle>,
    pan: Option<(f32, f32)>,
    key_text: String,
    key_until: Option<Instant>,
}

fn ts(idx: u64, fps: u32) -> i64 {
    (idx as i64) * 10_000_000 / fps as i64
}

fn emit(enc: &mut VideoEncoder, clean: &[u8], work: &mut Vec<u8>, cfg: &Config, idx: u64) -> Result<(), Err> {
    if cfg.overlay_on() {
        work.clear();
        work.extend_from_slice(clean);
        draw_overlays(work, cfg.width as usize, cfg.height as usize, cfg, idx);
        enc.send_frame_buffer(work, ts(idx, cfg.fps))?;
    } else {
        enc.send_frame_buffer(clean, ts(idx, cfg.fps))?;
    }
    Ok(())
}

/// Crop + scale a BGRA frame (single thread).
#[allow(clippy::too_many_arguments)]
fn scale_bgra_single(
    src: &[u8], pitch: usize, cx: usize, cy: usize, sw: usize, sh: usize,
    dst: &mut Vec<u8>, dw: usize, dh: usize,
) {
    dst.resize(dw * dh * 4, 0);
    if sw == 0 || sh == 0 {
        return;
    }
    if sw == dw && sh == dh {
        for y in 0..dh {
            let s = (cy + y) * pitch + cx * 4;
            let oy = dh - 1 - y;
            dst[oy * dw * 4..(oy + 1) * dw * 4].copy_from_slice(&src[s..s + dw * 4]);
        }
        return;
    }
    let xr = ((sw as u64) << 16) / dw as u64;
    let yr = ((sh as u64) << 16) / dh as u64;
    let mut xs: Vec<(usize, usize, u32)> = Vec::with_capacity(dw);
    for dx in 0..dw {
        let fx = (dx as u64 * xr + xr / 2).saturating_sub(1 << 15);
        let x0 = ((fx >> 16) as usize).min(sw - 1);
        let x1 = (x0 + 1).min(sw - 1);
        xs.push((x0 * 4, x1 * 4, ((fx >> 8) & 0xff) as u32));
    }
    for dy in 0..dh {
        let fy = (dy as u64 * yr + yr / 2).saturating_sub(1 << 15);
        let y0 = ((fy >> 16) as usize).min(sh - 1);
        let y1 = (y0 + 1).min(sh - 1);
        let wy = ((fy >> 8) & 0xff) as u32;
        let b0 = (cy + y0) * pitch + cx * 4;
        let b1 = (cy + y1) * pitch + cx * 4;
        let r0 = &src[b0..b0 + sw * 4];
        let r1 = &src[b1..b1 + sw * 4];
        let oy = dh - 1 - dy;
        let out = &mut dst[oy * dw * 4..(oy + 1) * dw * 4];
        for (dx, &(a, b, wx)) in xs.iter().enumerate() {
            let o = dx * 4;
            for c in 0..4 {
                let top = r0[a + c] as u32 * (256 - wx) + r0[b + c] as u32 * wx;
                let bot = r1[a + c] as u32 * (256 - wx) + r1[b + c] as u32 * wx;
                out[o + c] = ((top * (256 - wy) + bot * wy) >> 16) as u8;
            }
        }
    }
}

/// Crop + scale a BGRA frame; large outputs are split across CPU cores.
#[allow(clippy::too_many_arguments)]
fn scale_bgra(src: &[u8], pitch: usize, cx: usize, cy: usize, sw: usize, sh: usize, dst: &mut Vec<u8>, dw: usize, dh: usize) {
    if (sw == dw && sh == dh) || dw * dh < 600_000 || sw == 0 || sh == 0 {
        return scale_bgra_single(src, pitch, cx, cy, sw, sh, dst, dw, dh);
    }
    dst.resize(dw * dh * 4, 0);
    let xr = ((sw as u64) << 16) / dw as u64;
    let yr = ((sh as u64) << 16) / dh as u64;
    let mut xs: Vec<(usize, usize, u32)> = Vec::with_capacity(dw);
    for dx in 0..dw {
        let fx = (dx as u64 * xr + xr / 2).saturating_sub(1 << 15);
        let x0 = ((fx >> 16) as usize).min(sw - 1);
        xs.push((x0 * 4, (x0 + 1).min(sw - 1) * 4, ((fx >> 8) & 0xff) as u32));
    }
    let xs = &xs;
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(2, 8);
    let per = dh.div_ceil(threads);
    std::thread::scope(|sc| {
        for (ci, group) in dst.chunks_mut(per * dw * 4).enumerate() {
            sc.spawn(move || {
                for (ri, out) in group.chunks_mut(dw * 4).enumerate() {
                    let oy = ci * per + ri;
                    let dy = dh - 1 - oy;
                    let fy = (dy as u64 * yr + yr / 2).saturating_sub(1 << 15);
                    let y0 = ((fy >> 16) as usize).min(sh - 1);
                    let y1 = (y0 + 1).min(sh - 1);
                    let wy = ((fy >> 8) & 0xff) as u32;
                    let b0 = (cy + y0) * pitch + cx * 4;
                    let b1 = (cy + y1) * pitch + cx * 4;
                    let r0 = &src[b0..b0 + sw * 4];
                    let r1 = &src[b1..b1 + sw * 4];
                    for (dx, &(a, b, wx)) in xs.iter().enumerate() {
                        let o = dx * 4;
                        for c in 0..4 {
                            let top = r0[a + c] as u32 * (256 - wx) + r0[b + c] as u32 * wx;
                            let bot = r1[a + c] as u32 * (256 - wx) + r1[b + c] as u32 * wx;
                            out[o + c] = ((top * (256 - wy) + bot * wy) >> 16) as u8;
                        }
                    }
                }
            });
        }
    });
}

impl GraphicsCaptureApiHandler for Recorder {
    type Flags = Config;
    type Error = Err;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        let c = ctx.flags;
        let sub = if c.hevc { VideoSettingsSubType::HEVC } else { VideoSettingsSubType::H264 };
        let audio_settings = if c.has_audio() {
            AudioSettingsBuilder::default()
                .sample_rate(48_000)
                .channel_count(2)
                .bitrate(c.audio_kbps * 1000)
                .sub_type(if c.audio_flac { AudioSettingsSubType::FLAC } else { AudioSettingsSubType::AAC })
        } else {
            AudioSettingsBuilder::default().disabled(true)
        };
        let encoder = VideoEncoder::new(
            VideoSettingsBuilder::new(c.width, c.height)
                .sub_type(sub)
                .frame_rate(c.fps)
                .bitrate(c.bitrate),
            audio_settings,
            ContainerSettingsBuilder::default(),
            &c.path,
        )?;
        let audio = start_audio(
            c.mic.clone(),
            c.sys_audio,
            c.pause.clone(),
            c.mic_gain as f32 / 100.0,
            c.sys_gain as f32 / 100.0,
        );
        Ok(Self {
            encoder: Some(encoder),
            cfg: c,
            start: None,
            next_idx: 0,
            last: Vec::new(),
            cur: Vec::new(),
            work: Vec::new(),
            have_last: false,
            audio,
            pan: None,
            key_text: String::new(),
            key_until: None,
        })
    }

    fn on_frame_arrived(&mut self, frame: &mut Frame, _ctl: InternalCaptureControl) -> Result<(), Self::Error> {
        if let (Some(a), Some(enc)) = (self.audio.as_ref(), self.encoder.as_mut()) {
            while let Ok((t, b)) = a.rx.try_recv() {
                let _ = enc.send_audio_buffer(&b, t);
            }
        }
        let Some(enc) = self.encoder.as_mut() else { return Ok(()) };

        // "Fast" mode: GPU frame straight to the encoder (no region/audio/overlay).
        if !self.cfg.compat {
            enc.send_frame(frame)?;
            return Ok(());
        }
        if self.cfg.pause.is_paused() {
            return Ok(());
        }

        let start = *self.start.get_or_insert_with(Instant::now);
        let fps = self.cfg.fps;
        let idx = (self.cfg.pause.effective(start).as_nanos() * fps as u128 / 1_000_000_000) as u64;

        {
            let mut fb = frame.buffer()?;
            let (fw, fh, pitch) = (fb.width() as usize, fb.height() as usize, fb.row_pitch() as usize);
            let (mut cx, mut cy, cw, ch) = match self.cfg.crop {
                Some((x, y, w, h)) => {
                    let x = (x as usize).min(fw.saturating_sub(2));
                    let y = (y as usize).min(fh.saturating_sub(2));
                    (x, y, (w as usize).min(fw - x).max(2), (h as usize).min(fh - y).max(2))
                }
                None => (0, 0, fw, fh),
            };
            if self.cfg.follow && self.cfg.crop.is_some() && self.cfg.fx_ok {
                if let Some((px, py)) = cursor_pos() {
                    let tx = ((px - self.cfg.origin.0) as f32 - cw as f32 / 2.0).clamp(0.0, fw.saturating_sub(cw) as f32);
                    let ty = ((py - self.cfg.origin.1) as f32 - ch as f32 / 2.0).clamp(0.0, fh.saturating_sub(ch) as f32);
                    let (p0x, p0y) = self.pan.unwrap_or((tx, ty));
                    let (nx, ny) = (p0x + (tx - p0x) * 0.18, p0y + (ty - p0y) * 0.18);
                    self.pan = Some((nx, ny));
                    cx = nx as usize;
                    cy = ny as usize;
                }
            }
            scale_bgra(
                fb.as_raw_buffer(), pitch, cx, cy, cw, ch,
                &mut self.cur, self.cfg.width as usize, self.cfg.height as usize,
            );
            let (ow, oh) = (self.cfg.width as usize, self.cfg.height as usize);
            if (self.cfg.cursor_fx || self.cfg.click_fx) && self.cfg.fx_ok {
                if let Some((px, py)) = cursor_pos() {
                    let fx = (px - self.cfg.origin.0) as f32 - cx as f32;
                    let fy = (py - self.cfg.origin.1) as f32 - cy as f32;
                    if fx >= 0.0 && fy >= 0.0 && fx < cw as f32 && fy < ch as f32 {
                        let ox = (fx * ow as f32 / cw as f32) as i32;
                        let oy = (fy * oh as f32 / ch as f32) as i32;
                        let r = ((26.0 * ow as f32 / cw as f32) as i32).max(8);
                        draw_cursor_fx(&mut self.cur, ow, oh, ox, oy, r, self.cfg.cursor_fx, self.cfg.click_fx, key_down(0x01), key_down(0x02));
                    }
                }
            }
            if self.cfg.show_keys {
                if let Some(label) = pressed_keys() {
                    self.key_text = label;
                    self.key_until = Some(Instant::now() + Duration::from_millis(1500));
                }
                if let Some(until) = self.key_until {
                    if Instant::now() < until {
                        draw_label(&mut self.cur, ow, oh, &self.key_text);
                    } else {
                        self.key_until = None;
                    }
                }
            }
        }

        if self.have_last {
            while self.next_idx < idx {
                emit(enc, &self.last, &mut self.work, &self.cfg, self.next_idx)?;
                self.next_idx += 1;
            }
        }
        if idx >= self.next_idx {
            emit(enc, &self.cur, &mut self.work, &self.cfg, idx)?;
            self.next_idx = idx + 1;
        }
        std::mem::swap(&mut self.last, &mut self.cur);
        self.have_last = true;
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        if let Some(a) = self.audio.as_mut() {
            a.stop.store(true, Ordering::SeqCst);
            if let Some(j) = a.join.take() {
                let _ = j.join();
            }
        }
        if let (Some(a), Some(enc)) = (self.audio.as_ref(), self.encoder.as_mut()) {
            while let Ok((t, b)) = a.rx.try_recv() {
                let _ = enc.send_audio_buffer(&b, t);
            }
        }
        if self.cfg.compat && self.have_last {
            if let (Some(start), Some(enc)) = (self.start, self.encoder.as_mut()) {
                let fps = self.cfg.fps;
                let end = (self.cfg.pause.effective(start).as_nanos() * fps as u128 / 1_000_000_000) as u64;
                while self.next_idx <= end {
                    emit(enc, &self.last, &mut self.work, &self.cfg, self.next_idx)?;
                    self.next_idx += 1;
                }
            }
        }
        if let Some(e) = self.encoder.take() {
            e.finish()?;
        }
        Ok(())
    }
}

// ───────────────────────── shared types ─────────────────────────

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
struct Options {
    source: String, // "screen" | "region" | "window"
    monitor: usize,
    window: String,
    region_x: u32,
    region_y: u32,
    region_w: u32,
    region_h: u32,
    height: u32, // 0 = original size
    fps: u32,
    quality: String,
    codec: String,
    bitrate_kbps: u32, // 0 = automatic
    cursor: bool,
    border: bool,
    compat: bool,
    folder: String,
    audio_mic: bool,
    mic_device: String,
    audio_system: bool,
    timestamp: bool,
    caption: String,
    overlay_pos: String,
    overlay_scale: u32,
    audio_kbps: u32,
    mic_gain: u32,
    sys_gain: u32,
    limit_secs: u64,
    limit_mb: u64,
    elapsed_overlay: bool,
    name_template: String,
    date_folders: bool,
    cursor_fx: bool,
    click_fx: bool,
    follow_cursor: bool,
    show_keys: bool,
    cam_on: bool,
    cam_pos: String,
    cam_size: u32,
    mark_path: String,
    mark_pos: String,
    mark_size: u32,
    mark_opacity: u32,
    audio_flac: bool,
    min_free_mb: u64,
}

#[derive(Serialize)]
struct MonitorInfo {
    index: usize,
    name: String,
    width: u32,
    height: u32,
}

#[derive(Serialize)]
struct WindowInfo {
    title: String,
    width: u32,
    height: u32,
}

#[derive(Serialize)]
struct OutputInfo {
    width: u32,
    height: u32,
    bitrate: u32,
}

struct Active {
    control: CaptureControl<Recorder, Err>,
    path: String,
    final_path: String,
    started: Instant,
    pause: Arc<PauseState>,
}

#[derive(Default)]
struct AppState {
    active: Mutex<Option<Active>>,
    close_to_tray: AtomicBool,
}

// ───────────────────────── helpers ─────────────────────────

fn window_size(w: &Window) -> (u32, u32) {
    match w.rect() {
        Ok(r) => ((r.right - r.left).max(2) as u32, (r.bottom - r.top).max(2) as u32),
        Err(_) => (1920, 1080),
    }
}

/// Minimized / hidden windows report a bogus 160x28 rectangle far off screen.
fn window_usable(w: &Window) -> bool {
    match w.rect() {
        Ok(r) => r.left > -30000 && r.top > -30000 && (r.right - r.left) >= 120 && (r.bottom - r.top) >= 80,
        Err(_) => false,
    }
}

fn find_window(title: &str) -> Option<Window> {
    Window::enumerate()
        .unwrap_or_default()
        .into_iter()
        .find(|w| w.title().map(|t| t == title).unwrap_or(false))
}

fn monitor_size(index: usize) -> (u32, u32) {
    Monitor::enumerate()
        .ok()
        .and_then(|l| l.into_iter().nth(index))
        .map(|m| (m.width().unwrap_or(1920), m.height().unwrap_or(1080)))
        .unwrap_or((1920, 1080))
}

fn source_size(o: &Options) -> (u32, u32) {
    match o.source.as_str() {
        "window" => find_window(&o.window)
            .filter(|w| window_usable(w))
            .map(|w| window_size(&w))
            .unwrap_or((1920, 1080)),
        "region" => (o.region_w.max(2), o.region_h.max(2)),
        _ => monitor_size(o.monitor),
    }
}

fn build_config(o: &Options, pause: Arc<PauseState>) -> Config {
    let (sw, sh) = source_size(o);
    let (w, h) = if o.height == 0 {
        ((sw & !1).max(2), (sh & !1).max(2))
    } else {
        (
            (((o.height as f64 * sw as f64 / sh as f64).round() as u32) & !1).max(2),
            (o.height & !1).max(2),
        )
    };
    let fps = o.fps.clamp(1, 240);
    let bitrate = match o.bitrate_kbps {
        k if k > 0 => k.clamp(100, 200_000) * 1000,
        _ => {
            let q = match o.quality.as_str() {
                "low" => 0.5,
                "high" => 1.8,
                _ => 1.0,
            };
            let codec = if o.codec == "hevc" { 0.65 } else { 1.0 };
            ((w as f64 * h as f64 * fps as f64 * 0.09 * q * codec) as u64).clamp(150_000, 120_000_000) as u32
        }
    };
    let crop = if o.source == "region" {
        Some((o.region_x, o.region_y, o.region_w.max(2), o.region_h.max(2)))
    } else {
        None
    };
    let now = chrono::Local::now();
    let mode = match o.source.as_str() {
        "window" => "window",
        "region" => "region",
        _ => "screen",
    };
    let tpl = if o.name_template.trim().is_empty() { "SimpleCam_{date}_{time}" } else { o.name_template.trim() };
    let name: String = tpl
        .replace("{date}", &now.format("%Y-%m-%d").to_string())
        .replace("{time}", &now.format("%H-%M-%S").to_string())
        .replace("{mode}", mode)
        .replace("{res}", &format!("{}x{}", w, h))
        .replace("{fps}", &fps.to_string())
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let mut dir = o.folder.trim_end_matches('\\').to_string();
    if o.date_folders {
        dir = format!("{}\\{}", dir, now.format("%Y-%m-%d"));
    }
    let final_path = format!("{}\\{}.mp4", dir, name);
    let temp_path = format!("{}\\{}.recording.mp4", dir, name);
    let mic = if o.audio_mic { Some(o.mic_device.clone()) } else { None };
    let mut cfg = Config {
        path: temp_path,
        final_path,
        width: w,
        height: h,
        fps,
        bitrate,
        hevc: o.codec == "hevc",
        cursor: o.cursor,
        border: o.border,
        compat: o.compat,
        crop,
        mic,
        sys_audio: o.audio_system,
        timestamp: o.timestamp,
        caption: o.caption.clone(),
        overlay_pos: o.overlay_pos.clone(),
        overlay_scale: o.overlay_scale.max(1),
        audio_kbps: if [96, 128, 160, 192].contains(&o.audio_kbps) { o.audio_kbps } else { 160 },
        mic_gain: o.mic_gain.min(300),
        sys_gain: o.sys_gain.min(300),
        elapsed_overlay: o.elapsed_overlay,
        cursor_fx: o.cursor_fx,
        click_fx: o.click_fx,
        follow: o.follow_cursor,
        show_keys: o.show_keys,
        fx_ok: o.source != "window",
        origin: (0, 0),
        cam_on: o.cam_on,
        cam_pos: o.cam_pos.clone(),
        cam_size: o.cam_size,
        mark_pos: o.mark_pos.clone(),
        mark_size: o.mark_size,
        mark_opacity: o.mark_opacity,
        mark: None,
        audio_flac: o.audio_flac,
        pause,
    };
    // region, audio and overlays all need the Smooth (CPU) pipeline
    if cfg.crop.is_some() || cfg.has_audio() || cfg.overlay_on() {
        cfg.compat = true;
    }
    cfg
}

fn stop_active(app: &AppHandle) -> Option<String> {
    let state = app.state::<AppState>();
    let active = state.active.lock().ok()?.take();
    AUDIO_LEVEL.store(0, Ordering::Relaxed);
    active.map(|a| {
        let _ = a.control.stop();
        let out = if std::fs::rename(&a.path, &a.final_path).is_ok() { a.final_path } else { a.path };
        log(&format!("stop {out}"));
        out
    })
}

fn apply_hotkeys(app: &AppHandle, keys: [(&str, &'static str); 6]) -> Result<(), String> {
    let gs = app.global_shortcut();
    gs.unregister_all().map_err(|e| e.to_string())?;
    let mut errors: Vec<String> = Vec::new();
    for (key, event) in keys {
        if key.trim().is_empty() {
            continue;
        }
        let r = gs.on_shortcut(key, move |app, _s, ev| {
            if ev.state() == ShortcutState::Pressed {
                let _ = app.emit(event, ());
            }
        });
        if let Err(e) = r {
            errors.push(format!("{key}: {e}"));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

/// Portable data folder: next to the exe if writable, otherwise %APPDATA%\SimpleCam.
fn data_dir() -> std::path::PathBuf {
    if let Some(d) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
        let dir = d.join("SimpleCam_data");
        if std::fs::create_dir_all(&dir).is_ok() {
            let probe = dir.join(".write_test");
            if std::fs::write(&probe, b"1").is_ok() {
                let _ = std::fs::remove_file(&probe);
                return dir;
            }
        }
    }
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    let dir = std::path::PathBuf::from(base).join("SimpleCam");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn spawn_limit_watcher(app: AppHandle, path: String, limit_secs: u64, limit_mb: u64, min_free_mb: u64) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(500));
        let hit = {
            let state = app.state::<AppState>();
            let guard = match state.active.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            match guard.as_ref() {
                Some(a) if a.path == path => {
                    let secs = a.pause.effective(a.started).as_secs();
                    let size = std::fs::metadata(&a.path).map(|m| m.len()).unwrap_or(0);
                    let low_disk = min_free_mb > 0
                        && disk_free_bytes(
                            std::path::Path::new(&a.path).parent().and_then(|p| p.to_str()).unwrap_or("C:\\"),
                        ) < min_free_mb * 1_048_576;
                    (limit_secs > 0 && secs >= limit_secs) || (limit_mb > 0 && size >= limit_mb * 1_048_576) || low_disk
                }
                _ => return,
            }
        };
        if hit {
            if let Some(p) = stop_active(&app) {
                let _ = app.emit("auto-stopped", p);
            }
            return;
        }
    });
}

// ───────────────────────── commands ─────────────────────────

#[tauri::command]
fn list_monitors() -> Vec<MonitorInfo> {
    Monitor::enumerate()
        .unwrap_or_default()
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let (w, h) = (m.width().unwrap_or(0), m.height().unwrap_or(0));
            MonitorInfo { index: i, name: format!("Display {} ({}x{})", i + 1, w, h), width: w, height: h }
        })
        .collect()
}

#[tauri::command]
fn list_windows() -> Vec<WindowInfo> {
    let mut v: Vec<WindowInfo> = Window::enumerate()
        .unwrap_or_default()
        .iter()
        .filter(|w| w.is_valid() && window_usable(w))
        .filter_map(|w| {
            let title = w.title().ok()?;
            if title.trim().is_empty() {
                return None;
            }
            let (width, height) = window_size(w);
            Some(WindowInfo { title, width, height })
        })
        .collect();
    v.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    v.dedup_by(|a, b| a.title == b.title);
    v
}

#[tauri::command]
fn list_audio_inputs() -> Vec<String> {
    cpal::default_host()
        .input_devices()
        .map(|d| d.filter_map(|x| x.name().ok()).collect())
        .unwrap_or_default()
}

#[tauri::command]
fn default_folder() -> String {
    std::env::var("USERPROFILE")
        .map(|p| format!("{p}\\Videos\\SimpleCam"))
        .unwrap_or_else(|_| "SimpleCam".into())
}

#[tauri::command]
fn compute_output(opts: Options) -> OutputInfo {
    let c = build_config(&opts, Arc::new(PauseState::default()));
    OutputInfo { width: c.width, height: c.height, bitrate: c.bitrate }
}

#[tauri::command]
fn set_hotkeys(
    app: AppHandle,
    monitor: String,
    window: String,
    region: String,
    pause: String,
    shot: String,
    mute: String,
) -> Result<(), String> {
    apply_hotkeys(
        &app,
        [
            (monitor.as_str(), "hotkey-monitor"),
            (window.as_str(), "hotkey-window"),
            (region.as_str(), "hotkey-region"),
            (pause.as_str(), "hotkey-pause"),
            (shot.as_str(), "hotkey-shot"),
            (mute.as_str(), "hotkey-mute"),
        ],
    )
}

#[tauri::command]
fn foreground_window_title() -> Option<String> {
    Window::foreground().ok().and_then(|w| w.title().ok())
}

#[tauri::command]
fn load_settings() -> String {
    std::fs::read_to_string(data_dir().join("settings.json")).unwrap_or_default()
}

#[tauri::command]
fn save_settings(json: String) {
    let _ = std::fs::write(data_dir().join("settings.json"), json);
}

// ───────────────────────── v2.1 helpers ─────────────────────────

fn load_mark(o: &Options) -> Option<Arc<Mark>> {
    if o.mark_path.trim().is_empty() {
        return None;
    }
    let file = std::fs::File::open(&o.mark_path).ok()?;
    let mut dec = png::Decoder::new(std::io::BufReader::new(file));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let data = &buf[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => data.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        _ => return None,
    };
    Some(Arc::new(Mark { w: info.width, h: info.height, rgba }))
}

#[tauri::command]
fn webcam_frame(request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let tauri::ipc::InvokeBody::Raw(data) = request.body() else {
        return Err("expected raw bytes".into());
    };
    let hdr = |k: &str| {
        request
            .headers()
            .get(k)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0)
    };
    let (w, h) = (hdr("w"), hdr("h"));
    if w == 0 || h == 0 || data.len() != (w * h * 4) as usize {
        return Err("bad webcam frame".into());
    }
    if let Ok(mut g) = CAM.lock() {
        *g = Some((w, h, data.clone()));
    }
    Ok(())
}

#[tauri::command]
fn webcam_clear() {
    if let Ok(mut g) = CAM.lock() {
        *g = None;
    }
}

#[tauri::command]
fn disk_free(folder: String) -> u64 {
    let mut p = std::path::PathBuf::from(&folder);
    while !p.exists() && p.pop() {}
    disk_free_bytes(p.to_str().unwrap_or("C:\\"))
}

#[tauri::command]
fn set_autostart(on: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let key = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = std::process::Command::new("reg");
    if on {
        cmd.args(["add", key, "/v", "SimpleCam", "/t", "REG_SZ", "/d", &format!("\"{}\" --minimized", exe.display()), "/f"]);
    } else {
        cmd.args(["delete", key, "/v", "SimpleCam", "/f"]);
    }
    let ok = cmd.creation_flags(0x0800_0000).status().map(|s| s.success()).unwrap_or(false);
    if ok || !on { Ok(()) } else { Err("Could not update the Windows startup entry".into()) }
}

// ───────────────────────── v2 helpers ─────────────────────────

fn log(msg: &str) {
    use std::io::Write;
    let path = data_dir().join("simplecam.log");
    if std::fs::metadata(&path).map(|m| m.len() > 1_000_000).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "[{}] {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), msg);
    }
}

#[tauri::command]
fn log_event(msg: String) {
    log(&msg);
}

#[tauri::command]
fn open_log() {
    let p = data_dir().join("simplecam.log");
    let mut cmd = std::process::Command::new("explorer");
    if p.exists() {
        cmd.arg(format!("/select,{}", p.display()));
    } else {
        cmd.arg(data_dir());
    }
    let _ = cmd.spawn();
}

#[tauri::command]
fn open_url(url: String) {
    if url.starts_with("https://") || url.starts_with("http://") {
        let _ = std::process::Command::new("explorer").arg(url).spawn();
    }
}

#[tauri::command]
fn get_cli_args() -> Vec<String> {
    std::env::args().skip(1).collect()
}

#[tauri::command]
fn set_close_to_tray(state: State<'_, AppState>, on: bool) {
    state.close_to_tray.store(on, Ordering::SeqCst);
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    stop_active(&app);
    app.exit(0);
}

#[tauri::command]
fn set_mute(state: State<'_, AppState>, mic: bool, sys: bool) {
    if let Ok(g) = state.active.lock() {
        if let Some(a) = g.as_ref() {
            a.pause.mic_muted.store(mic, Ordering::Relaxed);
            a.pause.sys_muted.store(sys, Ordering::Relaxed);
        }
    }
}

#[tauri::command]
fn audio_level() -> f32 {
    AUDIO_LEVEL.load(Ordering::Relaxed) as f32 / 1000.0
}

// ----- library -----

#[derive(Serialize)]
struct FileInfo {
    name: String,
    path: String,
    size: u64,
    modified: u64,
    kind: String,
}

fn collect_files(dir: &std::path::Path, depth: u32, out: &mut Vec<FileInfo>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if depth < 3 {
                collect_files(&p, depth + 1, out);
            }
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        let lower = name.to_lowercase();
        let kind = if lower.ends_with(".recording.mp4") {
            continue;
        } else if lower.ends_with(".mp4") {
            "video"
        } else if lower.ends_with(".png") && lower.starts_with("simplecam") {
            "image"
        } else {
            continue;
        };
        let Ok(md) = e.metadata() else { continue };
        let modified = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        out.push(FileInfo {
            name,
            path: p.to_string_lossy().to_string(),
            size: md.len(),
            modified,
            kind: kind.into(),
        });
    }
}

#[tauri::command]
fn list_recordings(folder: String) -> Vec<FileInfo> {
    let mut v = Vec::new();
    collect_files(std::path::Path::new(&folder), 0, &mut v);
    v.sort_by(|a, b| b.modified.cmp(&a.modified));
    v.truncate(500);
    v
}

fn is_ours(folder: &str, path: &str) -> bool {
    let f = folder.to_lowercase().replace('/', "\\");
    let p = path.to_lowercase().replace('/', "\\");
    p.starts_with(&f) && (p.ends_with(".mp4") || p.ends_with(".png"))
}

#[tauri::command]
fn delete_file(folder: String, path: String) -> Result<(), String> {
    if !is_ours(&folder, &path) {
        return Err("Not a SimpleCam file".into());
    }
    std::fs::remove_file(&path).map_err(|e| e.to_string())
}

#[tauri::command]
fn rename_file(folder: String, path: String, new_name: String) -> Result<String, String> {
    if !is_ours(&folder, &path) {
        return Err("Not a SimpleCam file".into());
    }
    let p = std::path::Path::new(&path);
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("mp4");
    let clean: String = new_name.trim().chars().filter(|c| !"\\/:*?\"<>|".contains(*c)).collect();
    if clean.is_empty() {
        return Err("Name is empty".into());
    }
    let dest = p.with_file_name(format!("{clean}.{ext}"));
    std::fs::rename(p, &dest).map_err(|e| e.to_string())?;
    Ok(dest.to_string_lossy().to_string())
}

// ----- screenshot -----

#[derive(Clone)]
struct ShotConfig {
    path: String,
    crop: Option<(u32, u32, u32, u32)>,
}

struct Shot {
    cfg: ShotConfig,
    done: bool,
}

impl GraphicsCaptureApiHandler for Shot {
    type Flags = ShotConfig;
    type Error = Err;

    fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
        Ok(Self { cfg: ctx.flags, done: false })
    }

    fn on_frame_arrived(&mut self, frame: &mut Frame, ctl: InternalCaptureControl) -> Result<(), Self::Error> {
        if self.done {
            return Ok(());
        }
        self.done = true;
        let mut fb = frame.buffer()?;
        let (fw, fh, pitch) = (fb.width() as usize, fb.height() as usize, fb.row_pitch() as usize);
        let (cx, cy, cw, ch) = match self.cfg.crop {
            Some((x, y, w, h)) => {
                let x = (x as usize).min(fw.saturating_sub(2));
                let y = (y as usize).min(fh.saturating_sub(2));
                (x, y, (w as usize).min(fw - x).max(2), (h as usize).min(fh - y).max(2))
            }
            None => (0, 0, fw, fh),
        };
        let src = fb.as_raw_buffer();
        let mut rgba: Vec<u8> = Vec::with_capacity(cw * ch * 4);
        for y in 0..ch {
            let start = (cy + y) * pitch + cx * 4;
            for px in src[start..start + cw * 4].chunks_exact(4) {
                rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
            }
        }
        let file = std::fs::File::create(&self.cfg.path)?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), cw as u32, ch as u32);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header()?;
        writer.write_image_data(&rgba)?;
        writer.finish()?;
        ctl.stop();
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

#[tauri::command]
async fn take_screenshot(app: AppHandle, opts: Options) -> Result<String, String> {
    let dir = format!("{}\\Screenshots", opts.folder.trim_end_matches('\\'));
    std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create folder: {e}"))?;
    let path = format!(
        "{}\\SimpleCam_shot_{}.png",
        dir,
        chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")
    );
    let crop = if opts.source == "region" {
        Some((opts.region_x, opts.region_y, opts.region_w.max(2), opts.region_h.max(2)))
    } else {
        None
    };
    let cfg = ShotConfig { path: path.clone(), crop };
    let cursor = if opts.cursor { CursorCaptureSettings::WithCursor } else { CursorCaptureSettings::WithoutCursor };
    let border = DrawBorderSettings::WithoutBorder;

    macro_rules! launch_shot {
        ($item:expr) => {
            Shot::start_free_threaded(Settings::new(
                $item,
                cursor,
                border,
                SecondaryWindowSettings::Default,
                MinimumUpdateIntervalSettings::Default,
                DirtyRegionSettings::Default,
                ColorFormat::Bgra8,
                cfg.clone(),
            ))
        };
    }

    let result = if opts.source == "window" {
        let w = find_window(&opts.window).ok_or("Window not found. Refresh the list.")?;
        if !window_usable(&w) {
            return Err("That window is minimized or too small. Restore it, then press refresh.".into());
        }
        launch_shot!(w)
    } else {
        let m = Monitor::enumerate()
            .ok()
            .and_then(|l| l.into_iter().nth(opts.monitor))
            .or_else(|| Monitor::primary().ok())
            .ok_or("No display found")?;
        launch_shot!(m)
    };
    let control = result.map_err(|e| format!("Screenshot failed: {e}"))?;
    let shot_path = path.clone();
    std::thread::spawn(move || {
        for _ in 0..60 {
            std::thread::sleep(Duration::from_millis(100));
            if std::path::Path::new(&shot_path).exists() {
                std::thread::sleep(Duration::from_millis(300));
                let _ = control.stop();
                log(&format!("screenshot {shot_path}"));
                let _ = app.emit("screenshot-saved", shot_path.clone());
                return;
            }
        }
        let _ = control.stop();
    });
    Ok(path)
}

#[tauri::command]
async fn start_recording(app: AppHandle, opts: Options, state: State<'_, AppState>) -> Result<String, String> {
    if state.active.lock().map_err(|e| e.to_string())?.is_some() {
        return Err("Already recording".into());
    }
    let pause = Arc::new(PauseState::default());
    let mut cfg = build_config(&opts, pause.clone());
    if opts.source != "window" {
        if let Ok(mons) = app.available_monitors() {
            if let Some(m) = mons.get(opts.monitor).or_else(|| mons.first()) {
                cfg.origin = (m.position().x, m.position().y);
            }
        }
    }
    cfg.mark = load_mark(&opts);
    if let Some(parent) = std::path::Path::new(&cfg.path).parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Cannot create folder: {e}"))?;
    }
    let cursor = if cfg.cursor { CursorCaptureSettings::WithCursor } else { CursorCaptureSettings::WithoutCursor };
    let border = if cfg.border { DrawBorderSettings::WithBorder } else { DrawBorderSettings::WithoutBorder };

    macro_rules! launch {
        ($item:expr) => {
            Recorder::start_free_threaded(Settings::new(
                $item,
                cursor,
                border,
                SecondaryWindowSettings::Default,
                MinimumUpdateIntervalSettings::Default,
                DirtyRegionSettings::Default,
                ColorFormat::Bgra8,
                cfg.clone(),
            ))
        };
    }

    let result = if opts.source == "window" {
        let w = find_window(&opts.window).ok_or("Window not found. Refresh the list.")?;
        if !window_usable(&w) {
            return Err("That window is minimized or too small. Restore it, then press refresh.".into());
        }
        launch!(w)
    } else {
        let m = Monitor::enumerate()
            .ok()
            .and_then(|l| l.into_iter().nth(opts.monitor))
            .or_else(|| Monitor::primary().ok())
            .ok_or("No display found")?;
        launch!(m)
    };

    let control = result.map_err(|e| format!("Failed to start: {e}"))?;
    *state.active.lock().map_err(|e| e.to_string())? =
        Some(Active {
            control,
            path: cfg.path.clone(),
            final_path: cfg.final_path.clone(),
            started: Instant::now(),
            pause,
        });
    log(&format!("start {} {}x{} @ {} fps", cfg.final_path, cfg.width, cfg.height, cfg.fps));
    if opts.limit_secs > 0 || opts.limit_mb > 0 || opts.min_free_mb > 0 {
        spawn_limit_watcher(app, cfg.path.clone(), opts.limit_secs, opts.limit_mb, opts.min_free_mb);
    }
    Ok(cfg.final_path.clone())
}

#[tauri::command]
async fn stop_recording(app: AppHandle) -> Result<String, String> {
    stop_active(&app).ok_or_else(|| "Not recording".to_string())
}

#[tauri::command]
fn pause_recording(state: State<'_, AppState>) -> Result<(), String> {
    let g = state.active.lock().map_err(|e| e.to_string())?;
    g.as_ref().map(|a| a.pause.pause()).ok_or_else(|| "Not recording".to_string())
}

#[tauri::command]
fn resume_recording(state: State<'_, AppState>) -> Result<(), String> {
    let g = state.active.lock().map_err(|e| e.to_string())?;
    g.as_ref().map(|a| a.pause.resume()).ok_or_else(|| "Not recording".to_string())
}

#[derive(Serialize)]
struct Status {
    recording: bool,
    paused: bool,
    elapsed: u64,
    size: u64,
}

#[tauri::command]
fn recording_status(state: State<'_, AppState>) -> Status {
    match state.active.lock().ok().as_deref() {
        Some(Some(a)) => Status {
            recording: true,
            paused: a.pause.is_paused(),
            elapsed: a.pause.effective(a.started).as_secs(),
            size: std::fs::metadata(&a.path).map(|m| m.len()).unwrap_or(0),
        },
        _ => Status { recording: false, paused: false, elapsed: 0, size: 0 },
    }
}

#[tauri::command]
fn open_path(path: String) {
    let p = std::path::Path::new(&path);
    let mut cmd = std::process::Command::new("explorer");
    if p.is_file() {
        cmd.arg(format!("/select,{path}"));
    } else {
        cmd.arg(path);
    }
    let _ = cmd.spawn();
}

#[tauri::command]
fn play_file(path: String) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", &path])
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn();
}

/// Opens a transparent full-display overlay so the user can drag a capture region.
#[tauri::command]
async fn pick_region(app: AppHandle, monitor: usize) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("region") {
        let _ = w.close();
    }
    let mons = app.available_monitors().map_err(|e| e.to_string())?;
    let m = mons.get(monitor).or_else(|| mons.first()).ok_or("No display found")?;
    let (pos, size) = (*m.position(), *m.size());
    let win = tauri::WebviewWindowBuilder::new(&app, "region", tauri::WebviewUrl::App("region.html".into()))
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .shadow(false)
        .visible(false)
        .build()
        .map_err(|e| e.to_string())?;
    let _ = win.set_position(tauri::Position::Physical(pos));
    let _ = win.set_size(tauri::Size::Physical(size));
    let _ = win.show();
    let _ = win.set_focus();
    Ok(())
}

#[tauri::command]
fn region_done(app: AppHandle, x: i32, y: i32, w: u32, h: u32, cancelled: bool) {
    if let Some(win) = app.get_webview_window("region") {
        let _ = win.close();
    }
    if !cancelled {
        let _ = app.emit("region-selected", serde_json::json!({ "x": x, "y": y, "w": w, "h": h }));
    }
    show_main(&app);
}

// ───────────────────────── app ─────────────────────────

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn main() {
    // keep the WebView2 profile next to the exe so the app is truly portable
    std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", data_dir().join("webview"));
    std::panic::set_hook(Box::new(|info| log(&format!("PANIC: {info}"))));
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(AppState::default())
        .invoke_handler(tauri::generate_handler![
            list_monitors,
            list_windows,
            list_audio_inputs,
            default_folder,
            compute_output,
            set_hotkeys,
            foreground_window_title,
            load_settings,
            save_settings,
            set_mute,
            audio_level,
            list_recordings,
            delete_file,
            rename_file,
            get_cli_args,
            open_url,
            log_event,
            open_log,
            set_close_to_tray,
            quit_app,
            take_screenshot,
            webcam_frame,
            webcam_clear,
            disk_free,
            set_autostart,
            start_recording,
            stop_recording,
            pause_recording,
            resume_recording,
            recording_status,
            open_path,
            play_file,
            pick_region,
            region_done
        ])
        .setup(|app| {
            let _ = apply_hotkeys(
                app.handle(),
                [
                    ("Ctrl+F9", "hotkey-monitor"),
                    ("Ctrl+Alt+F9", "hotkey-window"),
                    ("Ctrl+Shift+F9", "hotkey-region"),
                    ("Ctrl+F10", "hotkey-pause"),
                    ("Ctrl+F8", "hotkey-shot"),
                    ("Ctrl+F7", "hotkey-mute"),
                ],
            );

            let show = MenuItem::with_id(app, "show", "Show SimpleCam", true, None::<&str>)?;
            let rec = MenuItem::with_id(app, "rec", "Record monitor", true, None::<&str>)?;
            let stop = MenuItem::with_id(app, "stop", "Stop recording", true, None::<&str>)?;
            let shot = MenuItem::with_id(app, "shot", "Screenshot", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &rec, &stop, &shot, &quit])?;
            let mut tray = TrayIconBuilder::new()
                .tooltip("SimpleCam")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show_main(app),
                    "rec" | "stop" | "shot" => {
                        let _ = app.emit("tray-action", event.id.as_ref().to_string());
                    }
                    "quit" => {
                        stop_active(app);
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main(tray.app_handle());
                    }
                });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    let app = window.app_handle();
                    let state = app.state::<AppState>();
                    let recording = state.active.lock().map(|g| g.is_some()).unwrap_or(false);
                    if recording {
                        api.prevent_close();
                        let _ = app.emit("close-requested", ());
                    } else if state.close_to_tray.load(Ordering::SeqCst) {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running SimpleCam");
}
