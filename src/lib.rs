//! Boss Route: an Elden Ring overlay with deaths, in-game time and a boss checklist, which
//! marks the next boss on the world map and can unlock the whole map.

pub mod app;
mod beacon;
pub mod config;
mod game;
mod keys;
mod mem;
pub mod overlay;
mod pointer;
pub mod route;
mod scan;

use app::App;
use config::Config;
use game::Game;
use hudhook::Hudhook;
use hudhook::hooks::dx12::ImguiDx12Hooks;
use hudhook::windows::Win32::Foundation::HMODULE;
use hudhook::windows::Win32::System::LibraryLoader::GetModuleFileNameW;
use overlay::Overlay;
use route::Route;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;
use tracing::{error, info};

/// # Safety
/// Called by the Windows loader. Do not call it yourself.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllMain(module: usize, reason: u32, _reserved: usize) -> i32 {
    const PROCESS_ATTACH: u32 = 1;
    if reason == PROCESS_ATTACH {
        // Only start a thread here: the loader lock is held, so real work could deadlock.
        std::thread::spawn(move || start(module));
    }
    1
}

fn start(module: usize) {
    let dll = dll_path(module);
    log_to(&dll.with_extension("log"));
    info!("Boss Route {} at {}", env!("CARGO_PKG_VERSION"), dll.display());

    let config = Config::load(&dll.with_extension("toml"));
    let game = Game::locate();
    // The renderer exists once the params are loaded, so this is also the moment to hook it.
    while !game.is_ready() {
        std::thread::sleep(Duration::from_millis(500));
    }
    info!("game is ready");

    let route = Route::embedded();
    let places = route.bosses.iter().map(|b| b.way()).collect();
    let beacon = game.beacon().filter(|_| config.map.beacon);
    let app = App::new(route, Box::new(game), config.overlay.show_on_start, config.map.clone());
    match Hudhook::builder().with::<ImguiDx12Hooks>(Overlay::new(app, config)).build().apply() {
        Ok(()) => info!("overlay is running"),
        Err(e) => return error!("could not hook the renderer: {e:?}"),
    }
    match beacon.map(|functions| beacon::install(functions, places)) {
        Some(Ok(())) => info!("beacon is ready"),
        Some(Err(e)) => error!("could not hook the map, there is no beacon: {e:?}"),
        None => {}
    }
}

fn dll_path(module: usize) -> PathBuf {
    let mut buffer = [0u16; 1024];
    // SAFETY: `module` is this DLL's handle, as passed to DllMain.
    let len = unsafe { GetModuleFileNameW(Some(HMODULE(module as *mut _)), &mut buffer) } as usize;
    std::ffi::OsString::from_wide(&buffer[..len]).into()
}

fn log_to(path: &Path) {
    // Without a log file the mod still works, so a failure here is not worth stopping for.
    if let Ok(file) = std::fs::File::create(path) {
        let _ = tracing_subscriber::fmt()
            .with_writer(Mutex::new(file))
            .with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .try_init();
    }
}
