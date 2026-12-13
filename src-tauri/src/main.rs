#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::Mutex;

const DEFAULT_NIXCFG_DIR: &str = "/etc/nixos";
const PKEXEC_PATH: &str = "/run/wrappers/bin/pkexec";

fn nixcfg_dir() -> PathBuf {
    std::env::var("NIXSHELF_NIXCFG")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(DEFAULT_NIXCFG_DIR))
}

fn current_hostname() -> String {
    fs::read_to_string("/etc/hostname")
        .unwrap_or_else(|_| "nixos".to_string())
        .trim()
        .to_string()
}

fn store_packages_path() -> PathBuf {
    if let Ok(custom) = std::env::var("NIXSHELF_STORE_FILE") {
        if !custom.trim().is_empty() {
            return PathBuf::from(custom);
        }
    }
    let root = nixcfg_dir();
    let host = current_hostname();
    let host_sys_dir = root.join("hosts").join(&host).join("modules/system");
    let host_store = host_sys_dir.join("store-packages.nix");
    if host_store.exists() || host_sys_dir.is_dir() {
        return host_store;
    }
    let mod_store = root.join("modules/store-packages.nix");
    if mod_store.exists() {
        return mod_store;
    }
    root.join("store-packages.nix")
}

fn system_config_files() -> Vec<(PathBuf, String)> {
    let root = nixcfg_dir();
    let host = current_hostname();
    let store_path = store_packages_path();
    let mut files = Vec::new();

    let host_sys_dir = root.join("hosts").join(&host).join("modules/system");
    if let Ok(entries) = fs::read_dir(&host_sys_dir) {
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("nix") && p != &store_path)
            .collect();
        paths.sort();
        for p in paths {
            let label = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "system".to_string());
            files.push((p, label));
        }
    }

    let extra_candidates = [
        (root.join("hosts").join(&host).join("hardware-policy.nix"), "hardware-policy.nix"),
        (root.join("configuration.nix"), "configuration.nix"),
    ];
    for (p, label) in extra_candidates {
        if p.exists() && p != store_path {
            files.push((p, label.to_string()));
        }
    }
    files
}

fn parse_all_system_config_packages() -> Vec<PackageItem> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for (path, label) in system_config_files() {
        let path_str = path.to_string_lossy().to_string();
        for item in parse_simple_system_packages(&path_str, &label) {
            if seen.insert(item.id.clone()) {
                items.push(item);
            }
        }
    }
    items
}

struct AppState {
    http: reqwest::Client,
    task_lock: Arc<Mutex<()>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PackageItem {
    id: String,
    name: String,
    summary: String,
    version: String,
    source: String,
    origin: String,
    category: String,
    icon: Option<String>,
    verified: bool,
    installed: bool,
    removable: bool,
    installs: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
struct DiscoverCategory {
    id: String,
    label: String,
    icon: String,
    items: Vec<PackageItem>,
}

#[derive(Debug, Clone, Serialize)]
struct DiscoverPayload {
    categories: Vec<DiscoverCategory>,
}

#[derive(Debug, Clone, Serialize)]
struct PackEntry {
    id: String,
    name: String,
    summary: String,
    source: String,
    recommended: bool,
    installed: bool,
    service_tag: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct PackGroup {
    label: String,
    advanced: bool,
    items: Vec<PackEntry>,
}

#[derive(Debug, Clone, Serialize)]
struct UsefulPack {
    id: String,
    kind: String,
    title: String,
    subtitle: String,
    button_label: String,
    installed_count: usize,
    total_count: usize,
    groups: Vec<PackGroup>,
}

#[derive(Debug, Clone, Serialize)]
struct EacCheckItem {
    id: String,
    label: String,
    ok: bool,
    detail: String,
}

#[derive(Debug, Clone, Serialize)]
struct EacStatus {
    ready: bool,
    passed: usize,
    total: usize,
    checks: Vec<EacCheckItem>,
}

#[derive(Debug, Clone, Serialize)]
struct ProtonCachyStatus {
    installed_dir: Option<String>,
    installed_version: Option<String>,
    latest_tag: Option<String>,
    download_url: Option<String>,
    asset_name: Option<String>,
    update_available: bool,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Clone, Deserialize)]
struct PackInstallItem {
    id: String,
    source: String,
}

#[derive(Debug, Clone, Serialize)]
struct InstalledPayload {
    nix_store: Vec<PackageItem>,
    nix_config: Vec<PackageItem>,
    flatpak: Vec<PackageItem>,
}

#[derive(Debug, Clone, Serialize)]
struct SystemInfo {
    hostname: String,
    kernel: String,
    generation: String,
    disk_free: String,
    disk_used_pct: String,
    nix_store_count: usize,
    nix_config_count: usize,
    flatpak_count: usize,
    git_dirty_count: usize,
    nixpkgs_rev: String,
}

#[derive(Debug, Clone, Serialize)]
struct TaskLogEvent {
    line: String,
    stream: String,
}

#[derive(Debug, Clone, Serialize)]
struct TaskStatusEvent {
    running: bool,
    title: String,
    success: Option<bool>,
    message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FlathubResponse {
    hits: Vec<FlathubHit>,
}

#[derive(Debug, Deserialize)]
struct FlathubHit {
    app_id: String,
    name: String,
    #[serde(default)]
    summary: String,
    icon: Option<String>,
    #[serde(default)]
    verification_verified: bool,
    installs_last_month: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct NixSearchEntry {
    pname: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    description: String,
}

fn read_nixpkgs_rev() -> Result<String, String> {
    let lock_path = nixcfg_dir().join("flake.lock");
    let Ok(raw) = fs::read_to_string(&lock_path) else {
        return Ok("nixos-unstable".to_string());
    };
    let val: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("Invalid flake.lock: {}", e))?;
    Ok(val["nodes"]["nixpkgs"]["locked"]["rev"]
        .as_str()
        .map(|s| s.to_string())
        .unwrap_or_else(|| "nixos-unstable".to_string()))
}

fn is_valid_nix_attr(attr: &str) -> bool {
    if attr.is_empty() || attr.len() > 128 || attr.contains("..") {
        return false;
    }
    let re = Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._+-]*$").unwrap();
    re.is_match(attr)
}

fn is_valid_flatpak_id(app_id: &str) -> bool {
    if app_id.is_empty() || app_id.len() > 128 || !app_id.contains('.') {
        return false;
    }
    let re = Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._-]*$").unwrap();
    re.is_match(app_id)
}

fn read_store_packages() -> Result<Vec<String>, String> {
    let path = store_packages_path();
    if !path.exists() {
        return Ok(Vec::new());
    }
    let content = fs::read_to_string(&path)
        .map_err(|e| format!("Failed to read {}: {}", path.display(), e))?;
    let mut pkgs = Vec::new();
    let mut in_list = false;
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.contains('[') {
            in_list = true;
            if let Some(after) = line.split('[').nth(1) {
                let inner = after.split(']').next().unwrap_or("");
                for tok in inner.split_whitespace() {
                    if is_valid_nix_attr(tok) {
                        pkgs.push(tok.to_string());
                    }
                }
            }
            if line.contains(']') {
                in_list = false;
            }
            continue;
        }
        if !in_list {
            continue;
        }
        if line.starts_with(']') {
            break;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let cleaned = line.trim_end_matches(';').trim();
        if is_valid_nix_attr(cleaned) {
            pkgs.push(cleaned.to_string());
        }
    }
    Ok(pkgs)
}

fn nixos_module_for_pkg(attr: &str) -> Option<(&'static str, &'static str)> {
    match attr {
        "gpu-screen-recorder-gtk" => Some(("programs.gpu-screen-recorder.enable = true;", "+ service")),
        "piper" => Some(("services.ratbagd.enable = true;", "+ service")),
        "solaar" => Some(("hardware.logitech.wireless.enable = true;", "+ udev")),
        "openrgb-with-all-plugins" | "openrgb" => {
            Some(("services.hardware.openrgb.enable = true;", "+ service"))
        }
        "input-remapper" => Some(("services.input-remapper.enable = true;", "+ service")),
        "lact" => Some(("services.lact.enable = true;", "+ service")),
        "coolercontrol.coolercontrol-gui" => Some(("programs.coolercontrol.enable = true;", "+ service")),
        _ => None,
    }
}

fn write_store_packages(pkgs: &[String]) -> Result<(), String> {
    let mut unique = BTreeSet::new();
    let mut modules = BTreeSet::new();
    for p in pkgs {
        if !is_valid_nix_attr(p) {
            return Err(format!("Invalid Nix package attribute: {}", p));
        }
        unique.insert(p.clone());
        if let Some((line, _)) = nixos_module_for_pkg(p) {
            modules.insert(line);
        }
    }

    let mut out = String::from("{ pkgs, ... }:\n\n{\n  environment.systemPackages = with pkgs; [\n");
    for p in &unique {
        out.push_str("    ");
        out.push_str(p);
        out.push('\n');
    }
    out.push_str("  ];\n");
    if !modules.is_empty() {
        out.push('\n');
        for line in &modules {
            out.push_str("  ");
            out.push_str(line);
            out.push('\n');
        }
    }
    out.push_str("}\n");

    let target = store_packages_path();
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create directory {}: {}", parent.display(), e))?;
    }
    let tmp = target.with_extension("nix.tmp");
    fs::write(&tmp, out).map_err(|e| format!("Failed to write temp file: {}", e))?;
    fs::rename(&tmp, &target).map_err(|e| format!("Failed to replace {}: {}", target.display(), e))?;
    Ok(())
}

