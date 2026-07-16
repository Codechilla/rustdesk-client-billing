# BUILD.md — building the (unmodified) RustDesk client on Linux Mint

Reproducible build steps for **this machine** (Linux Mint / Cinnamon / X11). Pins match `FORK.md`.
Phase 1 gate: an *unmodified* upstream build compiles and runs before any product code changes.

## Toolchain (already installed on this box)
| Component | Version | Location |
|---|---|---|
| Rust | 1.97.0 (stable) | `~/.cargo/bin` |
| Flutter | 3.24.5 (stable) | `~/flutter/bin` (Linux desktop enabled, engine precached) |
| flutter_rust_bridge_codegen | 1.80.1 | `~/.cargo/bin` |
| vcpkg | commit `120deac306…` | `~/vcpkg` |

```bash
export PATH="$HOME/flutter/bin:$HOME/.cargo/bin:$PATH"
export VCPKG_ROOT="$HOME/vcpkg"
# vcpkg was run in MANIFEST mode (vcpkg.json present), so libs land in the project's
# vcpkg_installed/, NOT $VCPKG_ROOT/installed. RustDesk's build.rs honors this override:
export VCPKG_INSTALLED_ROOT="/home/m/RustDesk-App/rustdesk-client-billing/vcpkg_installed"
```

## 1. System dependencies (sudo — run once)
```bash
sudo apt update && sudo apt install -y \
  g++ gcc git curl wget nasm yasm cmake ninja-build pkg-config unzip xz-utils \
  autoconf automake libtool autoconf-archive \
  clang libclang-dev llvm-dev libssl-dev libpam0g-dev \
  libgtk-3-dev libxcb-randr0-dev libxdo-dev libxfixes-dev \
  libxcb-shape0-dev libxcb-xfixes0-dev libxcb1-dev \
  libasound2-dev libpulse-dev libayatana-appindicator3-dev \
  libva-dev libvdpau-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev
```

## 2. vcpkg: bootstrap + build native libs (aom/libvpx/libyuv/opus/libjpeg-turbo)
Needs the apt deps from step 1 (cmake/nasm/clang). ~15–30 min, several GB of build intermediates.
```bash
cd "$VCPKG_ROOT" && ./bootstrap-vcpkg.sh -disableMetrics
cd /home/m/RustDesk-App/rustdesk-client-billing
"$VCPKG_ROOT/vcpkg" install --triplet x64-linux   # manifest mode reads vcpkg.json
# The `hwcodec` crate hardcodes -I $VCPKG_ROOT/installed/x64-linux/include (ignores
# VCPKG_INSTALLED_ROOT), so expose the manifest libs there via a symlink:
mkdir -p "$VCPKG_ROOT/installed"
ln -sfn /home/m/RustDesk-App/rustdesk-client-billing/vcpkg_installed/x64-linux "$VCPKG_ROOT/installed/x64-linux"
```

## 3. Flutter 3.24.5 dropdown patch (upstream applies this in CI for 3.24.5)
```bash
cd "$HOME/flutter" && git apply /home/m/RustDesk-App/rustdesk-client-billing/.github/patches/flutter_3.24.4_dropdown_menu_enableFilter.diff || echo "(already applied / re-check)"
```

## 4. Generate the flutter_rust_bridge bindings (bare-metal — build.py only does this in its docker path)
```bash
cd /home/m/RustDesk-App/rustdesk-client-billing
dart pub global activate ffigen 5.0.1
( cd flutter && flutter pub get )
flutter_rust_bridge_codegen --rust-input ./src/flutter_ffi.rs --dart-output ./flutter/lib/generated_bridge.dart
# required fixup (from build.py ffi_bindgen_function_refactor):
sed -i "s/ffi.NativeFunction<ffi.Bool Function(DartPort/ffi.NativeFunction<ffi.Uint8 Function(DartPort/g" flutter/lib/generated_bridge.dart
# → generates src/bridge_generated.rs + flutter/lib/generated_bridge.dart
# (crates.io flutter_rust_bridge_codegen 1.80.1 works; RustDesk's SoLong… fork not required.)
```

## 5. Build the client
```bash
cd /home/m/RustDesk-App/rustdesk-client-billing
python3 ./build.py --flutter --hwcodec   # cargo (rust, ~1.5 min) + flutter build linux (hwcodec: needs libva-dev + ffmpeg/mfx from vcpkg)
# artifact: flutter/build/linux/x64/release/bundle/  (run ./rustdesk from there)
```

## 5. Point the client at your existing RustDesk server
Configure the relay/ID server in the client's Network settings (or via the config file it
writes on first run) so it connects to your self-hosted `hbbs`/`hbbr`.

## Verified
- [x] Toolchain installed (Rust/Flutter/frb/vcpkg), Flutter Linux engine precached.
- [x] **Unmodified build succeeds end-to-end on this Mint box (2026-07-15).** vcpkg libs built,
      bridge generated, `python3 ./build.py --flutter --hwcodec` → `BUILD_EXIT=0`.
      Artifact `flutter/build/linux/x64/release/bundle/rustdesk` runs: `./rustdesk --version` → `1.4.9`,
      all shared libs resolve. `.deb` produced (`rustdesk-1.4.9.deb`).
- [x] **Connects to the server the developer uses (2026-07-15).** Launched on DISPLAY :0; the
      fork registered and confirmed keys with `rs-ny.rustdesk.com:21116` (`key_confirmed = true`,
      assigned an ID). NOTE: this is the **public** RustDesk server — the developer is *not*
      self-hosting `hbbs`/`hbbr` (contradicts the plan's §4.1 assumption; see architecture Qs).
- **Phase 1 complete. Do not touch product code until Phase 2 acceptance criteria are confirmed.**

### Deviations from a naive build (captured for reproducibility)
1. `libappindicator3-dev` → `libayatana-appindicator3-dev` (conflict on Mint).
2. Added `autoconf automake libtool autoconf-archive` (mfx-dispatch), `libssl-dev` (openssl-sys), `libpam0g-dev`.
3. vcpkg manifest-mode libs symlinked into `$VCPKG_ROOT/installed/x64-linux` (hwcodec hardcodes that include path).
4. Bridge codegen must be run manually on bare metal (build.py only runs it in its docker path).
