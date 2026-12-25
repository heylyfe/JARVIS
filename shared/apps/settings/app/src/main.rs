#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod frames;
#[cfg(windows)]
mod system;
#[cfg(windows)]
mod windows;

use std::process::ExitCode;

const HELP: &str = "Settings of LyfeOS and Windows.

settings                      open the window
settings --play               play the startup picture
settings --flower             play it, then choose a wallpaper
settings --at-next-sign-in    play it once, the next time you sign in
settings --no-tracking        turn tracking and adverts in Windows off
settings --no-extras          remove Copilot, Widgets and other extras of Windows
settings --no-edge            open the list where Edge can be uninstalled
settings --quiet-apps         stop Store apps from running in the background
settings --print-screen       give the Print Screen key to LyfeOS Screenshot";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("settings: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn run(_: &[&str]) -> Result<(), String> {
    println!("{HELP}");
    Err("the Settings window needs Windows".into())
}

#[cfg(windows)]
fn run(args: &[&str]) -> Result<(), String> {
    use backgrounds_core::flower;
    if let Ok(me) = std::env::current_exe() {
        backgrounds_core::own_cat(&me.with_file_name("pictures"));
    }
    match args {
        [] => windows::run(false),
        ["--play"] => flower::play(chosen_startup()),
        ["--flower"] => {
            flower::play(chosen_startup())?;
            windows::run(true)
        }
        ["--at-next-sign-in"] => flower::at_next_sign_in(),
        ["--no-tracking"] => no_tracking(),
        ["--no-extras"] => system::remove_apps(&system::extras_here()),
        ["--no-edge"] => system::remove_edge(),
        ["--quiet-apps"] => turn_off("windows.apps.background"),
        ["--print-screen"] => turn_off("windows.capture.print_screen"),
        // Settings starts itself like these four, as an administrator.
        ["--startup", place, name] => {
            let (from, name, on) = settings_app::startup::parse(place, name)?;
            system::apply_startup(from, &name, on)
        }
        ["--tracking", words @ ..] => system::apply_senders(&settings_app::tracking::parse(words)?),
        ["--whole-pc", word] => {
            let (whole, on) = settings_app::whole_pc::parse(word)?;
            system::apply_whole(whole, on)
        }
        ["--measure"] => std::process::exit(frames::measure() as i32),
        _ => Err(HELP.into()),
    }
}

/// For Setup: the same as the button on the Privacy page.
#[cfg(windows)]
fn no_tracking() -> Result<(), String> {
    let mut store = store()?;
    settings_app::tracking::all_off(&mut store)?;
    let change: Vec<_> = system::senders_on()
        .into_iter()
        .map(|s| (s, false))
        .collect();
    if change.is_empty() || system::change_senders(std::ptr::null_mut(), &change)? {
        Ok(())
    } else {
        Err("Windows was not given permission".into())
    }
}

/// For Setup: the same as the switch in the window.
#[cfg(windows)]
fn turn_off(id: &str) -> Result<(), String> {
    let done = store()?.set(id, false.into(), Default::default());
    if done.map_err(|error| error.to_string())?.is_success() {
        Ok(())
    } else {
        Err("Windows kept it as it was".into())
    }
}

/// Bloom when the settings cannot be read: a picture is no reason to fail.
#[cfg(windows)]
fn chosen_startup() -> design_tokens::ui::startup::Startup {
    let value = store()
        .ok()
        .and_then(|mut store| store.get(settings::STARTUP_SETTING).ok());
    let id = value.as_ref().and_then(|value| value.as_str());
    id.and_then(design_tokens::ui::startup::Startup::from_id)
        .unwrap_or_default()
}

#[cfg(windows)]
fn store() -> Result<settings_app::Store, String> {
    let config = settings::PerUserConfigBackend::default_path().map_err(|e| e.to_string())?;
    settings_app::open_store(&config, Box::new(system::ThisPc))
}