fn parse_simple_system_packages(path: &str, origin_label: &str) -> Vec<PackageItem> {
    let Ok(content) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    let mut in_list = false;
    let attr_re = Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._+-]*$").unwrap();
    for raw in content.lines() {
        let line = raw.trim();
        if line.starts_with("environment.systemPackages") && line.contains('[') {
            in_list = true;
            continue;
        }
        if !in_list {
            continue;
        }
        if line.starts_with("];") {
            in_list = false;
            continue;
        }
        if line.is_empty() || line.starts_with('#') || line.starts_with('(') || line.contains(' ') {
            continue;
        }
        if attr_re.is_match(line) {
            items.push(PackageItem {
                id: line.to_string(),
                name: line.to_string(),
                summary: format!("Declared in {}", origin_label),
                version: "nixos".to_string(),
                source: "nix".to_string(),
                origin: origin_label.to_string(),
                category: "system".to_string(),
                icon: None,
                verified: true,
                installed: true,
                removable: false,
                installs: None,
            });
        }
    }
    items
}

async fn list_installed_flatpaks() -> Vec<PackageItem> {
    let output = Command::new("flatpak")
        .args([
            "list",
            "--user",
            "--app",
            "--columns=application,name,version,origin,description",
        ])
        .output()
        .await;

    let Ok(out) = output else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut items = Vec::new();
    for line in stdout.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() >= 2 && !cols[0].is_empty() {
            let app_id = cols[0].trim().to_string();
            let name = cols[1].trim().to_string();
            let version = cols.get(2).copied().unwrap_or("").trim().to_string();
            let origin = cols.get(3).copied().unwrap_or("flathub").trim().to_string();
            let summary = cols.get(4).copied().unwrap_or("Flatpak application").trim().to_string();
            items.push(PackageItem {
                id: app_id.clone(),
                name,
                summary,
                version,
                source: "flatpak".to_string(),
                origin,
                category: "flatpak".to_string(),
                icon: Some(format!(
                    "https://dl.flathub.org/repo/appstream/x86_64/icons/128x128/{}.png",
                    app_id
                )),
                verified: false,
                installed: true,
                removable: true,
                installs: None,
            });
        }
    }
    items
}

fn strip_ansi(input: &str) -> String {
    let re = Regex::new(r"\x1B\[[0-?]*[ -/]*[@-~]").unwrap();
    re.replace_all(input, "").to_string()
}

async fn emit_and_run(
    app: &AppHandle,
    title: &str,
    program: &str,
    args: &[&str],
    envs: &[(&str, &str)],
    cwd: Option<&str>,
) -> Result<(), String> {
    let _ = app.emit(
        "task-status",
        TaskStatusEvent {
            running: true,
            title: title.to_string(),
            success: None,
            message: None,
        },
    );
    let _ = app.emit(
        "task-log",
        TaskLogEvent {
            line: format!("$ {} {}", program, args.join(" ")),
            stream: "cmd".to_string(),
        },
    );

    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn {}: {}", program, e))?;

    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();

    let app_out = app.clone();
    let out_task = tokio::spawn(async move {
        let mut reader = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = reader.next_line().await {
            let _ = app_out.emit(
                "task-log",
                TaskLogEvent {
                    line: strip_ansi(&line),
                    stream: "stdout".to_string(),
                },
            );
        }
    });

    let app_err = app.clone();
    let err_task = tokio::spawn(async move {
        let mut reader = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = reader.next_line().await {
            let _ = app_err.emit(
                "task-log",
                TaskLogEvent {
                    line: strip_ansi(&line),
                    stream: "stderr".to_string(),
                },
            );
        }
    });

    let status = child
        .wait()
        .await
        .map_err(|e| format!("Wait failed: {}", e))?;
    let _ = tokio::join!(out_task, err_task);

    if status.success() {
        let _ = app.emit(
            "task-status",
            TaskStatusEvent {
                running: false,
                title: title.to_string(),
                success: Some(true),
                message: Some("Completed successfully".to_string()),
            },
        );
        Ok(())
    } else {
        let msg = format!("Exited with status {}", status);
        let _ = app.emit(
            "task-status",
            TaskStatusEvent {
                running: false,
                title: title.to_string(),
                success: Some(false),
                message: Some(msg.clone()),
            },
        );
        Err(msg)
    }
}

