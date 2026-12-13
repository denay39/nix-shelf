# NixShelf

A clean, minimalist App Store for **NixOS + Flathub**, built with **Tauri v2 (Rust)** and zero-dependency HTML/CSS/JS.

![NixShelf Discover](docs/discover.jpg)

---

## Why does this exist?

Created by a **Windows user LARPing on NixOS** who didn't want to fight Nix syntax, dig through `search.nixos.org`, or manually edit `.nix` config files every single time they just wanted to install an app or set up gaming tools.

**New to NixOS? Here's what NixShelf actually does for you:**
On NixOS, you don't install apps by double-clicking an `.exe` or running `apt install`. Instead, apps are listed in a config file and applied by rebuilding the system. NixShelf gives you a normal, visual App Store while keeping your NixOS **100% declarative and clean**:
- Every Nix app you install is written cleanly to a separate `store-packages.nix` file (your hand-written config files are **never touched**).
- If an app needs a background service or hardware permission on NixOS (like Piper, Solaar, OpenRGB, or GPU Screen Recorder), NixShelf turns it on **automatically** — and removes it when you uninstall the app.
- If a rebuild ever fails, NixShelf **automatically rolls back** `store-packages.nix`.
- Flatpak (Flathub) apps are installed per-user with **no password prompt**.

---

## Screenshots & Features

### 1. Discover & Search
Browse curated categories (`Gaming`, `Multimedia`, `Graphics & 3D`, `Browsers & Chat`, `Utilities`, `Development`, `Productivity`), switch between **Grid** and **List** views, filter by **All / Nixpkgs / Flathub**, or press `/` to search both Nixpkgs and Flathub at once.

Click any Nixpkgs app to **Try once (`nix run`)** — launch and test an app immediately without installing it to your system.

### 2. Useful Packs (One-Click Checklist Installer)
Inspired by CachyOS Hello and Chris Titus WinUtil: pick a bundle, check only the apps you want, and install everything in **one single NixOS switch** (one password prompt, one generation) instead of rebuilding 6 times in a row.

![NixShelf Useful Packs](docs/useful-packs.png)

- **Gaming Pack** — Steam, Heroic, ProtonPlus, PortProton (Flathub), Lutris, Bottles, GOverlay, MangoHud, GameMode, Protontricks, Winetricks, Wine (WoW64), plus an expandable `+ Advanced` section (Prism Launcher, Sober for Roblox, Gamescope, vkBasalt, r2modman, umu-launcher, Vulkan Tools).
- **Fortnite + Anticheat** — Live EAC Linux v2 readiness check (`cachyos-eac` kernel, Kernel Lockdown & IOMMU, TPM 2.0, Secure Boot), collapsible **Guided Setup**, and a 1-click **Proton-CachyOS** installer/updater directly into Heroic (`~/.config/heroic/tools/proton/`).
- **Recording & Content Pack** — GPU Screen Recorder (ShadowPlay-style NVENC instant replay), OBS Studio, LosslessCut, HandBrake, FFmpeg, Kdenlive, EasyEffects, Audacity, Blender, GIMP, Krita, Inkscape, Upscayl.
- **Peripherals & Hardware Pack** — Solaar, Piper, Wootility, OpenRGB, Input Remapper, Mission Center (Windows 11-style Task Manager), btop, nvtop, CPU-X, QDirStat, GParted, plus `+ Advanced` (LACT, CoolerControl).

### 3. Installed Packages
View everything in one place: packages managed by NixShelf (1-click remove), user Flatpak apps (launch or remove), and read-only packages declared in your existing NixOS config files.

![NixShelf Installed](docs/installed.jpg)

### 4. System & Maintenance
Check your hostname, active NixOS generation, kernel, free disk space, pinned Nixpkgs commit, Git status, and live **Anticheat (EAC)** readiness — plus 1-click buttons for `nh os switch`, `nh os boot`, Flatpak updates, and cleaning old generations. All commands stream live output in the collapsible bottom console.

![NixShelf System](docs/system.png)

---

## Automatic NixOS Service Wiring

Some Linux apps won't work on NixOS if you only add the binary — they also need a system daemon, udev rules, or special permissions. NixShelf handles this automatically inside `store-packages.nix` when you install or remove any of these:

