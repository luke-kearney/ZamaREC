# Native UI spike

An experiment, not part of ZamaREC: a native window (Rust, egui) that plays a session through libmpv
instead of a browser. It reads the daemon's HTTP API and changes nothing in the daemon.

What it does: lists the sessions, plays one (GPU decoding), a timeline with the markers, click or drag
to seek, Space or the button to pause, and a "Stems" switch that mixes the separate audio tracks with
a volume slider each.

```sh
sudo pacman -S --needed mpv rust   # libmpv comes with mpv
cargo run --release
```

- `ZAMAREC_URL`: the daemon, default `http://127.0.0.1:3556`
- `ZAMAREC_SPIKE_MUTE=1`: no sound
- `ZAMAREC_SPIKE_TEST=<folder>`: opens the newest session, seeks, switches the stems on, writes
  `frame.ppm` (what mpv drew) and `report.txt` there, and quits after 10 seconds