fn known_nix_icon(attr: &str) -> Option<String> {
    let fh = |id: &str| {
        Some(format!(
            "https://dl.flathub.org/repo/appstream/x86_64/icons/128x128/{}.png",
            id
        ))
    };
    let si = |slug: &str| Some(format!("https://cdn.simpleicons.org/{}/cccccc", slug));
    match attr {
        "lutris" => fh("net.lutris.Lutris"),
        "bottles" => fh("com.usebottles.bottles"),
        "protonplus" => fh("com.vysp3r.ProtonPlus"),
        "goverlay" => fh("io.github.benjamimgois.goverlay"),
        "prismlauncher" => fh("org.prismlauncher.PrismLauncher"),
        "retroarch-full" => fh("org.libretro.RetroArch"),
        "gamemode" => si("linux"),
        "gamescope" => si("steam"),
        "steam" => fh("com.valvesoftware.Steam"),
        "heroic" => fh("com.heroicgameslauncher.hgl"),
        "protontricks" => fh("com.github.Matoking.protontricks"),
        "vlc" => fh("org.videolan.VLC"),
        "kdePackages.kdenlive" => fh("org.kde.kdenlive"),
        "handbrake" => fh("fr.handbrake.ghb"),
        "ffmpeg" => si("ffmpeg"),
        "shotcut" => fh("org.shotcut.Shotcut"),
        "tenacity" => fh("org.tenacityaudio.Tenacity"),
        "easyeffects" => fh("com.github.wwmm.easyeffects"),
        "mediainfo-gui" => fh("net.mediaarea.MediaInfo"),
        "obs-studio" => fh("com.obsproject.Studio"),
        "audacity" => fh("org.audacityteam.Audacity"),
        "mpv" => fh("io.mpv.Mpv"),
        "gpu-screen-recorder-gtk" => fh("com.dec05eba.gpu_screen_recorder"),
        "losslesscut-bin" => fh("no.mifi.losslesscut"),
        "blender" => fh("org.blender.Blender"),
        "gimp" => fh("org.gimp.GIMP"),
        "krita" => fh("org.kde.krita"),
        "inkscape" => fh("org.inkscape.Inkscape"),
        "darktable" => fh("org.darktable.Darktable"),
        "upscayl" => fh("org.upscayl.Upscayl"),
        "firefox" => fh("org.mozilla.firefox"),
        "chromium" => fh("org.chromium.Chromium"),
        "librewolf" => fh("io.gitlab.librewolf-community"),
        "tor-browser" => fh("org.torproject.torbrowser-launcher"),
        "vivaldi" => fh("com.vivaldi.Vivaldi"),
        "vesktop" => fh("dev.vencord.Vesktop"),
        "discord" => fh("com.discordapp.Discord"),
        "signal-desktop" => fh("org.signal.Signal"),
        "element-desktop" => fh("im.riot.Riot"),
        "telegram-desktop" => fh("org.telegram.desktop"),
        "thunderbird" => fh("org.mozilla.Thunderbird"),
        "spotify" => fh("com.spotify.Client"),
        "vscode" => fh("com.visualstudio.code"),
        "vscodium" => fh("com.vscodium.codium"),
        "zed-editor" => fh("dev.zed.Zed"),
        "neovim" => fh("io.neovim.nvim"),
        "kitty" => si("gnometerminal"),
        "ghostty" => si("ghostty"),
        "lazygit" => si("git"),
        "bruno" => fh("com.usebruno.Bruno"),
        "dbeaver-bin" => fh("io.dbeaver.DBeaverCommunity"),
        "flameshot" => fh("org.flameshot.Flameshot"),
        "gparted" => si("gnome"),
        "mission-center" => fh("io.missioncenter.MissionCenter"),
        "peazip" => fh("io.github.peazip.PeaZip"),
        "filezilla" => fh("org.filezillaproject.Filezilla"),
        "keepassxc" => fh("org.keepassxc.KeePassXC"),
        "rclone" => si("rclone"),
        "kdePackages.filelight" => fh("org.kde.filelight"),
        "baobab" => fh("org.gnome.baobab"),
        "libreoffice-qt" => fh("org.libreoffice.LibreOffice"),
        "logseq" => fh("com.logseq.Logseq"),
        "anki-bin" => fh("net.ankiweb.Anki"),
        "xournalpp" => fh("com.github.xournalpp.xournalpp"),
        "calibre" => fh("com.calibre_ebook.calibre"),
        "kdePackages.okular" => fh("org.kde.okular"),
        "obsidian" => fh("md.obsidian.Obsidian"),
        "qbittorrent" => fh("org.qbittorrent.qBittorrent"),
        "bitwarden-desktop" => fh("com.bitwarden.desktop"),
        "cryptomator" => fh("org.cryptomator.Cryptomator"),
        "localsend" => fh("org.localsend.localsend_app"),
        "solaar" => fh("io.github.pwr_solaar.solaar"),
        "piper" => fh("org.freedesktop.Piper"),
        "openrgb-with-all-plugins" | "openrgb" => fh("org.openrgb.OpenRGB"),
        "lact" => fh("io.github.ilya_zlobintsev.LACT"),
        "cpu-x" => fh("io.github.thetumultuousunicornofdarkness.cpu-x"),
        _ => None,
    }
}

fn make_nix_item(
    attr: &str,
    name: &str,
    desc: &str,
    category: &str,
    store_set: &HashSet<String>,
    config_set: &HashSet<String>,
) -> PackageItem {
    let in_store = store_set.contains(attr);
    let in_config = config_set.contains(attr);
    PackageItem {
        id: attr.to_string(),
        name: name.to_string(),
        summary: desc.to_string(),
        version: "nixpkgs".to_string(),
        source: "nix".to_string(),
        origin: if in_store {
            "store-packages.nix".to_string()
        } else if in_config {
            "system config".to_string()
        } else {
            "nixpkgs".to_string()
        },
        category: category.to_string(),
        icon: known_nix_icon(attr),
        verified: true,
        installed: in_store || in_config,
        removable: in_store,
        installs: None,
    }
}

async fn fetch_flathub_category(
    client: &reqwest::Client,
    flathub_cat: &str,
    local_cat: &str,
    limit: usize,
    installed_fp: &HashSet<String>,
) -> Vec<PackageItem> {
    let url = format!(
        "https://flathub.org/api/v2/collection/category/{}?page=1&per_page={}",
        flathub_cat, limit
    );
    let Ok(resp) = client.get(&url).send().await else {
        return Vec::new();
    };
    let Ok(parsed) = resp.json::<FlathubResponse>().await else {
        return Vec::new();
    };
    parsed
        .hits
        .into_iter()
        .map(|h| {
            let installed = installed_fp.contains(&h.app_id);
            PackageItem {
                id: h.app_id,
                name: h.name,
                summary: h.summary,
                version: "flathub".to_string(),
                source: "flatpak".to_string(),
                origin: "flathub".to_string(),
                category: local_cat.to_string(),
                icon: h.icon,
                verified: h.verification_verified,
                installed,
                removable: installed,
                installs: h.installs_last_month,
            }
        })
        .collect()
}

