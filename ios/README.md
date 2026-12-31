# OpenFayth for iOS (iOS 27, ARM64, Apple Metal, no JIT)

Native Apple Metal port of **OpenFayth** (*Final Fantasy X* PS2 static recompilation) for iPhone and iPad on ARM64 without JIT.

**You must supply your own European (PAL) Final Fantasy X disc image** (`SCES_504.90` to `SCES_504.94`). This repository contains no game code or assets.

## Architecture

- **Graphics**: `wgpu` 24 Apple Metal backend rendering directly into a `CAMetalLayer` obtained from `SDL_WINDOW_METAL | SDL_WINDOW_FULLSCREEN_DESKTOP | SDL_WINDOW_ALLOW_HIGHDPI` (`SDL_Metal_CreateView` / `SDL_Metal_GetLayer`).
- **Static linkage (no unsigned `dlopen`)**: Both the engine (`libmain.a`) and the locally generated game code (`libgame_code.a`, built from `game/generated/` via `cargo rustc --crate-type staticlib`) are statically linked with `libSDL2.a` into a single `arm64` binary that links only Apple system frameworks.
- **iOS 27 Scene Lifecycle**: `UIApplicationSceneManifest` + `OpenFaythSceneDelegate` in `ios/main.m` paired with `ios/sdl2-uikit-scenes.patch`. Entering background pauses the game loop, blocks Metal command submission, and pauses SDL audio; returning to foreground resumes cleanly.
- **Threading**: UIKit and SDL event polling stay on the main thread while the recompiled FFX game runs on a dedicated 32 MB stack thread reading lock-free input atomics.
- **Controls**:
  - Physical controllers (GameSir G8 Plus, MFi, DualSense, Xbox) via `SDL_GameController` + `GameController.framework` with automatic hotplug.
  - Built-in translucent multi-touch overlay (virtual left stick, PS2 face buttons, L1/L2/R1/R2, SELECT/START) that hides automatically when a physical controller is connected and can be toggled with the top `PAD` pill.
- **Storage**: Uses the app's `Documents/` folder (visible in the iOS **Files** app via `UIFileSharingEnabled` and `LSSupportsOpeningDocumentsInPlace`) for `game.iso`, `memcard0/`, `states/`, and `settings.txt`.
- **App Icon**: Optional. Place any 1024×1024 PNG at `ios/AppIcon.local.png` (or `ios/AppIcon.png`, both ignored by `.gitignore`) and `ios/build.sh` compiles it into `Assets.car` + `CFBundleIcons` via Xcode's `actool`.

## Prerequisites

- macOS with Xcode 27.3+ (`iphoneos27.3` SDK)
- Rust toolchain with `aarch64-apple-ios` target (`rustup target add aarch64-apple-ios`)
- `game/generated/` generated locally from your own PAL ISO via `tools/generate.py`
- Static SDL2 2.32.10 for iOS arm64 built with `ios/sdl2-uikit-scenes.patch` at `third_party/sdl2-ios/lib/libSDL2.a`

## Build, sign, install and copy ISO

1. Copy `ios/local.env.example` to `ios/local.env` and fill in your signing identity, provisioning profile path, bundle ID, and ISO path:
   ```bash
   cp ios/local.env.example ios/local.env
   ```
   To inspect your available Apple signing identities and connected iPhone:
   ```bash
   security find-identity -v -p codesigning
   DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer xcrun devicectl list devices
   ```

2. Build the unsigned `.app` bundle (or reuse an already built `libmain.a` with `--skip-rust`):
   ```bash
   ./ios/build.sh --build
   ```

3. Sign and install on your iPhone connected via USB-C:
   ```bash
   ./ios/build.sh --sign --install
   ```

4. Copy your PAL disc image to `Documents/game.iso` (either via `devicectl` or directly through the iOS **Files** app / Finder):
   ```bash
   ./ios/build.sh --copy-iso "/path/to/Final Fantasy X.iso"
   ```

   Or run the full pipeline in one command:
   ```bash
   ./ios/build.sh --all
   ```

## Licence and credits

Distributed under **GPL-3.0-or-later** (see [LICENSE](../LICENSE)). Original OpenFayth project by **mugigi** and contributors; third-party attributions are listed in [CREDITS.md](../CREDITS.md). The code generated from your disc is derived from a copyrighted work and must never be shared or committed.
