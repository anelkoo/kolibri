//! What starts with Windows. Switched off the way Task Manager does it, so both show the same.
use crate::kinds::{Kind, classify};
use crate::procs::is_protected;
use std::path::PathBuf;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::core::{HSTRING, PWSTR, Result};

#[derive(Clone, PartialEq, Debug)]
pub struct Entry {
    /// Index into the places plus the name there.
    pub id: String,
    pub name: String,
    pub on: bool,
    pub for_all: bool,
    pub kind: Kind,
}

const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\";
/// Root, key with the commands (none for the Startup folders), and where Windows notes what is switched off.
const PLACES: [(HKEY, Option<&str>, &str); 5] = [
    (HKEY_CURRENT_USER, Some(r"Software\Microsoft\Windows\CurrentVersion\Run"), "Run"),
    (HKEY_LOCAL_MACHINE, Some(r"Software\Microsoft\Windows\CurrentVersion\Run"), "Run"),
    (HKEY_LOCAL_MACHINE, Some(r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run"), "Run32"),
    (HKEY_CURRENT_USER, None, "StartupFolder"),
    (HKEY_LOCAL_MACHINE, None, "StartupFolder"),
];

fn values(root: HKEY, key: &str) -> Vec<(String, String)> {
    let mut all = Vec::new();
    unsafe {
        let mut k = HKEY::default();
        if RegOpenKeyExW(root, &HSTRING::from(key), None, KEY_READ, &mut k).is_err() { return all; }
        for i in 0.. {
            let (mut name, mut n) = (vec![0u16; 16384], 16384);
            if RegEnumValueW(k, i, Some(PWSTR(name.as_mut_ptr())), &mut n, None, None, None, None).is_err() { break; }
            let name = HSTRING::from_wide(&name[..n as usize]);
            let (mut data, mut size) = (vec![0u16; 16384], 32768);
            let command = if RegGetValueW(k, None, &name, RRF_RT_REG_SZ, None, Some(data.as_mut_ptr() as _), Some(&mut size)).is_ok() {
                String::from_utf16_lossy(&data[..(size as usize / 2).saturating_sub(1)])
            } else { String::new() };
            all.push((name.to_string_lossy(), command));
        }
        let _ = RegCloseKey(k);
    }
    all
}

fn folder(for_all: bool) -> PathBuf {
    PathBuf::from(std::env::var_os(if for_all { "ProgramData" } else { "APPDATA" }).unwrap_or_default()).join(r"Microsoft\Windows\Start Menu\Programs\Startup")
}

/// The program in a command line, with or without quotes.
fn program(command: &str) -> &str {
    let c = command.trim();
    if let Some(rest) = c.strip_prefix('"') { return rest.split('"').next().unwrap_or(rest); }
    c.to_ascii_lowercase().find(".exe").map_or(c, |i| &c[..i + 4])
}

fn is_on(root: HKEY, approved: &str, name: &str) -> bool {
    let (mut data, mut size) = ([0u8; 64], 64);
    let r = unsafe { RegGetValueW(root, &HSTRING::from(format!("{APPROVED}{approved}")), &HSTRING::from(name), RRF_RT_REG_BINARY, None, Some(data.as_mut_ptr() as _), Some(&mut size)) };
    r.is_err() || data[0] & 1 == 0
}

pub fn list() -> Vec<Entry> {
    let mut all = Vec::new();
    for (i, (root, key, approved)) in PLACES.into_iter().enumerate() {
        let for_all = root == HKEY_LOCAL_MACHINE;
        let found = match key {
            Some(key) => values(root, key),
            None => std::fs::read_dir(folder(for_all)).into_iter().flatten().flatten().map(|f| f.file_name().to_string_lossy().into_owned())
                .filter(|n| !n.eq_ignore_ascii_case("desktop.ini")).map(|n| (n.clone(), n)).collect(),
        };
        for (name, command) in found.into_iter().filter(|(n, _)| !n.is_empty()) {
            let exe = program(&command);
            let file = exe.rsplit('\\').next().unwrap_or(exe);
            // Security, sound and drivers get their own category; everything else can be switched off.
            let risky = key.is_some() && exe.contains('\\') && is_protected(&exe.replace("%windir%", r"C:\Windows").replace("%SystemRoot%", r"C:\Windows")) || classify(file, false) == Kind::Risky;
            all.push(Entry {
                id: format!("{i}|{name}"), on: is_on(root, approved, &name), for_all, kind: if risky { Kind::Risky } else { Kind::Careful },
                name: name.strip_suffix(".lnk").unwrap_or(&name).into(),
            });
        }
    }
    all.sort_by_cached_key(|e| (e.kind, e.name.to_lowercase(), e.id.clone()));
    all
}

pub fn set(id: &str, on: bool) -> Result<()> {
    let Some((place, name)) = id.split_once('|').and_then(|(i, n)| Some((PLACES.get(i.parse::<usize>().ok()?)?, n))) else { return Ok(()) };
    let mut data = [0u8; 12];
    data[0] = if on { 2 } else { 3 };
    if !on {
        let t = unsafe { GetSystemTimeAsFileTime() };
        data[4..8].copy_from_slice(&t.dwLowDateTime.to_le_bytes());
        data[8..].copy_from_slice(&t.dwHighDateTime.to_le_bytes());
    }
    unsafe { RegSetKeyValueW(place.0, &HSTRING::from(format!("{APPROVED}{}", place.2)), &HSTRING::from(name), REG_BINARY.0 as u32, Some(data.as_ptr() as _), 12).ok() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_is_taken_from_the_command() {
        assert_eq!(program(r#""C:\a b\x.exe" --y"#), r"C:\a b\x.exe");
        assert_eq!(program(r"C:\a b\X.EXE --y"), r"C:\a b\X.EXE");
        assert_eq!(program(r"%windir%\system32\Sec.exe"), r"%windir%\system32\Sec.exe");
    }

    /// Only touches a value of its own, which points to nothing.
    #[test]
    fn an_entry_is_listed_and_switched_off_and_on() {
        let name = format!("zzKolibriTest{}", std::process::id());
        let run = PLACES[0].1.unwrap();
        let command: Vec<u16> = r#""C:\gibt es nicht\x.exe" -a"#.encode_utf16().chain([0]).collect();
        unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(run), &HSTRING::from(&name), REG_SZ.0 as u32, Some(command.as_ptr() as _), command.len() as u32 * 2).ok().unwrap(); }
        let find = || list().into_iter().find(|e| e.name == name).unwrap();
        let e = find();
        let states = [true, false, true].map(|on| { if on != find().on { set(&e.id, on).unwrap(); } find().on });
        for key in [run.to_string(), format!("{APPROVED}Run")] { unsafe { let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(&name)); } }
        assert_eq!((states, e.kind, e.for_all), ([true, false, true], Kind::Careful, false));
        assert!(!list().iter().any(|e| e.name == name));
    }
}