#[tauri::command]
async fn get_discover(state: State<'_, AppState>) -> Result<DiscoverPayload, String> {
    let store_set: HashSet<String> = read_store_packages()?.into_iter().collect();
    let mut config_set: HashSet<String> = parse_all_system_config_packages()
        .into_iter()
        .map(|p| p.id)
        .collect();
    config_set.extend(detect_enabled_nixos_modules());
    let fp_installed: HashSet<String> = list_installed_flatpaks()
        .await
        .into_iter()
        .map(|p| p.id)
        .collect();

    let (mut fp_game, fp_av, fp_gfx, fp_dev, fp_net, fp_util, fp_office) = tokio::join!(
        fetch_flathub_category(&state.http, "Game", "gaming", 10, &fp_installed),
        fetch_flathub_category(&state.http, "AudioVideo", "multimedia", 10, &fp_installed),
        fetch_flathub_category(&state.http, "Graphics", "graphics", 10, &fp_installed),
        fetch_flathub_category(&state.http, "Development", "dev", 10, &fp_installed),
        fetch_flathub_category(&state.http, "Network", "browsers", 10, &fp_installed),
        fetch_flathub_category(&state.http, "Utility", "utilities", 10, &fp_installed),
        fetch_flathub_category(&state.http, "Office", "productivity", 10, &fp_installed),
    );

    if !fp_game.iter().any(|p| p.id == "ru.linux_gaming.PortProton") {
        let installed = fp_installed.contains("ru.linux_gaming.PortProton");
        fp_game.insert(
            0,
            PackageItem {
                id: "ru.linux_gaming.PortProton".to_string(),
                name: "PortProton".to_string(),
                summary: "One-click Windows games and launchers runner with Proton/Wine".to_string(),
                version: "flathub".to_string(),
                source: "flatpak".to_string(),
                origin: "flathub".to_string(),
                category: "gaming".to_string(),
                icon: Some(
                    "https://dl.flathub.org/repo/appstream/x86_64/icons/128x128/ru.linux_gaming.PortProton.png"
                        .to_string(),
                ),
                verified: false,
                installed,
                removable: installed,
                installs: None,
            },
        );
    }

    if !fp_game.iter().any(|p| p.id == "org.vinegarhq.Sober") {
        let installed = fp_installed.contains("org.vinegarhq.Sober");
        fp_game.insert(
            0,
            PackageItem {
                id: "org.vinegarhq.Sober".to_string(),
                name: "Sober".to_string(),
                summary: "Run Roblox smoothly on Linux via Android runtime".to_string(),
                version: "flathub".to_string(),
                source: "flatpak".to_string(),
                origin: "flathub".to_string(),
                category: "gaming".to_string(),
                icon: Some(
                    "https://dl.flathub.org/repo/appstream/x86_64/icons/128x128/org.vinegarhq.Sober.png"
                        .to_string(),
                ),
                verified: false,
                installed,
                removable: installed,
                installs: None,
            },
        );
    }

    let nix_gaming = [
        ("lutris", "Lutris", "Open gaming platform for Linux, Wine & emulators"),
        ("bottles", "Bottles", "Run Windows apps and games in isolated Wine prefixes"),
        ("protonplus", "ProtonPlus", "Install and manage Proton-GE, Proton-CachyOS & Wine runners"),
        ("goverlay", "GOverlay", "Graphical UI to configure MangoHud and vkBasalt"),
        ("prismlauncher", "Prism Launcher", "Open-source Minecraft launcher with modpack & multi-instance support"),
        ("retroarch-full", "RetroArch", "Frontend for emulators, game engines and media players"),
        ("r2modman", "r2modman", "Mod manager for Thunderstore games"),
        ("gamemode", "GameMode", "Optimize Linux system performance on demand for games"),
        ("gamescope", "Gamescope", "Valve's micro-compositor for gaming & upscaling"),
    ];
    let nix_multimedia = [
        ("vlc", "VLC", "Cross-platform multimedia player supporting almost any codec"),
        ("kdePackages.kdenlive", "Kdenlive", "Non-linear video editor for KDE"),
        ("handbrake", "HandBrake", "Open-source video transcoder"),
        ("ffmpeg", "FFmpeg", "CLI framework to decode, encode, transcode and stream media"),
        ("shotcut", "Shotcut", "Free cross-platform video editor"),
        ("tenacity", "Tenacity", "Privacy-friendly multi-track audio editor"),
        ("easyeffects", "EasyEffects", "Audio effects & EQ limiter for PipeWire"),
        ("mediainfo-gui", "MediaInfo", "Inspect detailed codec/bitrate info of media files"),
    ];
    let nix_graphics = [
        ("blender", "Blender", "3D creation suite: modeling, rigging, animation, rendering"),
        ("gimp", "GIMP", "GNU Image Manipulation Program for photo editing and graphics"),
        ("krita", "Krita", "Professional digital painting and illustration studio"),
        ("inkscape", "Inkscape", "Vector graphics editor using SVG"),
        ("darktable", "Darktable", "Photography workflow application and RAW developer"),
        ("upscayl", "Upscayl", "Free AI image upscaler"),
    ];
    let nix_browsers = [
        ("firefox", "Firefox", "Fast, private and open-source web browser"),
        ("chromium", "Chromium", "Open-source Chromium web browser"),
        ("librewolf", "LibreWolf", "Privacy-hardened fork of Firefox"),
        ("tor-browser", "Tor Browser", "Anonymous browsing over the Tor network"),
        ("vivaldi", "Vivaldi", "Highly customizable power-user browser"),
        ("vesktop", "Vesktop", "Custom Discord desktop app with Vencord & Wayland audio"),
        ("signal-desktop", "Signal", "Private end-to-end encrypted messenger"),
        ("element-desktop", "Element", "Matrix encrypted chat & voice client"),
        ("thunderbird", "Thunderbird", "Full-featured email, calendar and RSS client"),
    ];
    let nix_dev = [
        ("vscode", "VS Code", "Visual Studio Code editor"),
        ("vscodium", "VSCodium", "Telemetry-free binary build of VS Code"),
        ("zed-editor", "Zed", "High-performance Rust code editor"),
        ("neovim", "Neovim", "Hyperextensible Vim-based text editor"),
        ("kitty", "Kitty", "Fast GPU-accelerated terminal emulator"),
        ("ghostty", "Ghostty", "Native, fast, feature-rich terminal emulator"),
        ("lazygit", "Lazygit", "Simple terminal UI for Git commands"),
        ("bruno", "Bruno", "Fast, offline, Git-friendly API client"),
        ("dbeaver-bin", "DBeaver", "Universal database manager and SQL client"),
    ];
    let nix_utilities = [
        ("flameshot", "Flameshot", "Powerful screenshot tool with annotations"),
        ("gparted", "GParted", "Graphical disk partition editor"),
        ("mission-center", "Mission Center", "Modern Windows-like CPU, RAM, Disk & GPU monitor"),
        ("peazip", "PeaZip", "Cross-platform archive manager (7z, zip, tar, rar)"),
        ("filezilla", "FileZilla", "Fast FTP, FTPS and SFTP client"),
        ("keepassxc", "KeePassXC", "Offline cross-platform password manager"),
        ("rclone", "Rclone", "Sync files across cloud storage providers"),
        ("kdePackages.filelight", "Filelight", "Visual disk space usage analyzer"),
        ("baobab", "Disk Usage Analyzer", "Graphical folder size inspector"),
    ];
    let nix_productivity = [
        ("libreoffice-qt", "LibreOffice", "Full open-source office suite (Writer, Calc, Impress)"),
        ("logseq", "Logseq", "Privacy-first local knowledge base & outliner"),
        ("anki-bin", "Anki", "Spaced-repetition flashcard study tool"),
        ("xournalpp", "Xournal++", "Handwriting notetaking & PDF annotation tool"),
        ("calibre", "Calibre", "Complete e-book library manager and converter"),
        ("kdePackages.okular", "Okular", "Fast universal document & PDF viewer"),
    ];

    let build_cat = |id: &str,
                     label: &str,
                     icon: &str,
                     nix_list: &[(&str, &str, &str)],
                     fp_list: Vec<PackageItem>|
     -> DiscoverCategory {
        let mut items: Vec<PackageItem> = nix_list
            .iter()
            .map(|(a, n, d)| make_nix_item(a, n, d, id, &store_set, &config_set))
            .collect();
        items.extend(fp_list);
        DiscoverCategory {
            id: id.to_string(),
            label: label.to_string(),
            icon: icon.to_string(),
            items,
        }
    };

    let categories = vec![
        build_cat("gaming", "Gaming", "🎮", &nix_gaming, fp_game),
        build_cat("multimedia", "Multimedia", "🎬", &nix_multimedia, fp_av),
        build_cat("graphics", "Graphics & 3D", "🎨", &nix_graphics, fp_gfx),
        build_cat("browsers", "Browsers & Chat", "🌐", &nix_browsers, fp_net),
        build_cat("utilities", "Utilities", "🛠", &nix_utilities, fp_util),
        build_cat("dev", "Development", "💻", &nix_dev, fp_dev),
        build_cat("productivity", "Productivity", "📄", &nix_productivity, fp_office),
    ];

    Ok(DiscoverPayload { categories })
}

#[tauri::command]
async fn search_packages(
    query: String,
    source: String,
    state: State<'_, AppState>,
) -> Result<Vec<PackageItem>, String> {
    let q = query.trim().to_string();
    if q.len() < 2 {
        return Ok(Vec::new());
    }

    let store_set: HashSet<String> = read_store_packages()?.into_iter().collect();
    let mut config_set: HashSet<String> = parse_all_system_config_packages()
        .into_iter()
        .map(|p| p.id)
        .collect();
    config_set.extend(detect_enabled_nixos_modules());
    let fp_installed: HashSet<String> = list_installed_flatpaks()
        .await
        .into_iter()
        .map(|p| p.id)
        .collect();

    let want_nix = source == "all" || source == "nix";
    let want_flatpak = source == "all" || source == "flatpak";

    let nix_fut = async {
        if !want_nix {
            return Vec::new();
        }
        let Ok(rev) = read_nixpkgs_rev() else {
            return Vec::new();
        };
        let flake_ref = format!("github:NixOS/nixpkgs/{}", rev);
        let out = Command::new("nix")
            .args(["search", &flake_ref, &q, "--json"])
            .output()
            .await;
        let Ok(out) = out else {
            return Vec::new();
        };
        if !out.status.success() {
            return Vec::new();
        }
        let Ok(map) = serde_json::from_slice::<HashMap<String, NixSearchEntry>>(&out.stdout) else {
            return Vec::new();
        };
        let q_lower = q.to_lowercase();
        let mut results: Vec<PackageItem> = map
            .into_iter()
            .filter_map(|(full_key, entry)| {
                let attr = full_key
                    .strip_prefix("legacyPackages.x86_64-linux.")
                    .unwrap_or(&full_key)
                    .to_string();
                if !is_valid_nix_attr(&attr) {
                    return None;
                }
                let in_store = store_set.contains(&attr);
                let in_config = config_set.contains(&attr);
                let icon = known_nix_icon(&attr);
                Some(PackageItem {
                    id: attr.clone(),
                    name: if entry.pname.is_empty() { attr } else { entry.pname },
                    summary: if entry.description.is_empty() {
                        "Nixpkgs package".to_string()
                    } else {
                        entry.description
                    },
                    version: entry.version,
                    source: "nix".to_string(),
                    origin: if in_store {
                        "store-packages.nix".to_string()
                    } else if in_config {
                        "system config".to_string()
                    } else {
                        "nixpkgs".to_string()
                    },
                    category: "search".to_string(),
                    icon,
                    verified: true,
                    installed: in_store || in_config,
                    removable: in_store,
                    installs: None,
                })
            })
            .collect();

        results.sort_by(|a, b| {
            let a_exact = a.id.to_lowercase() == q_lower || a.name.to_lowercase() == q_lower;
            let b_exact = b.id.to_lowercase() == q_lower || b.name.to_lowercase() == q_lower;
            let a_starts = a.id.to_lowercase().starts_with(&q_lower);
            let b_starts = b.id.to_lowercase().starts_with(&q_lower);
            let a_top = !a.id.contains('.');
            let b_top = !b.id.contains('.');
            b_exact
                .cmp(&a_exact)
                .then_with(|| b_starts.cmp(&a_starts))
                .then_with(|| b_top.cmp(&a_top))
                .then_with(|| a.id.len().cmp(&b.id.len()))
        });
        results.truncate(40);
        results
    };

    let fp_fut = async {
        if !want_flatpak {
            return Vec::new();
        }
        let body = serde_json::json!({ "query": q, "hits_per_page": 24 });
        let Ok(resp) = state
            .http
            .post("https://flathub.org/api/v2/search")
            .json(&body)
            .send()
            .await
        else {
            return Vec::new();
        };
        let Ok(parsed) = resp.json::<FlathubResponse>().await else {
            return Vec::new();
        };
        parsed
            .hits
            .into_iter()
            .map(|h| {
                let installed = fp_installed.contains(&h.app_id);
                PackageItem {
                    id: h.app_id,
                    name: h.name,
                    summary: h.summary,
                    version: "flathub".to_string(),
                    source: "flatpak".to_string(),
                    origin: "flathub".to_string(),
                    category: "search".to_string(),
                    icon: h.icon,
                    verified: h.verification_verified,
                    installed,
                    removable: installed,
                    installs: h.installs_last_month,
                }
            })
            .collect()
    };

    let (mut nix_res, fp_res) = tokio::join!(nix_fut, fp_fut);
    let mut combined = Vec::with_capacity(nix_res.len() + fp_res.len());
    if source == "flatpak" {
        combined.extend(fp_res);
    } else if source == "nix" {
        combined.extend(nix_res);
    } else {
        let mut ni = nix_res.drain(..);
        let mut fi = fp_res.into_iter();
        loop {
            let mut progressed = false;
            for _ in 0..2 {
                if let Some(x) = ni.next() {
                    combined.push(x);
                    progressed = true;
                }
            }
            if let Some(x) = fi.next() {
                combined.push(x);
                progressed = true;
            }
            if !progressed {
                break;
            }
        }
    }
    Ok(combined)
}

