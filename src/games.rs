//! Notices running games, and decides which profile applies.
use crate::hw::Profile;
use crate::kinds::{Kind, classify, covers, is_folder};
use crate::procs::{self, Proc, data_file};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Games {
    /// Programs and folders, and whether they are switched on.
    pub list: BTreeMap<String, bool>,
    /// Processes already looked at, and those of them that are games.
    seen: BTreeSet<u32>,
    hits: BTreeMap<u32, String>,
}

/// A folder may also hold launchers and tools such as Wallpaper Engine, which run all the time.
fn is_game(entry: &str, p: &Proc) -> bool { covers(entry, p) && (!is_folder(entry) || classify(&p.name, false) != Kind::Safe) }

impl Games {
    pub fn load() -> Self { Self { list: parse(&std::fs::read_to_string(data_file("spiele.txt")).unwrap_or_default()), ..Default::default() } }

    /// Saves the list and looks at all processes again with it.
    pub fn save(&mut self) -> std::io::Result<()> {
        (self.seen, self.hits) = Default::default();
        procs::save("spiele.txt", &self.list.iter().map(|(e, on)| format!("{}|{e}\n", if *on { "an" } else { "aus" })).collect::<String>())
    }

    pub fn any(&self) -> bool { self.list.values().any(|on| *on) }

    /// The name of a running game. Only processes that are new since the last call cost anything.
    pub fn poll(&mut self) -> Option<&str> {
        let now: BTreeMap<u32, String> = procs::names().into_iter().collect();
        self.seen.retain(|pid| now.contains_key(pid));
        self.hits.retain(|pid, _| now.contains_key(pid));
        let folders = self.list.iter().any(|(e, on)| *on && is_folder(e));
        for (pid, name) in now {
            if !self.seen.insert(pid) { continue; }
            let path = if folders { procs::path_of(pid) } else { String::new() };
            let p = Proc { pid, parent: 0, name, path, handles: 0, service: None };
            if self.list.iter().any(|(e, on)| *on && is_game(e, &p)) { self.hits.insert(pid, p.name); }
        }
        self.hits.values().next().map(String::as_str)
    }

    pub fn pids(&self) -> BTreeSet<u32> { self.hits.keys().copied().collect() }
}

fn parse(text: &str) -> BTreeMap<String, bool> {
    text.lines().filter_map(|l| l.split_once('|')).filter(|(_, e)| !e.is_empty()).map(|(on, e)| (e.into(), on == "an")).collect()
}

/// While a game runs this file exists, so a crash or restart does not leave the laptop on Boost.
/// It says whether the game mode has switched lean mode on.
pub fn load_active() -> Option<bool> { std::fs::read_to_string(data_file("spiel.txt")).ok().map(|t| t.trim() == "schlank") }
pub fn save_active(active: Option<bool>) -> std::io::Result<()> {
    match active {
        Some(lean) => procs::save("spiel.txt", if lean { "schlank" } else { "nur profil" }),
        None if load_active().is_some() => std::fs::remove_file(data_file("spiel.txt")),
        None => Ok(()),
    }
}

/// A game wins over the battery, the battery over the profile the user chose.
pub fn target(game: bool, battery: bool, chosen: Option<Profile>) -> Option<Profile> {
    if game { Some(Profile::Boost) } else if battery { Some(Profile::Quiet) } else { chosen }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_then_battery_then_choice() {
        assert_eq!(target(true, true, Some(Profile::Normal)), Some(Profile::Boost));
        assert_eq!(target(false, true, Some(Profile::Normal)), Some(Profile::Quiet));
        assert_eq!(target(false, false, Some(Profile::Normal)), Some(Profile::Normal));
        assert_eq!(target(false, false, None), None);
    }

    #[test]
    fn launchers_in_a_game_folder_are_no_games() {
        let p = |path: &str| Proc { pid: 1, parent: 0, name: path.rsplit('\\').next().unwrap().into(), path: path.into(), handles: 0, service: None };
        assert!(is_game(r"D:\Steam\", &p(r"D:\Steam\spiel\spiel.exe")));
        assert!(!is_game(r"D:\Steam\", &p(r"D:\Steam\steam.exe")) && !is_game(r"D:\Steam\", &p(r"D:\Steam\wallpaper64.exe")));
        assert!(is_game("steam.exe", &p(r"D:\Steam\steam.exe")));
    }

    #[test]
    fn a_running_game_is_found_and_its_end_too() {
        let dir = std::env::temp_dir().join(format!("kolibrispiel{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("spiel.exe");
        std::fs::copy(r"C:\Windows\System32\PING.EXE", &exe).unwrap();
        for entry in [format!("{}\\", dir.display()), "SPIEL.exe".into()] {
            let mut g = Games { list: [(entry.clone(), true)].into(), ..Default::default() };
            assert_eq!(g.poll(), None);
            let mut child = std::process::Command::new(&exe).args(["-n", "20", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
            assert_eq!(g.poll(), Some("spiel.exe"), "{entry}");
            assert_eq!(g.pids(), [child.id()].into());
            let mut off = Games { list: [(entry, false)].into(), ..Default::default() };
            assert_eq!(off.poll(), None);
            child.kill().unwrap();
            child.wait().unwrap();
            assert_eq!(g.poll(), None);
        }
        std::fs::remove_file(exe).unwrap();
        std::fs::remove_dir(dir).unwrap();
        assert_eq!(parse("an|a.exe\naus|C:\\x\\\nkaputt\nan|\n"), [("a.exe".to_string(), true), ("C:\\x\\".to_string(), false)].into());
    }
}
