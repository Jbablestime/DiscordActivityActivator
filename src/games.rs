use serde::Deserialize;
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub const STUB_ENV: &str = "GAMEPLAYER_STUB";
const STUB_TITLE_ENV: &str = "GAMEPLAYER_TITLE";
const DETECTABLE_URL: &str = "https://discord.com/api/v9/applications/detectable";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExeTarget {
    pub name: String,
    pub arguments: Option<String>,
}

impl ExeTarget {
    pub fn display(&self) -> String {
        match &self.arguments {
            Some(args) => format!("{} {args}", self.name),
            None => self.name.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct GameEntry {
    pub id: String,
    pub name: String,
    pub exes: Vec<ExeTarget>,
    pub selected_exe: usize,
    search_blob: String,
}

impl GameEntry {
    pub fn current_exe(&self) -> &ExeTarget {
        &self.exes[self.selected_exe.min(self.exes.len().saturating_sub(1))]
    }

    pub fn matches(&self, terms: &[String]) -> bool {
        terms.iter().all(|t| self.search_blob.contains(t))
    }
}

pub struct ActiveProcess {
    pub app_id: String,
    pub game_name: String,
    pub exe: ExeTarget,
    pub started_at: Instant,
    child: Child,
    staged_dir: PathBuf,
}

impl ActiveProcess {
    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.staged_dir);
    }
}

impl Drop for ActiveProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Deserialize)]
struct RawApp {
    id: Option<String>,
    name: Option<String>,
    aliases: Option<Vec<String>>,
    executables: Option<Vec<RawExe>>,
}

#[derive(Deserialize)]
struct RawExe {
    name: Option<String>,
    os: Option<String>,
    is_launcher: Option<bool>,
    arguments: Option<String>,
}

#[cfg(windows)]
pub fn run_stub_forever() -> ! {
    use std::ptr;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{COLOR_WINDOW, HBRUSH};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW,
        IDC_ARROW, LoadCursorW, MSG, PostQuitMessage, RegisterClassExW, SW_SHOWNOACTIVATE,
        ShowWindow, TranslateMessage, WM_DESTROY, WNDCLASSEXW, WS_EX_APPWINDOW,
        WS_OVERLAPPEDWINDOW,
    };

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_DESTROY {
            unsafe { PostQuitMessage(0) };
            return 0;
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    let title = std::env::var(STUB_TITLE_ENV).unwrap_or_else(|_| "GamePlayer".to_owned());
    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let class_w: Vec<u16> = "GamePlayerStubWindow\0".encode_utf16().collect();

    unsafe {
        let hinstance = GetModuleHandleW(ptr::null());
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as usize as HBRUSH,
            lpszMenuName: ptr::null(),
            lpszClassName: class_w.as_ptr(),
            hIconSm: ptr::null_mut(),
        };

        if RegisterClassExW(&wc) != 0 {
            let hwnd = CreateWindowExW(
                WS_EX_APPWINDOW,
                class_w.as_ptr(),
                title_w.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                280,
                90,
                ptr::null_mut(),
                ptr::null_mut(),
                hinstance,
                ptr::null(),
            );
            if !hwnd.is_null() {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::process::exit(0);
            }
        }
    }

    loop {
        std::thread::sleep(Duration::from_secs(60));
    }
}

#[cfg(not(windows))]
pub fn run_stub_forever() -> ! {
    loop {
        std::thread::sleep(Duration::from_secs(60));
    }
}

fn cache_root() -> PathBuf {
    std::env::temp_dir().join("gameplayer-cache")
}

fn cache_file() -> PathBuf {
    cache_root().join("detectable.json")
}

fn staged_root() -> PathBuf {
    cache_root().join("staged")
}

pub fn load_cached_games() -> Result<Option<Vec<GameEntry>>, String> {
    let path = cache_file();
    if !path.exists() {
        return Ok(None);
    }
    let text = fs::read_to_string(&path).map_err(|e| format!("Failed to read cache: {e}"))?;
    parse_detectable_json(&text).map(Some)
}

pub fn fetch_and_cache_games() -> Result<Vec<GameEntry>, String> {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let agent: Agent = Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .new_agent();

    let body = agent
        .get(DETECTABLE_URL)
        .header("User-Agent", "GamePlayer/0.1")
        .call()
        .map_err(|e| format!("Failed to reach Discord API: {e}"))?
        .body_mut()
        .with_config()
        .limit(100 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| format!("Failed to read Discord catalog: {e}"))?;

    let games = parse_detectable_json(&body)?;
    let _ = fs::create_dir_all(cache_root());
    let _ = fs::write(cache_file(), &body);
    Ok(games)
}