fn detect_enabled_nixos_modules() -> HashSet<String> {
    let mut set = HashSet::new();
    let combined: String = system_config_files()
        .into_iter()
        .filter_map(|(p, _)| fs::read_to_string(p).ok())
        .collect::<Vec<_>>()
        .join("\n");

    let checks: &[(&str, &str)] = &[
        ("programs.steam", "steam"),
        ("gamescopeSession.enable = true", "gamescope"),
        ("programs.gamemode", "gamemode"),
        ("programs.obs-studio", "obs-studio"),
        ("hardware.opentabletdriver", "opentabletdriver"),
    ];
    for (needle, pkg_id) in checks {
        if combined.contains(needle) {
            set.insert((*pkg_id).to_string());
        }
    }
    set
}

fn all_installed_nix_ids() -> HashSet<String> {
    let mut set: HashSet<String> = read_store_packages().unwrap_or_default().into_iter().collect();
    for p in parse_all_system_config_packages() {
        set.insert(p.id);
    }
    set.extend(detect_enabled_nixos_modules());
    set
}

#[tauri::command]
async fn get_useful_packs() -> Result<Vec<UsefulPack>, String> {
    let nix_installed = all_installed_nix_ids();
    let fp_installed: HashSet<String> = list_installed_flatpaks()
        .await
        .into_iter()
        .map(|p| p.id)
        .collect();

    let mk = |id: &str, name: &str, summary: &str, source: &str, recommended: bool| -> PackEntry {
        let installed = if source == "nix" {
            nix_installed.contains(id)
        } else {
            fp_installed.contains(id)
        };
        let service_tag = if source == "nix" {
            nixos_module_for_pkg(id).map(|(_, tag)| tag.to_string())
        } else {
            None
        };
        PackEntry {
            id: id.to_string(),
            name: name.to_string(),
            summary: summary.to_string(),
            source: source.to_string(),
            recommended,
            installed,
            service_tag,
        }
    };

    let build_pack = |id: &str,
                      kind: &str,
                      title: &str,
                      subtitle: &str,
                      button_label: &str,
                      groups: Vec<PackGroup>|
     -> UsefulPack {
        let mut total_count = 0usize;
        let mut installed_count = 0usize;
        for g in &groups {
            for item in &g.items {
                total_count += 1;
                if item.installed {
                    installed_count += 1;
                }
            }
        }
        UsefulPack {
            id: id.to_string(),
            kind: kind.to_string(),
            title: title.to_string(),
            subtitle: subtitle.to_string(),
            button_label: button_label.to_string(),
            installed_count,
            total_count,
            groups,
        }
    };

    let gaming = build_pack(
        "gaming",
        "standard",
        "Gaming Pack",
        "Core launchers, Proton/Wine runners, performance overlays and compatibility tools.",
        "Install Gaming Pack",
        vec![
            PackGroup {
                label: "Launchers & Compatibility".to_string(),
                advanced: false,
                items: vec![
                    mk("steam", "Steam", "Primary PC gaming platform with Proton and Steam Play", "nix", true),
                    mk("heroic", "Heroic Games Launcher", "Open-source launcher for Epic Games, GOG and Amazon", "nix", true),
                    mk("protonplus", "ProtonPlus", "Manage Proton-GE, Proton-CachyOS and custom compatibility runners", "nix", true),
                    mk("ru.linux_gaming.PortProton", "PortProton", "One-click Windows games and launchers runner with Proton/Wine", "flatpak", true),
                    mk("lutris", "Lutris", "Open gaming platform for non-Steam stores and install scripts", "nix", false),
                    mk("bottles", "Bottles", "Isolated Wine and Proton prefixes for Windows games and tools", "nix", false),
                ],
            },
            PackGroup {
                label: "Overlays & Tweaks".to_string(),
                advanced: false,
                items: vec![
                    mk("goverlay", "GOverlay", "Visual configurator for MangoHud overlay and vkBasalt", "nix", true),
                    mk("mangohud", "MangoHud", "Real-time FPS, frametime, CPU and GPU performance overlay", "nix", true),
                    mk("gamemode", "GameMode", "Automatic Linux performance governor and priority daemon", "nix", true),
                    mk("protontricks", "Protontricks", "Install missing DLLs, fonts and runtimes into Steam Proton prefixes", "nix", true),
                    mk("winetricks", "Winetricks", "Helper for Windows redistributables and libraries in Wine", "nix", true),
                    mk("wineWow64Packages.stable", "Wine (WoW64)", "Windows compatibility layer with 32-bit and 64-bit support", "nix", true),
                ],
            },
            PackGroup {
                label: "Advanced".to_string(),
                advanced: true,
                items: vec![
                    mk("prismlauncher", "Prism Launcher", "Open-source Minecraft launcher with modpack and multi-instance support", "nix", false),
                    mk("org.vinegarhq.Sober", "Sober", "Run Roblox smoothly on Linux via Android runtime", "flatpak", false),
                    mk("gamescope", "Gamescope", "SteamOS micro-compositor for upscaling, HDR and frame pacing", "nix", false),
                    mk("vkbasalt", "vkBasalt", "Vulkan post-processing layer (CAS sharpening, SMAA, LUTs)", "nix", false),
                    mk("r2modman", "r2modman", "Thunderstore mod manager for indie and co-op games", "nix", false),
                    mk("umu-launcher", "umu-launcher", "Unified Steam Linux Runtime launcher for non-Steam Proton games", "nix", false),
                    mk("vulkan-tools", "Vulkan Tools", "vulkaninfo and vkcube diagnostics for GPU and driver checks", "nix", false),
                ],
            },
        ],
    );

    let fortnite = build_pack(
        "fortnite",
        "fortnite",
        "Fortnite + Anticheat",
        "Heroic, latest Proton-CachyOS auto-updater, live EAC readiness check and guided Secure Boot setup.",
        "Open Fortnite Setup",
        vec![PackGroup {
            label: "Launcher & Essentials".to_string(),
            advanced: false,
            items: vec![
                mk("heroic", "Heroic Games Launcher", "Epic Games launcher for installing and running Fortnite on Linux", "nix", true),
                mk("protonplus", "ProtonPlus", "Manage Proton-CachyOS and other Proton runners visually", "nix", true),
                mk("mangohud", "MangoHud", "FPS, frametime and GPU telemetry overlay for Fortnite", "nix", true),
                mk("gamemode", "GameMode", "CPU governor and process priority boost while playing", "nix", true),
                mk("goverlay", "GOverlay", "Visual configurator for MangoHud layout and hotkeys", "nix", false),
            ],
        }],
    );

    let recording = build_pack(
        "recording",
        "standard",
        "Recording & Content Pack",
        "NVENC instant replay, video trimming, audio processing and creator tools.",
        "Install Recording Pack",
        vec![
            PackGroup {
                label: "Capture & Video".to_string(),
                advanced: false,
                items: vec![
                    mk("gpu-screen-recorder-gtk", "GPU Screen Recorder", "ShadowPlay-like NVENC instant replay and low-overhead capture", "nix", true),
                    mk("obs-studio", "OBS Studio", "Live streaming and high-bitrate screen recording", "nix", true),
                    mk("losslesscut-bin", "LosslessCut", "Instant frame-accurate video trimming without re-encoding", "nix", true),
                    mk("handbrake", "HandBrake", "Fast open-source video transcoder and compressor", "nix", true),
                    mk("ffmpeg", "FFmpeg", "CLI multimedia toolkit for remuxing, encoding and filters", "nix", true),
                    mk("kdePackages.kdenlive", "Kdenlive", "Native KDE non-linear video editor", "nix", false),
                    mk("mpv", "mpv", "Lightweight hardware-accelerated media player", "nix", true),
                    mk("yt-dlp", "yt-dlp", "Download clips and audio from YouTube, Twitch and more", "nix", true),
                ],
            },
            PackGroup {
                label: "Audio & Graphics".to_string(),
                advanced: false,
                items: vec![
                    mk("easyeffects", "EasyEffects", "Real-time PipeWire EQ, noise gate, compressor and limiter for mic", "nix", true),
                    mk("audacity", "Audacity", "Multi-track audio recorder and waveform editor", "nix", true),
                    mk("blender", "Blender", "3D modeling, animation, VFX and rendering suite", "nix", false),
                    mk("gimp", "GIMP", "Raster image editor for thumbnails and retouching", "nix", false),
                    mk("krita", "Krita", "Digital painting and illustration studio", "nix", false),
                    mk("inkscape", "Inkscape", "Vector graphics and SVG editor", "nix", false),
                    mk("upscayl", "Upscayl", "Local AI image upscaler for thumbnails and screenshots", "nix", false),
                ],
            },
        ],
    );

    let peripherals = build_pack(
        "peripherals",
        "standard",
        "Peripherals & Hardware Pack",
        "Mouse, keyboard and RGB utilities plus real-time system and disk monitoring.",
        "Install Peripherals Pack",
        vec![
            PackGroup {
                label: "Peripherals".to_string(),
                advanced: false,
                items: vec![
                    mk("solaar", "Solaar", "Battery, DPI and receiver manager for Logitech wireless gear", "nix", true),
                    mk("piper", "Piper", "Gaming mouse DPI, polling rate and button remapping GUI", "nix", true),
                    mk("wootility", "Wootility", "Native Wooting keyboard configuration (Rapid Trigger, actuation)", "nix", true),
                    mk("openrgb-with-all-plugins", "OpenRGB", "Unified open-source RGB lighting control for PC hardware", "nix", false),
                    mk("input-remapper", "Input Remapper", "Custom keybinds and macros for mice, keyboards and controllers", "nix", false),
                ],
            },
            PackGroup {
                label: "Monitoring & Disks".to_string(),
                advanced: false,
                items: vec![
                    mk("mission-center", "Mission Center", "Windows 11-style CPU, GPU, RAM, network and disk monitor", "nix", true),
                    mk("btop", "btop", "Modern terminal monitor for CPU, memory and processes", "nix", true),
                    mk("nvtop", "nvtop", "Real-time NVIDIA and AMD GPU utilization and VRAM monitor", "nix", true),
                    mk("cpu-x", "CPU-X", "Detailed CPU, RAM and motherboard specs (CPU-Z for Linux)", "nix", true),
                    mk("lm_sensors", "lm_sensors", "Hardware temperature, fan speed and voltage sensors", "nix", true),
                    mk("qdirstat", "QDirStat", "Visual disk space analyzer (WizTree / WinDirStat for Linux)", "nix", true),
                    mk("gparted", "GParted", "Partition and filesystem editor", "nix", false),
                ],
            },
            PackGroup {
                label: "Advanced".to_string(),
                advanced: true,
                items: vec![
                    mk("lact", "LACT", "GPU fan curves, power limits and clock control (Afterburner style)", "nix", false),
                    mk("coolercontrol.coolercontrol-gui", "CoolerControl", "Advanced fan curves and liquid cooler monitoring", "nix", false),
                ],
            },
        ],
    );

    Ok(vec![gaming, fortnite, recording, peripherals])
}

