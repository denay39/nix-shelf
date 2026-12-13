# NixShelf

A clean, minimalist desktop App Store for **NixOS + Flathub**, built with **Tauri v2 (Rust)** and zero-dependency HTML/CSS/JS.

> **Why does this exist?**
> Created by a Windows user LARPing on NixOS who doesn't want to fight Nix syntax, dig through `search.nixos.org`, or manually edit `.nix` files every time they just want to install an app or set up gaming tools.
> NixShelf keeps NixOS **100% declarative** under the hood — it cleanly writes your chosen packages (and any required system services) into a dedicated `store-packages.nix` module and applies them via `nh os switch` with native polkit authentication.

![NixShelf Preview](docs/preview.png)

---

## Features

- **Unified Nixpkgs + Flathub Discovery**
  - Browse curated categories inspired by Chris Titus WinUtil (`Gaming`, `Multimedia`, `Graphics & 3D`, `Browsers & Chat`, `Utilities`, `Development`, `Productivity`).
  - Switch between **Grid** and **List** layouts, filter by **All / Nixpkgs / Flathub**, and search both repositories simultaneously (`/` shortcut).
  - **Try once (`nix run`)** on any Nixpkgs package without installing it to your system.

- **Useful Packs (Checklist Batch Installer)**
  - **Gaming Pack** — Steam, Heroic, ProtonPlus, PortProton (Flathub), Lutris, Bottles, GOverlay, MangoHud, GameMode, Protontricks, Winetricks, Wine WoW64, plus an expandable `+ Advanced` section (Prism Launcher, Sober/Roblox, Gamescope, vkBasalt, r2modman, umu-launcher, Vulkan Tools).
  - **Fortnite + Anticheat** — Live EAC Linux v2 readiness checker (`cachyos-eac` kernel, Kernel Lockdown & IOMMU, TPM 2.0, Secure Boot), collapsible Guided Setup, and a 1-click **Proton-CachyOS** installer/updater directly into Heroic (`~/.config/heroic/tools/proton/`).
  - **Recording & Content Pack** — GPU Screen Recorder (NVENC), OBS Studio, LosslessCut, HandBrake, FFmpeg, Kdenlive, EasyEffects, Audacity, Blender, GIMP, Krita, Inkscape, Upscayl.
  - **Peripherals & Hardware Pack** — Solaar, Piper, Wootility, OpenRGB, Input Remapper, Mission Center, btop, nvtop, CPU-X, QDirStat, GParted, plus `+ Advanced` (LACT, CoolerControl).
  - Installs all selected Nix packages in **one single `nh os switch`** (one password prompt, one generation) and selected Flatpaks right after.

- **Automatic NixOS System Module Wiring**
  - Packages that need daemons, udev rules, or capabilities on NixOS automatically enable their required NixOS option inside `store-packages.nix` when installed — and clean it up automatically when removed:
    - `gpu-screen-recorder-gtk` → `programs.gpu-screen-recorder.enable = true;`
    - `piper` → `services.ratbagd.enable = true;`
    - `solaar` → `hardware.logitech.wireless.enable = true;`
    - `openrgb-with-all-plugins` → `services.hardware.openrgb.enable = true;`
    - `input-remapper` → `services.input-remapper.enable = true;`
    - `lact` → `services.lact.enable = true;`
    - `coolercontrol.coolercontrol-gui` → `programs.coolercontrol.enable = true;`

- **System & Maintenance Dashboard**
  - Hostname, active NixOS generation, kernel, disk usage, pinned Nixpkgs revision, git status, and clickable **Anticheat (EAC)** readiness card.
  - 1-click actions for `nh os switch`, `nh os boot`, Flatpak updates, generation cleanup, and live console output drawer.

---

## Requirements

- **NixOS** (flakes recommended; classic `/etc/nixos` also supported)
- [`nh`](https://github.com/nix-community/nh) installed in `PATH` (used for building and switching via `pkexec`)
- `flatpak` with the user `flathub` remote enabled (optional, for Flathub apps):
  ```bash
  flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
  ```

---

## Setup (`store-packages.nix`)

NixShelf manages its installed Nix packages in a standalone module file so it never touches your hand-written config files.

1. Create an empty `store-packages.nix` (or let NixShelf create it on first install):
   ```nix
   { pkgs, ... }:

   {
     environment.systemPackages = with pkgs; [
     ];
   }
   ```
2. Import it in your NixOS configuration (e.g., `configuration.nix` or `hosts/<hostname>/default.nix`):
   ```nix
   imports = [
     ./store-packages.nix
   ];
   ```
   *(If you use Git + Flakes, remember to track the file with `git add -N store-packages.nix` so Nix sees it.)*

### Auto-Detection & Environment Overrides

By default, NixShelf automatically looks for your NixOS config in `/etc/nixos` and checks these locations for `store-packages.nix`:
1. `$NIXSHELF_STORE_FILE` (if set)
2. `<nixcfg>/hosts/<hostname>/modules/system/store-packages.nix`
3. `<nixcfg>/modules/store-packages.nix`
4. `<nixcfg>/store-packages.nix`

You can override paths with environment variables:
```bash
export NIXSHELF_NIXCFG="/path/to/your/nixos-config"
export NIXSHELF_STORE_FILE="/path/to/your/store-packages.nix"
```

---

## Build & Run

Using the included Nix devShell (no Node.js or npm required):

```bash
git clone https://github.com/denay39/nix-shelf.git
cd nix-shelf
nix develop --command cargo build --release --manifest-path src-tauri/Cargo.toml
WEBKIT_DISABLE_DMABUF_RENDERER=1 nix develop --command ./src-tauri/target/release/nix-shelf
```

*(Note: `WEBKIT_DISABLE_DMABUF_RENDERER=1` avoids WebKitGTK DMA-BUF rendering glitches on some Wayland / hybrid GPU setups.)*

---

## Ideas & Contributions Welcome!

This project is actively evolving — if you have ideas for better packs, NixOS module auto-wiring, flake packaging, or UX improvements, feel free to open an **Issue** or **Pull Request**!

## License

[MIT](LICENSE)
