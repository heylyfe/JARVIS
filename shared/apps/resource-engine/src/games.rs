//! Which programs are games. The only list of game folders in LyfeOS.

/// Parts of the full path, lower case, with backslashes.
pub const GAME_FOLDERS: &[&str] = &[
    "\\steamapps\\common\\",
    "\\epic games\\",
    "\\xboxgames\\",
    "\\riot games\\",
    "\\windowsapps\\microsoft.gamingapp",
    "\\gog galaxy\\games\\",
    "\\ea games\\",
    "\\ubisoft game launcher\\games\\",
    "\\battle.net\\",
];

/// Installed inside game folders, but not games.
const LAUNCHERS: &[&str] = &[
    "battle.net launcher.exe",
    "battle.net.exe",
    "epicgameslauncher.exe",
    "epicwebhelper.exe",
    "riot client.exe",
    "riotclientservices.exe",
    "riotclientux.exe",
    "xboxpcapp.exe",
    "xboxpcappft.exe",
];

/// Whether `exe`, a full path, is installed where games are.
pub fn is_game_path(exe: &str) -> bool {
    let path = exe.replace('/', "\\").to_lowercase();
    let name = path.rsplit('\\').next().unwrap_or_default();
    !LAUNCHERS.contains(&name) && GAME_FOLDERS.iter().any(|folder| path.contains(folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_are_known_by_their_folder_and_launchers_are_not_games() {
        for game in [
            r"D:\SteamLibrary\steamapps\common\Battlefield 6\bf6.exe",
            "d:/steamapps/common/x/y.exe",
            r"C:\XboxGames\Forza\Content\forza.exe",
            r"C:\Program Files\EA Games\Battlefield 6\bf6.exe",
        ] {
            assert!(is_game_path(game), "{game}");
        }
        for other in [
            "",
            r"C:\Windows\explorer.exe",
            r"C:\Program Files (x86)\Steam\steam.exe",
            r"C:\Program Files (x86)\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe",
            r"C:\Riot Games\Riot Client\RiotClientServices.exe",
            r"C:\Program Files\WindowsApps\Microsoft.GamingApp_1_x64__8wekyb3d8bbwe\XboxPcApp.exe",
            r"C:\Program Files (x86)\Battle.net\Battle.net.exe",
        ] {
            assert!(!is_game_path(other), "{other}");
        }
    }
}