#[tauri::command]
async fn get_eac_status() -> Result<EacStatus, String> {
    let kernel = Command::new("uname")
        .arg("-r")
        .output()
        .await
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "unknown".to_string());
    let kernel_ok = kernel.contains("-cachyos-eac");

    let lockdown_raw = fs::read_to_string("/sys/kernel/security/lockdown").unwrap_or_default();
    let lockdown_ok = lockdown_raw.contains("[integrity]") || lockdown_raw.contains("[confidentiality]");
    let kexec_ok = fs::read_to_string("/proc/sys/kernel/kexec_load_disabled")
        .map(|s| s.trim() == "1")
        .unwrap_or(false);
    let mut iommu_ok = true;
    let mut iommu_groups = 0usize;
    if let Ok(entries) = fs::read_dir("/sys/kernel/iommu_groups") {
        for entry in entries.flatten() {
            let tpath = entry.path().join("type");
            if let Ok(t) = fs::read_to_string(tpath) {
                iommu_groups += 1;
                let tv = t.trim();
                if tv != "DMA" && tv != "DMA-FQ" {
                    iommu_ok = false;
                }
            }
        }
    } else {
        iommu_ok = false;
    }
    let security_ok = lockdown_ok && kexec_ok && iommu_ok && iommu_groups > 0;
    let security_detail = if security_ok {
        format!("lockdown integrity · {} IOMMU DMA groups", iommu_groups)
    } else {
        format!(
            "lockdown={} kexec_lock={} iommu={}",
            lockdown_ok, kexec_ok, iommu_ok
        )
    };

    let tpm_ok = Path::new("/dev/tpmrm0").exists();
    let tpm_detail = if tpm_ok {
        "/dev/tpmrm0 active".to_string()
    } else {
        "TPM 2.0 device not detected".to_string()
    };

    let sb_path = "/sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c";
    let sb_ok = fs::read(sb_path)
        .ok()
        .and_then(|b| b.get(4).copied())
        .map(|v| v == 1)
        .unwrap_or(false);
    let sb_detail = if sb_ok {
        "Enabled in UEFI firmware".to_string()
    } else if Path::new(sb_path).exists() {
        "Disabled in BIOS — run secureboot-setup".to_string()
    } else {
        "UEFI SecureBoot variable unavailable".to_string()
    };

    let checks = vec![
        EacCheckItem {
            id: "kernel".to_string(),
            label: "cachyos-eac kernel".to_string(),
            ok: kernel_ok,
            detail: kernel,
        },
        EacCheckItem {
            id: "security".to_string(),
            label: "Lockdown & IOMMU".to_string(),
            ok: security_ok,
            detail: security_detail,
        },
        EacCheckItem {
            id: "tpm".to_string(),
            label: "TPM 2.0".to_string(),
            ok: tpm_ok,
            detail: tpm_detail,
        },
        EacCheckItem {
            id: "secureboot".to_string(),
            label: "Secure Boot".to_string(),
            ok: sb_ok,
            detail: sb_detail,
        },
    ];
    let passed = checks.iter().filter(|c| c.ok).count();
    let total = checks.len();

    Ok(EacStatus {
        ready: passed == total,
        passed,
        total,
        checks,
    })
}