pub fn parse_detectable_json(json: &str) -> Result<Vec<GameEntry>, String> {
    let raw: Vec<RawApp> =
        serde_json::from_str(json).map_err(|e| format!("Invalid Discord catalog JSON: {e}"))?;

    let mut games = Vec::new();
    for app in raw {
        let (Some(id), Some(name)) = (app.id, app.name) else {
            continue;
        };
        if !is_safe_id(&id) {
            continue;
        }

        let mut seen = HashSet::new();
        let mut exes = Vec::new();
        for exe in app.executables.into_iter().flatten() {
            if exe.os.as_deref() != Some("win32") || exe.is_launcher.unwrap_or(false) {
                continue;
            }
            let Some(raw_name) = exe.name else { continue };
            // Discord prefixes exact-match entries with `>`; strip it so Windows paths stay valid.
            let clean_name = raw_name.strip_prefix('>').unwrap_or(&raw_name);
            if sanitize_rel_parts(clean_name).is_err() {
                continue;
            }
            let args = exe
                .arguments
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty() && !s.contains('\0'));
            let key = (
                clean_name.to_ascii_lowercase(),
                args.as_deref().unwrap_or("").to_ascii_lowercase(),
            );
            if seen.insert(key) {
                exes.push(ExeTarget {
                    name: clean_name.to_owned(),
                    arguments: args,
                });
            }
        }
        if exes.is_empty() {
            continue;
        }

        let aliases = app.aliases.unwrap_or_default().join(" ");
        let exe_blob = exes
            .iter()
            .map(ExeTarget::display)
            .collect::<Vec<_>>()
            .join(" ");
        let search_blob = format!("{name} {aliases} {exe_blob}").to_ascii_lowercase();
        games.push(GameEntry {
            id,
            name,
            exes,
            selected_exe: 0,
            search_blob,
        });
    }

    games.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    Ok(games)
}

fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn sanitize_rel_parts(raw_exe: &str) -> Result<Vec<&str>, String> {
    let mut parts = Vec::new();
    for seg in raw_exe.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".."
            || seg.contains(':')
            || seg.contains('\0')
            || seg.chars().any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
        {
            return Err(format!("Unsafe path segment in executable: {raw_exe}"));
        }
        let mut comps = Path::new(seg).components();
        if !matches!(comps.next(), Some(Component::Normal(_))) || comps.next().is_some() {
            return Err(format!("Invalid path segment in executable: {raw_exe}"));
        }
        parts.push(seg);
    }

    if parts.is_empty() {
        return Err("Empty executable path".to_owned());
    }
    Ok(parts)
}

pub fn staged_exe_path(staged_root: &Path, app_id: &str, raw_exe: &str) -> Result<PathBuf, String> {
    if !is_safe_id(app_id) {
        return Err(format!("Invalid application id: {app_id}"));
    }
    let parts = sanitize_rel_parts(raw_exe)?;
    let mut out = staged_root.join(app_id);
    for seg in parts {
        out.push(seg);
    }
    Ok(out)
}

pub fn start_game(game: &GameEntry) -> Result<ActiveProcess, String> {
    start_exe(&game.id, &game.name, game.current_exe())
}

pub fn custom_exe_from_path(path: &Path) -> Option<String> {
    let file = path.file_name()?.to_str()?;
    if let Some(dir) = path
        .parent()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
    {
        let with_dir = format!("{dir}/{file}");
        if let Ok(parts) = sanitize_rel_parts(&with_dir) {
            return Some(parts.join("/"));
        }
    }
    sanitize_rel_parts(file).ok().map(|parts| parts.join("/"))
}

pub fn custom_exe_target(raw_exe: &str, raw_title: &str) -> Result<(String, ExeTarget), String> {
    let trimmed = raw_exe.trim();
    let parts = sanitize_rel_parts(trimmed)?;
    let mut name = parts.join("/");
    let last = parts.last().copied().unwrap_or_default();
    if !last.to_ascii_lowercase().ends_with(".exe") {
        name.push_str(".exe");
    }

    let title = raw_title.trim();
    let display_name = if !title.is_empty() {
        title.to_owned()
    } else {
        Path::new(&name)
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Custom Game")
            .to_owned()
    };

    Ok((
        display_name,
        ExeTarget {
            name,
            arguments: None,
        },
    ))
}

pub fn start_custom_exe(raw_exe: &str, raw_title: &str) -> Result<ActiveProcess, String> {
    let (display_name, exe) = custom_exe_target(raw_exe, raw_title)?;
    start_exe("custom", &display_name, &exe)
}

