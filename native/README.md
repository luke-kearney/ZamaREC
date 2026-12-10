# ZamaREC native window

A second interface for ZamaREC that does not need a browser: a Rust program (egui) that plays footage
through libmpv. The web UI is the main interface and has everything; this one is experimental and
covers browsing and watching. It reads the daemon's HTTP API and needs nothing changed in the daemon.

```sh
sudo pacman -S --needed mpv rust    # libmpv comes with mpv
cargo run --release
```

## What it does

- **Sessions and clips**, each in its own list with a search box and a game filter. Clips show a
  thumbnail, length, size and marker count; sessions show what is still playable.
- **Player**: GPU decoding through mpv, a timeline with the markers in the web UI's colours, a hover
  time, click or drag to seek (keyframes while dragging, the exact frame on release).
- **Stems**: mixes the separate audio tracks with a volume slider each, instead of the recorder's mix.
- **Star** a clip (the one thing it changes; a starred clip no longer expires, as in the web UI).
- The recording state in the header, asked every 5 seconds while the window is in use.

Keys: Space play/pause, Left/Right 5 seconds, `,` and `.` one frame back and forward.

## What it does not do yet

Cutting and exporting clips, sharing, deleting, screenshots, the games page, settings, stats and the
log, the light theme. Use the web UI for those.

## Notes

- Clip thumbnails are made by the daemon with ffmpeg on the CPU. The window asks for them one at a
  time, only for rows on screen, and not at all while a recording is running.
- `ZAMAREC_URL`: the daemon, default `http://127.0.0.1:3556`.
- `ZAMAREC_NATIVE_MUTE=1`: no sound.
- `ZAMAREC_NATIVE_TEST=<folder>`: plays a clip and a session by script, writes `clips.png` and
  `session.png` (pictures of the window) and `report.txt` there, and quits after 14 seconds.
- The fonts in `assets/fonts` (Inter, IBM Plex Mono, Zilla Slab) are under the SIL Open Font License;
  the licence texts are next to them.