fn heroic_proton_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    PathBuf::from(home).join(".config/heroic/tools/proton")
}

fn find_installed_proton_cachyos() -> Option<String> {
    let dir = heroic_proton_dir();
    let mut matches: Vec<String> = fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with("proton-cachyos"))
        .collect();
    matches.sort();
    matches.pop()
}

async fn fetch_latest_proton_cachyos(http: &reqwest::Client) -> Option<(String, String, String)> {
    let resp = http
        .get("https://api.github.com/repos/CachyOS/proton-cachyos/releases/latest")
        .send()
        .await
        .ok()?;
    let rel: GithubRelease = resp.json().await.ok()?;
    let asset = rel.assets.into_iter().find(|a| {
        a.name.ends_with("-x86_64.tar.xz")
            && !a.name.contains("-llvm")
            && !a.name.contains("x86_64_v3")
    })?;
    Some((rel.tag_name, asset.name, asset.browser_download_url))
}

#[tauri::command]
async fn get_proton_cachyos_status(
    state: State<'_, AppState>,
) -> Result<ProtonCachyStatus, String> {
    let installed_dir = find_installed_proton_cachyos();
    let latest = fetch_latest_proton_cachyos(&state.http).await;

    let (latest_tag, asset_name, download_url) = match latest {
        Some((t, n, u)) => (Some(t), Some(n), Some(u)),
        None => (None, None, None),
    };

    let installed_version = installed_dir.clone();
    let update_available = match (&installed_dir, &latest_tag) {
        (None, Some(_)) => true,
        (Some(inst), Some(tag)) => !inst.contains(tag.as_str()),
        _ => false,
    };

    Ok(ProtonCachyStatus {
        installed_dir,
        installed_version,
        latest_tag,
        download_url,
        asset_name,
        update_available,
    })
}

#[tauri::command]
async fn install_proton_cachyos(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let _guard = state.task_lock.lock().await;
    let (tag, asset_name, url) = fetch_latest_proton_cachyos(&state.http)
        .await
        .ok_or_else(|| "Could not fetch latest CachyOS/proton-cachyos release from GitHub".to_string())?;

    let target_dir = heroic_proton_dir();
    fs::create_dir_all(&target_dir)
        .map_err(|e| format!("Failed to create {}: {}", target_dir.display(), e))?;

    let tmp_tar = PathBuf::from(format!("/tmp/{}", asset_name));
    let tmp_tar_str = tmp_tar.to_string_lossy().to_string();
    let target_str = target_dir.to_string_lossy().to_string();

    let prev_dirs: Vec<PathBuf> = fs::read_dir(&target_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("proton-cachyos")
        })
        .map(|e| e.path())
        .collect();

    let dl_title = format!("Downloading Proton-CachyOS ({})", tag);
    emit_and_run(
        &app,
        &dl_title,
        "curl",
        &["-fSL", "--retry", "2", "-o", &tmp_tar_str, &url],
        &[],
        None,
    )
    .await?;

    let ext_title = format!("Extracting Proton-CachyOS ({}) to Heroic", tag);
    let ext_res = emit_and_run(
        &app,
        &ext_title,
        "tar",
        &["-xJf", &tmp_tar_str, "-C", &target_str],
        &[],
        None,
    )
    .await;
    let _ = fs::remove_file(&tmp_tar);
    ext_res?;

    let new_installed = find_installed_proton_cachyos().unwrap_or_else(|| tag.clone());
    for old in prev_dirs {
        if let Some(name) = old.file_name().and_then(|n| n.to_str()) {
            if name != new_installed && !name.contains(&tag) {
                let _ = fs::remove_dir_all(&old);
                let _ = app.emit(
                    "task-log",
                    TaskLogEvent {
                        line: format!("Cleaned older Proton-CachyOS version: {}", name),
                        stream: "stdout".to_string(),
                    },
                );
            }
        }
    }

    Ok(new_installed)
}

#[tauri::command]
async fn install_pack_items(
    pack_title: String,
    items: Vec<PackInstallItem>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if items.is_empty() {
        return Err("No packages selected".to_string());
    }
    let mut nix_ids: Vec<String> = Vec::new();
    let mut fp_ids: Vec<String> = Vec::new();

    for item in items {
        if item.source == "nix" {
            if !is_valid_nix_attr(&item.id) {
                return Err(format!("Invalid Nix attribute: {}", item.id));
            }
            if !nix_ids.contains(&item.id) {
                nix_ids.push(item.id);
            }
        } else if item.source == "flatpak" {
            if !is_valid_flatpak_id(&item.id) {
                return Err(format!("Invalid Flatpak ID: {}", item.id));
            }
            if !fp_ids.contains(&item.id) {
                fp_ids.push(item.id);
            }
        } else {
            return Err(format!("Unknown package source: {}", item.source));
        }
    }

    let _guard = state.task_lock.lock().await;

    if !nix_ids.is_empty() {
        let prev = read_store_packages()?;
        let mut next = prev.clone();
        let mut added = 0usize;
        for attr in &nix_ids {
            if !next.contains(attr) {
                next.push(attr.clone());
                added += 1;
            }
        }
        if added > 0 {
            write_store_packages(&next)?;
            let nixcfg = nixcfg_dir().to_string_lossy().to_string();
            let title = format!("{} — installing {} Nix package(s)", pack_title, added);
            let res = emit_and_run(
                &app,
                &title,
                "nh",
                &["os", "switch", "-e", PKEXEC_PATH, &nixcfg],
                &[("NO_COLOR", "1")],
                Some(&nixcfg),
            )
            .await;
            if res.is_err() {
                let _ = write_store_packages(&prev);
                let _ = app.emit(
                    "task-log",
                    TaskLogEvent {
                        line: "Rolled back store-packages.nix after failed pack install".to_string(),
                        stream: "stderr".to_string(),
                    },
                );
                return res;
            }
        }
    }

    if !fp_ids.is_empty() {
        let title = format!("{} — installing {} Flatpak app(s)", pack_title, fp_ids.len());
        let mut args: Vec<&str> = vec!["install", "--user", "-y", "--noninteractive", "flathub"];
        for id in &fp_ids {
            args.push(id.as_str());
        }
        emit_and_run(&app, &title, "flatpak", &args, &[], None).await?;
    }

    Ok(())
}

#[tauri::command]
async fn get_installed() -> Result<InstalledPayload, String> {
    let store_names = read_store_packages()?;
    let nix_store: Vec<PackageItem> = store_names
        .into_iter()
        .map(|attr| {
            let icon = known_nix_icon(&attr);
            PackageItem {
                id: attr.clone(),
                name: attr,
                summary: "Managed by NixShelf in store-packages.nix".to_string(),
                version: "nixpkgs".to_string(),
                source: "nix".to_string(),
                origin: "store-packages.nix".to_string(),
                category: "installed".to_string(),
                icon,
                verified: true,
                installed: true,
                removable: true,
                installs: None,
            }
        })
        .collect();

    let nix_config = parse_all_system_config_packages();
    let flatpak = list_installed_flatpaks().await;

    Ok(InstalledPayload {
        nix_store,
        nix_config,
        flatpak,
    })
}

#[tauri::command]
async fn install_nix_pkg(
    attr: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if !is_valid_nix_attr(&attr) {
        return Err(format!("Invalid package name: {}", attr));
    }
    let _guard = state.task_lock.lock().await;
    let prev = read_store_packages()?;
    if prev.contains(&attr) {
        return Err(format!("{} is already in store-packages.nix", attr));
    }
    let mut next = prev.clone();
    next.push(attr.clone());
    write_store_packages(&next)?;

    let nixcfg = nixcfg_dir().to_string_lossy().to_string();
    let title = format!("Installing Nix package: {}", attr);
    let res = emit_and_run(
        &app,
        &title,
        "nh",
        &["os", "switch", "-e", PKEXEC_PATH, &nixcfg],
        &[("NO_COLOR", "1")],
        Some(&nixcfg),
    )
    .await;

    if res.is_err() {
        let _ = write_store_packages(&prev);
        let _ = app.emit(
            "task-log",
            TaskLogEvent {
                line: format!("Rolled back store-packages.nix after failed install of {}", attr),
                stream: "stderr".to_string(),
            },
        );
    }
    res
}

