//! Which games are running, from the records the game launchers keep.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// A game that is running now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
    /// The folder or app it was recognised by; stable while it runs.
    pub id: String,
    pub name: String,
}

/// A notification about game mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameNotice {
    /// A game started while game mode is off.
    Ask(String),
    /// Game mode paused InputInSync for this game.
    Paused(String),
}

/// What was pressed on a notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameChoice {
    TurnOn,
    PauseOnce,
    NotNow,
    Resume,
}

pub type GameChoiceHandler = std::sync::Arc<dyn Fn(GameChoice) + Send + Sync>;

impl GameNotice {
    pub(crate) fn title(&self) -> String {
        match self {
            Self::Ask(name) => format!("Game detected: {name}"),
            Self::Paused(name) => format!("Paused for {name}"),
        }
    }

    pub(crate) fn body(&self) -> &'static str {
        match self {
            Self::Ask(_) => "Pause InputInSync while you play?",
            Self::Paused(_) => "Resumes when you close the game.",
        }
    }

    pub(crate) fn buttons(&self) -> &'static [(GameChoice, &'static str)] {
        match self {
            Self::Ask(_) => &[
                (GameChoice::TurnOn, "Turn on Game mode"),
                (GameChoice::PauseOnce, "Pause once"),
                (GameChoice::NotNow, "Not now"),
            ],
            Self::Paused(_) => &[(GameChoice::Resume, "Resume now")],
        }
    }
}

impl GameChoice {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::TurnOn => "game-turn-on",
            Self::PauseOnce => "game-pause-once",
            Self::NotNow => "game-not-now",
            Self::Resume => "game-resume",
        }
    }

    pub(crate) fn from_id(id: &str) -> Option<Self> {
        [Self::TurnOn, Self::PauseOnce, Self::NotNow, Self::Resume]
            .into_iter()
            .find(|choice| choice.id() == id)
    }
}

/// An installed game and the folder it lives in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Installed {
    pub dir: PathBuf,
    pub name: String,
}

/// The `"key" "value"` pairs of a Steam text file.
fn vdf_pairs(text: &str) -> impl Iterator<Item = (&str, String)> {
    text.lines().filter_map(|line| {
        let mut parts = line.split('"');
        let key = parts.nth(1)?;
        let value = parts.nth(1)?;
        Some((key, value.replace("\\\\", "\\")))
    })
}

fn vdf_value(text: &str, wanted: &str) -> Option<String> {
    vdf_pairs(text)
        .find(|(key, _)| key.eq_ignore_ascii_case(wanted))
        .map(|(_, value)| value)
}

/// Steam lists tools beside games: redistributables, Wallpaper Engine, Proton.
fn steam_game(manifest: &str, library: &Path) -> Option<Installed> {
    let id = vdf_value(manifest, "appid")?;
    let name = vdf_value(manifest, "name")?;
    let tool = matches!(id.as_str(), "228980" | "431960")
        || ["Steamworks", "Proton", "Steam Linux Runtime"]
            .iter()
            .any(|prefix| name.starts_with(prefix));
    let folder = vdf_value(manifest, "installdir")?;
    (!tool && !folder.is_empty()).then(|| Installed {
        dir: library.join("steamapps").join("common").join(folder),
        name,
    })
}

fn steam(root: &Path, out: &mut Vec<Installed>) {
    let listed = std::fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf"));
    let mut libraries = vec![root.to_path_buf()];
    if let Ok(text) = listed {
        for (key, value) in vdf_pairs(&text) {
            let path = PathBuf::from(value);
            if key == "path" && !libraries.contains(&path) {
                libraries.push(path);
            }
        }
    }
    for library in libraries {
        let Ok(entries) = std::fs::read_dir(library.join("steamapps")) else {
            continue;
        };
        for entry in entries.flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            if file.starts_with("appmanifest_") && file.ends_with(".acf") {
                let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
                out.extend(steam_game(&text, &library));
            }
        }
    }
}