fn start_exe(app_id: &str, game_name: &str, exe: &ExeTarget) -> Result<ActiveProcess, String> {
    let self_exe =
        std::env::current_exe().map_err(|e| format!("Could not locate current executable: {e}"))?;
    let root = staged_root();
    let target = staged_exe_path(&root, app_id, &exe.name)?;
    let staged_dir = root.join(app_id);

    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create staging directory: {e}"))?;
    }

    // Copy instead of hard-linking so Windows never aliases the already-running parent exe image section.
    let _ = fs::remove_file(&target);
    fs::copy(&self_exe, &target).map_err(|e| format!("Failed to stage dummy executable: {e}"))?;

    let mut cmd = Command::new(&target);
    cmd.env(STUB_ENV, "1");
    cmd.env(STUB_TITLE_ENV, game_name);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
        if let Some(args) = &exe.arguments {
            cmd.raw_arg(args);
        }
    }

    let child = cmd
        .spawn()
        .map_err(|e| format!("Failed to launch {}: {e}", exe.name))?;

    Ok(ActiveProcess {
        app_id: app_id.to_owned(),
        game_name: game_name.to_owned(),
        exe: exe.clone(),
        started_at: Instant::now(),
        child,
        staged_dir,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_filters_and_rejects_launchers_and_nulls() {
        let json = r#"[
            {
                "id": "100",
                "name": "Zeta Game",
                "aliases": ["Zeta"],
                "executables": [
                    {"name": "launcher.exe", "os": "win32", "is_launcher": true},
                    {"name": "bin/win64/zeta.exe", "os": "win32", "is_launcher": false},
                    {"name": ">zeta_alt.exe", "os": "win32", "arguments": "-dx12"},
                    {"name": "zeta", "os": "linux", "is_launcher": false}
                ]
            },
            {
                "id": "200",
                "name": "Alpha Launcher Only",
                "aliases": null,
                "executables": [
                    {"name": "launcher.exe", "os": "win32", "is_launcher": true}
                ]
            },
            {
                "id": "300",
                "name": "Bad Path Game",
                "executables": [
                    {"name": "../../evil.exe", "os": "win32", "is_launcher": false},
                    {"name": "good.exe", "os": "win32", "is_launcher": null}
                ]
            }
        ]"#;

        let games = parse_detectable_json(json).expect("valid json should parse");
        assert_eq!(games.len(), 2);
        assert_eq!(games[0].name, "Bad Path Game");
        assert_eq!(
            games[0].exes,
            vec![ExeTarget {
                name: "good.exe".into(),
                arguments: None
            }]
        );
        assert_eq!(games[1].name, "Zeta Game");
        assert_eq!(
            games[1].exes,
            vec![
                ExeTarget {
                    name: "bin/win64/zeta.exe".into(),
                    arguments: None
                },
                ExeTarget {
                    name: "zeta_alt.exe".into(),
                    arguments: Some("-dx12".into())
                }
            ]
        );
    }

    #[test]
    fn staged_path_blocks_traversal_and_preserves_subpaths() {
        let base = Path::new("C:\\temp\\staged");
        let ok = staged_exe_path(base, "12345", "Game/Binaries/Win64/Shipping.exe").unwrap();
        assert_eq!(
            ok,
            PathBuf::from("C:\\temp\\staged\\12345\\Game\\Binaries\\Win64\\Shipping.exe")
        );

        assert!(staged_exe_path(base, "12345", "../cmd.exe").is_err());
        assert!(staged_exe_path(base, "12345", "C:/Windows/cmd.exe").is_err());
        assert!(staged_exe_path(base, "../bad", "game.exe").is_err());
    }

    #[test]
    fn custom_exe_normalizes_extension_title_and_rejects_traversal() {
        let (title, exe) = custom_exe_target("WARDOGS", "").unwrap();
        assert_eq!(title, "WARDOGS");
        assert_eq!(exe.name, "WARDOGS.exe");

        let (title, exe) =
            custom_exe_target(r"Wardogs\Binaries\Win64\Wardogs-Win64-Shipping.exe", "WARDOGS")
                .unwrap();
        assert_eq!(title, "WARDOGS");
        assert_eq!(exe.name, "Wardogs/Binaries/Win64/Wardogs-Win64-Shipping.exe");

        assert!(custom_exe_target("", "").is_err());
        assert!(custom_exe_target("../WARDOGS.exe", "").is_err());
        assert!(custom_exe_target("C:\\WARDOGS.exe", "").is_err());

        assert_eq!(
            custom_exe_from_path(Path::new(r"C:\Games\WARDOGS\WARDOGS.exe")).as_deref(),
            Some("WARDOGS/WARDOGS.exe")
        );
        assert_eq!(
            custom_exe_from_path(Path::new(r"D:\WARDOGS.exe")).as_deref(),
            Some("WARDOGS.exe")
        );
    }

    #[test]
    #[ignore = "hits live Discord API"]
    fn live_fetch_detectable_catalog() {
        let games = fetch_and_cache_games().expect("Discord catalog fetch should succeed");
        assert!(games.len() > 100);
    }
}