| App | Automatically Enabled NixOS Option | Why it's needed |
| --- | --- | --- |
| **GPU Screen Recorder** | `programs.gpu-screen-recorder.enable = true;` | Grants Wayland/KMS screen capture permissions |
| **Piper** | `services.ratbagd.enable = true;` | Background daemon for gaming mice |
| **Solaar** | `hardware.logitech.wireless.enable = true;` | `udev` rules for Logitech receivers |
| **OpenRGB** | `services.hardware.openrgb.enable = true;` | `i2c-dev` + `udev` access for PC RGB lighting |
| **Input Remapper** | `services.input-remapper.enable = true;` | Input remapping background daemon |
| **LACT** | `services.lact.enable = true;` | GPU fan curve, power limit & clock daemon |
| **CoolerControl** | `programs.coolercontrol.enable = true;` | Fan & liquid cooler controller daemon |

---

## Getting Started (Step-by-Step for Beginners)

### Step 1 — Make sure you have `nh` (and optionally Flatpak)

NixShelf uses [`nh`](https://github.com/nix-community/nh) to build and apply NixOS changes cleanly with a graphical password prompt (`pkexec`).

Add `nh` (and `flatpak` if you want Flathub apps) to your NixOS config:

```nix
programs.nh.enable = true;
services.flatpak.enable = true; # optional, for Flathub apps
```

If you want Flathub apps, enable the user remote once in your terminal:

```bash
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
```

### Step 2 — Create & connect `store-packages.nix`

NixShelf writes the Nix packages you install into one dedicated file called `store-packages.nix`.

1. Create `/etc/nixos/store-packages.nix` (or `hosts/<your-hostname>/modules/system/store-packages.nix` if you use a multi-host flake layout):

```nix
{ pkgs, ... }:

{
  environment.systemPackages = with pkgs; [
  ];
}
```

2. Import it in your `configuration.nix` (or host `default.nix`):

```nix
imports = [
  ./store-packages.nix
];
```

3. **Important if your `/etc/nixos` is a Git Flake:** tell Git about the new file so Nix can see it, then rebuild once:

```bash
cd /etc/nixos
git add -N store-packages.nix
nh os switch
```

> **Permissions tip:** make sure your user can write to `store-packages.nix` (if `/etc/nixos` is owned by `root`, run `sudo chown $USER:users /etc/nixos/store-packages.nix`).

### Step 3 — Build & Run NixShelf

No Node.js or npm is needed — everything is provided by the included Nix devShell:

```bash
git clone https://github.com/denay39/nix-shelf.git
cd nix-shelf
nix develop --command cargo build --release --manifest-path src-tauri/Cargo.toml
WEBKIT_DISABLE_DMABUF_RENDERER=1 nix develop --command ./src-tauri/target/release/nix-shelf
```

*(Note: `WEBKIT_DISABLE_DMABUF_RENDERER=1` prevents blank/glitched rendering in WebKitGTK on some Wayland and hybrid-GPU setups.)*

---

## Custom Config Paths

By default, NixShelf looks for your NixOS config in `/etc/nixos` and automatically checks these paths for `store-packages.nix`:
1. `$NIXSHELF_STORE_FILE` (if set)
2. `<nixcfg>/hosts/<hostname>/modules/system/store-packages.nix`
3. `<nixcfg>/modules/store-packages.nix`
4. `<nixcfg>/store-packages.nix`

If your NixOS flake lives somewhere else (for example `~/nixos-config`), set these environment variables before launching:

```bash
export NIXSHELF_NIXCFG="$HOME/nixos-config"
export NIXSHELF_STORE_FILE="$HOME/nixos-config/store-packages.nix"
```

---

## FAQ

- **Will NixShelf overwrite my `configuration.nix`?**
  No. It only reads your other `.nix` files to show what's already installed, and only writes to `store-packages.nix`.
- **What happens if a package fails to build or I cancel the password prompt?**
  NixShelf automatically restores the previous `store-packages.nix` so your config is never left broken.
- **What does "Try once (`nix run`)" do?**
  It downloads and launches the app temporarily without adding it to your config or rebuilding NixOS. Next time you run garbage collection, it cleans itself up.

---

## Ideas & Contributions Welcome

This is an open, evolving project — if you have ideas for better packs, more auto-wired NixOS modules, flake packaging, or UI tweaks, feel free to open an **Issue** or submit a **Pull Request**!

## License

[MIT](LICENSE)