/// One of Epic's install records; only those Epic itself calls games.
fn epic_game(record: &str) -> Option<Installed> {
    let value: serde_json::Value = serde_json::from_str(record).ok()?;
    let categories = value.get("AppCategories")?.as_array()?;
    if !categories.iter().any(|c| c.as_str() == Some("games")) {
        return None;
    }
    let dir = value.get("InstallLocation")?.as_str()?;
    let name = value.get("DisplayName")?.as_str()?;
    (!dir.is_empty()).then(|| Installed {
        dir: PathBuf::from(dir),
        name: name.to_string(),
    })
}

fn epic(manifests: &Path, out: &mut Vec<Installed>) {
    let Ok(entries) = std::fs::read_dir(manifests) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.path().extension().is_some_and(|e| e == "item") {
            let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
            out.extend(epic_game(&text));
        }
    }
}

/// Every folder of `XboxGames` on a drive holds one game.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn xbox(games: &Path, out: &mut Vec<Installed>) {
    let Ok(entries) = std::fs::read_dir(games) else {
        return;
    };
    for entry in entries.flatten() {
        let content = entry.path().join("Content");
        if content.is_dir() {
            out.push(Installed {
                dir: content,
                name: entry.file_name().to_string_lossy().into_owned(),
            });
        }
    }
}

/// Every sub-folder holds one game: itch.io, Amazon Games and EA's default.
fn each_folder(parent: &Path, out: &mut Vec<Installed>) {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.path().is_dir() {
            out.push(Installed {
                dir: entry.path(),
                name: entry.file_name().to_string_lossy().into_owned(),
            });
        }
    }
}

/// The launchers themselves and their helpers, which run all the time.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn not_a_game(name: &str) -> bool {
    let name = name.to_lowercase();
    let parts = [
        "launcher",
        "redistributable",
        "anti-cheat",
        "anticheat",
        "vanguard",
    ];
    let whole = [
        "amazon games",
        "battle.net",
        "ea app",
        "ea desktop",
        "gog galaxy",
        "itch",
        "origin",
        "riot client",
        "rockstar games social club",
        "ubisoft connect",
        "uplay",
    ];
    parts.iter().any(|p| name.contains(p)) || whole.contains(&name.as_str())
}

/// Whether a folder holds far more than one game, so that matching it would
/// pause for ordinary programs.
fn too_broad(dir: &Path) -> bool {
    let dir = comparable(dir);
    let parts: Vec<&str> = dir
        .split('/')
        .filter(|p| !p.is_empty() && !p.ends_with(':'))
        .collect();
    parts.last().is_none_or(|last| {
        [
            "program files",
            "program files (x86)",
            "programdata",
            "windows",
            "users",
            "games",
            "applications",
        ]
        .contains(last)
    })
}

/// A game in a launcher's own record.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn recorded(name: &str, location: &str) -> Option<Installed> {
    let location = location
        .trim()
        .trim_matches('"')
        .trim_end_matches(['\\', '/']);
    let usable = !name.is_empty() && !location.is_empty() && !not_a_game(name);
    usable.then(|| Installed {
        dir: PathBuf::from(location),
        name: name.to_string(),
    })
}

/// An entry of Windows' list of installed programs, if a game publisher or store
/// put it there.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn uninstall_entry(name: &str, publisher: &str, location: &str) -> Option<Installed> {
    let publisher = publisher.to_lowercase();
    [
        "gog.com",
        "ubisoft",
        "electronic arts",
        "rockstar",
        "blizzard",
        "riot games",
    ]
    .iter()
    .any(|p| publisher.contains(p))
    .then(|| recorded(name, location))
    .flatten()
}

/// Where each system keeps the launchers' records.
pub(crate) struct Sources {
    pub steam: Option<PathBuf>,
    pub epic: Option<PathBuf>,
    pub xbox: Vec<PathBuf>,
    /// Folders whose sub-folders are each a game.
    pub folders: Vec<PathBuf>,
    /// Games read from the system's own records.
    pub records: Vec<Installed>,
}