#[tauri::command]
async fn remove_nix_pkg(
    attr: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if !is_valid_nix_attr(&attr) {
        return Err(format!("Invalid package name: {}", attr));
    }
    let _guard = state.task_lock.lock().await;
    let prev = read_store_packages()?;
    if !prev.contains(&attr) {
        return Err(format!("{} is not managed by NixShelf", attr));
    }
    let next: Vec<String> = prev.iter().filter(|p| *p != &attr).cloned().collect();
    write_store_packages(&next)?;

    let nixcfg = nixcfg_dir().to_string_lossy().to_string();
    let title = format!("Removing Nix package: {}", attr);
    let res = emit_and_run(
        &app,
        &title,
        "nh",
        &["os", "switch", "-e", PKEXEC_PATH, &nixcfg],
        &[("NO_COLOR", "1")],
        Some(&nixcfg),
    )
    .await;

    if res.is_err() {
        let _ = write_store_packages(&prev);
        let _ = app.emit(
            "task-log",
            TaskLogEvent {
                line: format!("Rolled back store-packages.nix after failed removal of {}", attr),
                stream: "stderr".to_string(),
            },
        );
    }
    res
}

#[tauri::command]
async fn try_nix_pkg(attr: String, app: AppHandle) -> Result<(), String> {
    if !is_valid_nix_attr(&attr) {
        return Err(format!("Invalid package name: {}", attr));
    }
    let rev = read_nixpkgs_rev()?;
    let target = format!("github:NixOS/nixpkgs/{}#{}", rev, attr);
    let _ = app.emit(
        "task-log",
        TaskLogEvent {
            line: format!("Launching ephemeral: nix run {}", target),
            stream: "cmd".to_string(),
        },
    );
    Command::new("nix")
        .args(["run", &target])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to launch nix run: {}", e))?;
    Ok(())
}

#[tauri::command]
async fn install_flatpak(
    app_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if !is_valid_flatpak_id(&app_id) {
        return Err(format!("Invalid Flatpak ID: {}", app_id));
    }
    let _guard = state.task_lock.lock().await;
    let title = format!("Installing Flatpak: {}", app_id);
    emit_and_run(
        &app,
        &title,
        "flatpak",
        &["install", "--user", "-y", "--noninteractive", "flathub", &app_id],
        &[],
        None,
    )
    .await
}

#[tauri::command]
async fn remove_flatpak(
    app_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    if !is_valid_flatpak_id(&app_id) {
        return Err(format!("Invalid Flatpak ID: {}", app_id));
    }
    let _guard = state.task_lock.lock().await;
    let title = format!("Removing Flatpak: {}", app_id);
    emit_and_run(
        &app,
        &title,
        "flatpak",
        &["uninstall", "--user", "-y", "--noninteractive", &app_id],
        &[],
        None,
    )
    .await
}

#[tauri::command]
async fn launch_flatpak(app_id: String) -> Result<(), String> {
    if !is_valid_flatpak_id(&app_id) {
        return Err(format!("Invalid Flatpak ID: {}", app_id));
    }
    Command::new("flatpak")
        .args(["run", "--user", &app_id])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("Failed to launch {}: {}", app_id, e))?;
    Ok(())
}

#[tauri::command]
async fn run_system_action(
    action: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let _guard = state.task_lock.lock().await;
    let nixcfg = nixcfg_dir().to_string_lossy().to_string();
    let sb_ref = format!("path:{}#secureboot-setup", nixcfg);
    match action.as_str() {
        "switch" => {
            emit_and_run(
                &app,
                "Switching NixOS configuration (nh os switch)",
                "nh",
                &["os", "switch", "-e", PKEXEC_PATH, &nixcfg],
                &[("NO_COLOR", "1")],
                Some(&nixcfg),
            )
            .await
        }
        "boot" => {
            emit_and_run(
                &app,
                "Staging NixOS for next boot (nh os boot)",
                "nh",
                &["os", "boot", "-e", PKEXEC_PATH, &nixcfg],
                &[("NO_COLOR", "1")],
                Some(&nixcfg),
            )
            .await
        }
        "update_flatpak" => {
            emit_and_run(
                &app,
                "Updating Flatpak apps",
                "flatpak",
                &["update", "--user", "-y", "--noninteractive"],
                &[],
                None,
            )
            .await
        }
        "clean" => {
            emit_and_run(
                &app,
                "Cleaning old NixOS generations (keep 5)",
                "nh",
                &["clean", "all", "--keep", "5", "-e", PKEXEC_PATH],
                &[("NO_COLOR", "1")],
                Some(&nixcfg),
            )
            .await
        }
        "git_status" => {
            emit_and_run(
                &app,
                "Inspecting NixOS config git status",
                "git",
                &["-C", &nixcfg, "status", "--short", "--branch"],
                &[],
                Some(&nixcfg),
            )
            .await
        }
        "secureboot_status" => {
            emit_and_run(
                &app,
                "Running Secure Boot & EAC acceptance check",
                "nix",
                &["run", &sb_ref, "--", "--status"],
                &[("NO_COLOR", "1")],
                Some(&nixcfg),
            )
            .await
        }
        _ => Err(format!("Unknown system action: {}", action)),
    }
}

#[tauri::command]
async fn get_system_info() -> Result<SystemInfo, String> {
    let hostname = current_hostname();
    let nixcfg = nixcfg_dir().to_string_lossy().to_string();

    let kernel = Command::new("uname")
        .arg("-r")
        .output()
        .await
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "unknown".to_string());

    let generation = fs::read_link("/nix/var/nix/profiles/system")
        .ok()
        .and_then(|p| p.file_name().map(|s| s.to_string_lossy().to_string()))
        .unwrap_or_else(|| "unknown".to_string());

    let (disk_free, disk_used_pct) = Command::new("df")
        .args(["-h", "--output=avail,pcent", "/"])
        .output()
        .await
        .ok()
        .and_then(|o| {
            let txt = String::from_utf8_lossy(&o.stdout).to_string();
            let line = txt.lines().nth(1)?.trim().to_string();
            let mut parts = line.split_whitespace();
            Some((
                parts.next()?.to_string(),
                parts.next()?.to_string(),
            ))
        })
        .unwrap_or_else(|| ("?".to_string(), "?".to_string()));

    let nix_store_count = read_store_packages().map(|v| v.len()).unwrap_or(0);
    let nix_config_count = parse_all_system_config_packages().len();
    let flatpak_count = list_installed_flatpaks().await.len();

    let git_dirty_count = Command::new("git")
        .args(["-C", &nixcfg, "status", "--porcelain"])
        .output()
        .await
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).lines().count())
        .unwrap_or(0);

    let nixpkgs_rev = read_nixpkgs_rev()
        .map(|r| r.chars().take(10).collect())
        .unwrap_or_else(|_| "unknown".to_string());

    Ok(SystemInfo {
        hostname,
        kernel,
        generation,
        disk_free,
        disk_used_pct,
        nix_store_count,
        nix_config_count,
        flatpak_count,
        git_dirty_count,
        nixpkgs_rev,
    })
}

fn main() {
    let http = reqwest::Client::builder()
        .user_agent("NixShelf/0.2")
        .timeout(std::time::Duration::from_secs(12))
        .build()
        .expect("Failed to build HTTP client");

    let state = AppState {
        http,
        task_lock: Arc::new(Mutex::new(())),
    };

    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            get_discover,
            search_packages,
            get_useful_packs,
            install_pack_items,
            get_eac_status,
            get_proton_cachyos_status,
            install_proton_cachyos,
            get_installed,
            install_nix_pkg,
            remove_nix_pkg,
            try_nix_pkg,
            install_flatpak,
            remove_flatpak,
            launch_flatpak,
            run_system_action,
            get_system_info,
        ])
        .run(tauri::generate_context!())
        .expect("error while running NixShelf");
}
