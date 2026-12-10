<div align="center">

<img src="ui/logo.png" width="120" alt="SimpleCam logo" />

# SimpleCam 2.0

**Simple, lightweight, portable screen recorder for Windows.**
One `.exe`. No installer. Black, minimal, with a theme switcher.

Rust + [Tauri 2](https://tauri.app) + Windows Graphics Capture

</div>

---

## Download and run

1. Open **Releases** (or the latest **Actions** run, artifact `SimpleCam-portable`).
2. Download **`SimpleCam.exe`** and double-click it. Nothing is installed.

To remove it, delete `SimpleCam.exe` and the `SimpleCam_data` folder next to it. Your recordings (`Videos\SimpleCam`) are never touched.
Windows SmartScreen may warn because the exe is not code-signed: **More info, then Run anyway**.

## Features (91)

**Capture**
1. Capture a whole monitor
2. Pick any attached display
3. Capture a single window
4. Capture the window you are using, with one shortcut
5. Drag-to-select region
6. Region by exact X / Y / W / H
7. Quick region sizes (640x360 to 1920x1080)
8. Saved, named regions
9. Show or hide the mouse cursor
10. Show or hide the recording border
11. PNG screenshots of a monitor, window or region

**Video**
12. 144p to 4K, or original size
13. 5 to 120 fps
14. H.264 / AVC
15. H.265 / HEVC
16. Low / Medium / High quality
17. Custom bitrate
18. Six built-in profiles (Tiny, Lecture, Standard, Tutorial, Gaming, Ultra 4K)
19. Your own saved profiles
20. Constant frame rate
21. Smooth scaling

**Audio**
22. System sound
23. Microphone
24. Microphone device picker
25. Separate volume for mic and system
26. Live mute for the mic
27. Live mute for system sound
28. AAC bitrate choice (96 to 192 kbit/s)
29. Live level meter

**Overlay**
30. Date and time stamp
31. Caption text
32. Recording timer
33. Four positions
34. Three sizes

**Control**
35. Pause and resume
36. Six editable global shortcuts
37. Countdown (3 / 5 / 10 s)
38. Minimize while recording
39. Keep on top
40. Tray icon with menu
41. Close button hides to tray
42. Single instance
43. Command-line recording
44. Confirmation before exiting while recording
45. Start and stop sounds

**Output**
46. Auto-stop after N seconds
47. Auto-stop at N megabytes
48. One-click time limits
49. File name templates
50. Daily subfolders
51. Safe saving (recorded to a temp file, renamed when finished)
52. Play when finished
53. Open the recordings folder

**Library**
54. Recordings and screenshots in one list
55. Play
56. Show in folder
57. Rename
58. Delete with confirmation
59. Copy path
60. Search, filter and sort
61. File count and total size

**Look and feel**
62. Black, minimal interface
63. Theme switcher with 8 dark themes (OLED Pitch Black, Monochrome Noir, Black & Gold Luxury, Void Black & Neon, Material Neutral Dark, Midnight Slate, Nord Cool Muted, Moody Earth & Jewel), plus Light and Follow system
64. Accent color (presets and custom)
65. UI size 90 to 125 percent
66. Toast notifications
67. Settings search

**Maintenance**
68. Copy and import settings
69. Reset to defaults
70. Log file, one click to open
71. Crash log
72. Copy system info
73. Update check (opens the Releases page)
74. Portable data folder
75. Settings saved automatically

**Effects and overlays**
76. Cursor highlight
77. Mouse click rings (left and right button)
78. Region follows the cursor (auto-pan)
79. Pressed-keys overlay
80. Webcam overlay
81. Webcam position, size and mirror
82. Image watermark (PNG)
83. Watermark position, size and opacity

**Audio and performance**
84. FLAC audio (experimental)
85. Multi-threaded scaling for 1440p and 4K output

**Automation and system**
86. Scheduled start (in N minutes, or at a set time)
87. Auto-split long recordings into parts
88. Free disk space display
89. Low-disk auto-stop
90. Start with Windows
91. Start minimized to the tray (`--minimized`)

## Shortcuts (editable in Settings)

| Action | Default |
| --- | --- |
| Capture monitor | `Ctrl+F9` |
| Capture window (the app you are using) | `Ctrl+Alt+F9` |
| Capture region (drag, then recording starts) | `Ctrl+Shift+F9` |
| Pause / resume | `Ctrl+F10` |
| Screenshot | `Ctrl+F8` |
| Mute / unmute mic | `Ctrl+F7` |

Press a capture shortcut again to stop.

## Command line

```
SimpleCam.exe --record monitor --seconds 30
SimpleCam.exe --record window
SimpleCam.exe --screenshot
```

File names use a template: `{date}`, `{time}`, `{mode}`, `{res}`, `{fps}`.

## Change the logo

Replace `app-icon.png` (1024x1024, rounded square) and `ui/logo.png` (transparent background), then run `npm run icons` and rebuild.

## Requirements

Windows 10 (1903+) or Windows 11, 64-bit. The WebView2 runtime is built into Windows 11; on Windows 10 install it from Microsoft if the window stays blank.

## Build

Needs [Rust](https://rustup.rs) (MSVC), [Node.js](https://nodejs.org) 18+ and the Visual Studio C++ Build Tools.

```powershell
npm install
npm run dev
npm run build      # src-tauri\target\release\simplecam.exe
```

GitHub Actions (`.github/workflows/build.yml`) builds `SimpleCam.exe` on every push. Publish a release with:

```powershell
git tag v2.0.0
git push origin v2.0.0
```

## Not included yet

- GPU video pipeline (lower CPU at 4K / 60 fps)
- Recording audio from a single application only
- AV1 video (the encoder library used here does not offer it)

## Troubleshooting

- **Black window video:** protected content (DRM) and exclusive-fullscreen games cannot be captured. Use borderless windowed mode.
- **Webcam frozen:** keep SimpleCam visible while recording (not minimized), and allow camera access when asked.
- **Pressed keys overlay:** it shows everything you type, including passwords. Leave it off when entering secrets.
- **A shortcut does nothing:** another program uses that combination. Change it in Settings.
- **Something broke:** About, then Open log file, and send the log.

## License

MIT, see [LICENSE](LICENSE).
