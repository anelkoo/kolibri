//! How risky it is to close a program, and the entries the user added.
use crate::procs::{self, Proc, is_protected, label};
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Kind { Own, Safe, Careful, Risky }

impl Kind {
    pub fn title(self) -> &'static str {
        match self {
            Kind::Own => "Eigene",
            Kind::Safe => "Unbedenklich",
            Kind::Careful => "Mit Vorsicht",
            Kind::Risky => "Nicht empfohlen",
        }
    }
    pub fn note(self) -> &'static str {
        match self {
            Kind::Own => "selbst hinzugefügt",
            Kind::Safe => "Starter, Updater, Statistik",
            Kind::Careful => "vorher Arbeit speichern",
            Kind::Risky => "kann Funktionen stören",
        }
    }
}

/// Launchers, helpers and statistics that nothing else depends on.
const SAFE: &[&str] = &[
    "applemobiledeviceservice", "battle.net", "collector_service", "discord", "discordsystemhelper", "dsaservice", "dsatray", "eadesktop",
    "epicgameslauncher", "epicwebhelper", "esrv", "esrv_svc", "everything", "galaxyclient", "ituneshelper", "maintenanceservice", "medal",
    "medalencoder", "ollama", "ollama app", "presentmonservice", "spotify", "standardcollector.service", "steam", "steamservice",
    "steamwebhelper", "sursvc", "translucenttb", "ubisoftconnect", "upc", "vctip", "wallpaper32", "wallpaper64", "widgets", "widgetservice",
];
const SAFE_PARTS: &[&str] = &["update", "telemetry", "crashhelper", "crashpad", "crashreport"];

/// Security, connections, input and drivers. Services that are not known are treated the same way.
const RISKY_PARTS: &[&str] = &[
    "service", "svc", "vpn", "wireguard", "mbam", "malwarebytes", "antivirus", "keepass", "bitwarden", "1password", "docker", "wsl", "sqlservr",
    "mongod", "gameinput", "intelgraphics", "tabtip", "thunderbolt",
];

pub fn classify(name: &str, is_service: bool) -> Kind {
    let n = label(name).to_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|p| n.contains(p));
    if SAFE.contains(&n.as_str()) || has(SAFE_PARTS) { Kind::Safe } else if is_service || has(RISKY_PARTS) { Kind::Risky } else { Kind::Careful }
}

/// Folders are entries that end in a backslash, everything else is the name of a program.
pub fn is_folder(entry: &str) -> bool { entry.ends_with('\\') }

pub fn covers(entry: &str, p: &Proc) -> bool {
    if is_folder(entry) { p.path.to_lowercase().starts_with(&entry.to_lowercase()) } else { entry.eq_ignore_ascii_case(&p.name) }
}

/// Turns a chosen file or folder into an entry, or says why it cannot be one.
pub fn entry_for(path: &str, folder: bool) -> Result<String, &'static str> {
    if !folder {
        if is_protected(path) { return Err("Dieses Programm gehört zu Windows, zu einem Treiber oder zu Kolibri und bleibt geschützt."); }
        let name = path.rsplit('\\').next().unwrap_or(path);
        return if label(name).len() < name.len() { Ok(name.into()) } else { Err("Bitte eine EXE-Datei wählen.") };
    }
    let entry = format!("{}\\", path.trim_end_matches('\\'));
    let low = entry.to_lowercase();
    // A folder that holds Windows, all programs or the whole user profile would end nearly everything.
    let too_big = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "ProgramData", "USERPROFILE", "LOCALAPPDATA", "APPDATA"].iter()
        .filter_map(|v| std::env::var(v).ok()).any(|v| format!("{}\\", v.to_lowercase()).starts_with(&low));
    if too_big { return Err("Dieser Ordner enthält zu viel. Bitte einen Unterordner wählen."); }
    if is_protected(&format!("{entry}x.exe")) { return Err("Dieser Ordner ist geschützt."); }
    Ok(entry)
}

pub fn load_own() -> BTreeSet<String> {
    std::fs::read_to_string(procs::data_file("eigene.txt")).unwrap_or_default().lines().filter(|l| !l.is_empty()).map(String::from).collect()
}
pub fn save_own(own: &BTreeSet<String>) -> std::io::Result<()> {
    procs::save("eigene.txt", &own.iter().map(|s| format!("{s}\n")).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_put_in_the_right_category() {
        for n in ["Discord.exe", "MicrosoftEdgeUpdate.exe", "telemetry_agent.exe", "VCTIP.EXE", "collector_service.exe"] { assert_eq!(classify(n, true), Kind::Safe, "{n}"); }
        for n in ["firefox.exe", "node.exe", "WINWORD.EXE", "unbekannt.exe"] { assert_eq!(classify(n, false), Kind::Careful, "{n}"); }
        for n in ["wslservice.exe", "ProtonVPN.Client.exe", "MBAMService.exe", "TabTip.exe", "cowork-svc.exe"] { assert_eq!(classify(n, false), Kind::Risky, "{n}"); }
        assert_eq!(classify("unbekannt.exe", true), Kind::Risky);
    }

    #[test]
    fn a_folder_covers_everything_below_it_and_nothing_beside_it() {
        let p = |path: &str| Proc { pid: 1, parent: 0, name: path.rsplit('\\').next().unwrap().into(), path: path.into(), handles: 0, service: None };
        assert!(covers(r"C:\Spiele\", &p(r"c:\spiele\a\b.exe")));
        assert!(!covers(r"C:\Spiele\", &p(r"C:\Spiele2\b.exe")));
        assert!(covers("B.EXE", &p(r"D:\x\b.exe")) && !covers("b.exe", &p(r"D:\x\bb.exe")));
    }

    #[test]
    fn dangerous_choices_are_refused() {
        for f in [r"C:\", r"C:\Windows", r"C:\Windows\System32", r"C:\Program Files", r"C:\Program Files (x86)", r"C:\Users", r"C:\ProgramData"] { assert!(entry_for(f, true).is_err(), "{f}"); }
        assert_eq!(entry_for(r"C:\Program Files\Spiel", true).unwrap(), r"C:\Program Files\Spiel\");
        assert_eq!(entry_for(r"D:\Tools\x.exe", false).unwrap(), "x.exe");
        assert!(entry_for(r"C:\Windows\explorer.exe", false).is_err() && entry_for(r"D:\a.txt", false).is_err());
    }
}
