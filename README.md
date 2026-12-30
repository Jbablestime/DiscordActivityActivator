# DiscordActivityActivator

A lightweight Rust desktop GUI for Windows that mimics Discord game activity for any title in Discord's detectable games catalog; without needing the actual game installed.

## Features

- **Live Discord Catalog**: Fetches Discord's `applications/detectable` list and caches it locally in `%TEMP%\gameplayer-cache\detectable.json` for fast startup (with a **Refresh** button).
- **Fast Search**: Instant multi-term filtering across game names, aliases, and executable paths via virtual-scrolled `egui` rows.
- **Single-Binary Stub Design**: Copies itself into `%TEMP%\gameplayer-cache\staged\<app_id>\<exe_path>`, matching Discord's expected folder suffix and optional command-line `arguments`.
- **Minimal Win32 Window**: Spawns a small, non-focus-stealing Win32 window (`SW_SHOWNOACTIVATE`) with a real message loop so Discord's Windows process/window scanner detects it reliably.
- **Automatic Cleanup**: Terminates the active stub process and deletes its staged directory when you click **Stop**, switch games, or close the app.
- **Multiple Executable Variants**: Click the executable chip on any multi-binary entry to cycle between Windows executable variants.

## Requirements

- **Windows** (Win32 stub window creation and `CREATE_NO_WINDOW` / `raw_arg` target Windows)
- **Rust 1.92+** (tested on `1.93.1`; uses `edition = "2024"` and `eframe 0.35`)
- **Discord Desktop Client** with **User Settings → Activity Privacy → Share my detected activity with others** enabled

## Quick Start

```powershell
git clone https://github.com/Jbablestime/DiscordActivityActivator.git
cd DiscordActivityActivator
cargo run --release
```

1. Wait briefly on first launch while the Discord catalog downloads (subsequent launches load from cache).
2. Type a game name or `.exe` in the search box.
3. Click **Play** next to a game. Discord typically picks up the activity within ~5–15 seconds.
4. Click **Stop** or close the app when done.

## Running Tests

```powershell
# Offline unit tests (JSON parsing, launcher filtering, path traversal checks)
cargo test

# Live catalog fetch test against Discord's API
cargo test -- --ignored
```

## Troubleshooting

- **Discord doesn't show the game**:
  - Wait ~10 seconds for Discord's process scanner to poll.
  - Ensure **Share my detected activity with others** is turned on in Discord's **Activity Privacy** settings.
  - Run Discord and `gameplayer` at the same privilege level (do not run one as Administrator without the other).
  - Check **User Settings → Registered Games → Not seeing your game? Add it!** to verify Discord sees the dummy window.
- **Antivirus warning**: Staging a copied `.exe` inside `%TEMP%\gameplayer-cache\staged` can occasionally trigger heuristic scans on some AV tools.

## Disclaimer

This project is intended for experimentation and testing Discord game detection locally. Using spoofed game processes to automate or farm Discord Quests may violate Discord's Terms of Service.

## License

Licensed under the [MIT License](LICENSE).