/// The installed games, read again at most once a minute.
pub(crate) fn installed(sources: impl FnOnce() -> Sources) -> Vec<Installed> {
    static CACHE: Mutex<Option<(Instant, Vec<Installed>)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap();
    if let Some((at, games)) = cache.as_ref() {
        if at.elapsed() < Duration::from_secs(60) {
            return games.clone();
        }
    }
    let sources = sources();
    let mut games = Vec::new();
    if let Some(root) = &sources.steam {
        steam(root, &mut games);
    }
    if let Some(manifests) = &sources.epic {
        epic(manifests, &mut games);
    }
    for folder in &sources.xbox {
        xbox(folder, &mut games);
    }
    for folder in &sources.folders {
        each_folder(folder, &mut games);
    }
    games.extend(sources.records);
    games.retain(|game| !too_broad(&game.dir));
    *cache = Some((Instant::now(), games.clone()));
    games
}

/// Both systems ignore case in file names by default.
fn comparable(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_lowercase()
}

/// The installed game that the program at `exe` belongs to.
pub(crate) fn owner(exe: &Path, games: &[Installed]) -> Option<Game> {
    let exe = comparable(exe);
    games.iter().find_map(|game| {
        let dir = comparable(&game.dir);
        let dir = dir.trim_end_matches('/');
        exe.strip_prefix(dir)
            .is_some_and(|rest| rest.starts_with('/'))
            .then(|| Game {
                id: dir.to_string(),
                name: game.name.clone(),
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_games_are_read_and_tools_are_left_out() {
        let manifest = |id: &str, name: &str| {
            format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{id}\"\n\t\"name\"\t\t\"{name}\"\n\t\"installdir\"\t\t\"Folder\"\n}}")
        };
        let library = Path::new("/lib");
        let game = steam_game(&manifest("10", "Example Game"), library).unwrap();
        assert_eq!(game.name, "Example Game");
        assert_eq!(game.dir, Path::new("/lib/steamapps/common/Folder"));
        assert_eq!(
            steam_game(&manifest("431960", "Wallpaper Engine"), library),
            None
        );
        assert_eq!(steam_game(&manifest("1", "Proton 9.0"), library), None);
    }

    #[test]
    fn only_epic_games_count() {
        let record = |category: &str| {
            format!(
                r#"{{"DisplayName":"Sample","InstallLocation":"D:\\Epic\\Sample","AppCategories":["{category}"]}}"#
            )
        };
        assert_eq!(epic_game(&record("games")).unwrap().name, "Sample");
        assert_eq!(epic_game(&record("software")), None);
    }

    #[test]
    fn publishers_entries_are_games_and_their_launchers_are_not() {
        let entry = |name, publisher| uninstall_entry(name, publisher, r"D:\Games\Sample\");
        assert_eq!(
            entry("Sample", "Ubisoft").unwrap().dir,
            Path::new(r"D:\Games\Sample")
        );
        assert_eq!(entry("Ubisoft Connect", "Ubisoft"), None);
        assert_eq!(entry("Riot Vanguard", "Riot Games, Inc."), None);
        assert_eq!(entry("Editor", "Example Software"), None);
    }

    #[test]
    fn a_whole_drive_or_program_folder_is_never_a_game() {
        for dir in [
            r"C:\",
            r"C:\Program Files",
            r"C:\Program Files (x86)",
            r"D:\Games",
            "/Applications",
        ] {
            assert!(too_broad(Path::new(dir)), "{dir}");
        }
        assert!(!too_broad(Path::new(r"D:\Diablo IV")));
    }

    #[test]
    fn a_program_belongs_to_the_game_folder_around_it() {
        let games = [Installed {
            dir: PathBuf::from(r"D:\Steam\common\Game"),
            name: "Game".into(),
        }];
        let found = owner(Path::new(r"d:\steam\common\game\bin\x.exe"), &games);
        assert_eq!(found.unwrap().name, "Game");
        assert_eq!(
            owner(Path::new(r"D:\Steam\common\GameTool\x.exe"), &games),
            None
        );
    }
}
