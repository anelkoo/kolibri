//! Process list and lean mode: closes only what the user ticked and can start it again.
use crate::kinds::{Kind, classify, covers, is_folder};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::c_void;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Security::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Services::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR, Result, w};

#[derive(Clone, Debug, PartialEq)]
pub struct Proc { pub pid: u32, pub parent: u32, pub name: String, pub path: String, pub handles: u32, pub service: Option<String> }

#[derive(Clone, Debug, PartialEq)]
pub struct Group { pub name: String, pub kind: Kind, pub count: usize, pub handles: u32 }

struct Owned(HANDLE);
impl Drop for Owned { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }

struct Service(SC_HANDLE);
impl Drop for Service { fn drop(&mut self) { unsafe { let _ = CloseServiceHandle(self.0); } } }

/// Total processes and handles, straight from the kernel counters.
pub fn totals() -> (u32, u32) {
    let mut p = PERFORMANCE_INFORMATION::default();
    unsafe { let _ = GetPerformanceInfo(&mut p, size_of::<PERFORMANCE_INFORMATION>() as u32); }
    (p.ProcessCount, p.HandleCount)
}

/// Windows itself, drivers, Defender, audio and this app can never be ticked.
/// An unreadable path means the process is protected or belongs to the system.
pub fn is_protected(path: &str) -> bool {
    let p = path.to_lowercase();
    let Some(rest) = p.get(2..) else { return true };
    rest.starts_with(r"\windows\")
        || [r"\windows defender", r"\nvidia corporation\", r"\realtek\", r"\kolibri.exe", r"\gigabyte\"].iter().any(|s| p.contains(s))
}

fn running_services() -> HashMap<u32, String> {
    let mut map = HashMap::new();
    unsafe {
        let Ok(scm) = OpenSCManagerW(None, None, SC_MANAGER_ENUMERATE_SERVICE) else { return map };
        let scm = Service(scm);
        let mut buf = vec![0u64; 32 * 1024]; // 256 KB is the documented maximum, u64 keeps it aligned
        let bytes = std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u8, buf.len() * 8);
        let (mut needed, mut count) = (0, 0);
        if EnumServicesStatusExW(scm.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_ACTIVE, Some(bytes), &mut needed, &mut count, None, None).is_ok() {
            let rows = std::slice::from_raw_parts(buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, count as usize);
            for r in rows { map.insert(r.ServiceStatusProcess.dwProcessId, r.lpServiceName.to_string().unwrap_or_default()); }
        }
    }
    map
}

fn snapshot(mut each: impl FnMut(&PROCESSENTRY32W, String)) {
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return };
        let snap = Owned(snap);
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap.0, &mut e).is_ok();
        while more {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            each(&e, String::from_utf16_lossy(&e.szExeFile[..len]));
            more = Process32NextW(snap.0, &mut e).is_ok();
        }
    }
}

pub fn names() -> Vec<(u32, String)> {
    let mut v = Vec::new();
    snapshot(|e, name| v.push((e.th32ProcessID, name)));
    v
}

/// Empty if the process is protected or already gone.
pub fn path_of(pid: u32) -> String {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let h = Owned(h);
        let (mut b, mut n) = ([0u16; 1024], 1024);
        if QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok() { String::from_utf16_lossy(&b[..n as usize]) } else { String::new() }
    }
}

/// The ticked entries without those that would close one of the processes or what started them,
/// such as the launcher of a game.
pub fn sparing(ticked: &BTreeSet<String>, procs: &[Proc], pids: &BTreeSet<u32>) -> BTreeSet<String> {
    let mut keep: Vec<&Proc> = procs.iter().filter(|p| pids.contains(&p.pid)).collect();
    let mut i = 0;
    while i < keep.len() {
        if let Some(parent) = procs.iter().find(|q| q.pid == keep[i].parent && !keep.iter().any(|k| k.pid == q.pid)) { keep.push(parent); }
        i += 1;
    }
    ticked.iter().filter(|t| !keep.iter().any(|p| covers(t, p))).cloned().collect()
}

pub fn list() -> Vec<Proc> {
    let services = running_services();
    let mut all = Vec::new();
    snapshot(|e, name| unsafe {
            let (mut path, mut handles) = (String::new(), 0);
            if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, e.th32ProcessID) {
                let h = Owned(h);
                let (mut b, mut n) = ([0u16; 1024], 1024);
                if QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok() {
                    path = String::from_utf16_lossy(&b[..n as usize]);
                }
                let _ = GetProcessHandleCount(h.0, &mut handles);
            }
            all.push(Proc {
                pid: e.th32ProcessID, parent: e.th32ParentProcessID, name,
                path, handles, service: services.get(&e.th32ProcessID).cloned(),
            });
    });
    all
}

/// Name as shown: without the extension, folders without the last backslash.
pub fn label(name: &str) -> &str {
    if let Some(folder) = name.strip_suffix('\\') { return folder; }
    let cut = name.len().saturating_sub(4);
    if name.get(cut..).is_some_and(|e| e.eq_ignore_ascii_case(".exe")) { &name[..cut] } else { name }
}

/// The programs whose shown name contains the text, upper and lower case being equal.
pub fn filter(groups: &[Group], query: &str) -> Vec<Group> {
    let q = query.trim().to_lowercase();
    groups.iter().filter(|g| label(&g.name).to_lowercase().contains(&q)).cloned().collect()
}

/// One row per program: by category, then from A to Z. Ticked programs stay listed when they are not
/// running. What an own entry covers is only counted there.
pub fn groups(procs: &[Proc], ticked: &BTreeSet<String>, own: &BTreeSet<String>) -> Vec<Group> {
    let mut m: BTreeMap<&str, Group> = BTreeMap::new();
    let new = |name: &str, kind| Group { name: name.into(), kind, count: 0, handles: 0 };
    for o in own { m.insert(o, new(o, Kind::Own)); }
    for t in ticked { m.entry(t).or_insert_with(|| new(t, classify(t, false))); }
    for p in procs.iter().filter(|p| !is_protected(&p.path)) {
        let entry = own.iter().filter(|o| covers(o, p)).min_by_key(|o| is_folder(o));
        let g = m.entry(entry.map_or(p.name.as_str(), |o| o)).or_insert_with(|| new(&p.name, Kind::Safe));
        if g.kind != Kind::Own { g.kind = classify(&p.name, p.service.is_some()); }
        g.count += 1;
        g.handles += p.handles;
    }
    let mut v: Vec<_> = m.into_values().collect();
    v.sort_by_cached_key(|g| (g.kind, label(&g.name).to_lowercase(), g.name.clone()));
    v
}

/// The ticked processes, and which of them have to be started again (not the children they spawn themselves).
pub fn select<'a>(procs: &'a [Proc], ticked: &BTreeSet<String>) -> (Vec<&'a Proc>, Vec<&'a Proc>) {
    let hit: Vec<_> = procs.iter().filter(|p| ticked.iter().any(|t| covers(t, p)) && !is_protected(&p.path)).collect();
    let roots = hit.iter().copied().filter(|p| p.service.is_none() && !started_by_app(procs, p)).collect();
    (hit, roots)
}

/// True if a program that is still running started this one, directly or through cmd.exe and the like.
/// Such helpers are the job of that program; started on their own they would only leave empty consoles.
fn started_by_app(procs: &[Proc], p: &Proc) -> bool {
    let mut parent = p.parent;
    for _ in 0..32 {
        if parent == std::process::id() { return false; }
        match procs.iter().find(|q| q.pid == parent) {
            Some(q) if !is_protected(&q.path) => return true,
            Some(q) if q.parent != parent => parent = q.parent,
            _ => return false,
        }
    }
    false
}

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    fn NtQueryInformationProcess(h: HANDLE, class: i32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
}

/// Some programs are started with arguments only, so the program itself is put in front.
fn startable(line: &str, path: &str) -> String {
    let line = line.trim();
    let first = line.strip_prefix('"').map_or_else(|| line.to_lowercase(), |l| l.split('"').next().unwrap_or("").to_lowercase());
    let file = path.rsplit('\\').next().unwrap_or(path).to_lowercase();
    if first.contains(label(&file)) { line.into() } else { format!("\"{path}\" {line}").trim_end().into() }
}

fn command_line(p: &Proc) -> String {
    const PROCESS_COMMAND_LINE_INFORMATION: i32 = 60;
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, p.pid) {
            let h = Owned(h);
            let mut buf = vec![0u64; 9000]; // a command line is at most 32,767 characters
            let mut n = 0;
            if NtQueryInformationProcess(h.0, PROCESS_COMMAND_LINE_INFORMATION, buf.as_mut_ptr() as _, (buf.len() * 8) as u32, &mut n) >= 0 {
                let s = &*(buf.as_ptr() as *const UNICODE_STRING);
                let text = String::from_utf16_lossy(std::slice::from_raw_parts(s.Buffer.0, s.Length as usize / 2));
                return startable(&text.replace(['\r', '\n'], " "), &p.path);
            }
        }
    }
    format!("\"{}\"", p.path)
}

unsafe extern "system" fn close_window(hwnd: HWND, pids: LPARAM) -> BOOL {
    unsafe {
        let pids = &*(pids.0 as *const BTreeSet<u32>);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pids.contains(&pid) && IsWindowVisible(hwnd).as_bool() { let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); }
    }
    BOOL(1)
}

unsafe extern "system" fn note_visible(hwnd: HWND, found: LPARAM) -> BOOL {
    unsafe {
        let found = &mut *(found.0 as *mut BTreeSet<u32>);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if IsWindowVisible(hwnd).as_bool() { found.insert(pid); }
    }
    BOOL(1)
}

pub fn data_file(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into())).join("Kolibri").join(name)
}

pub fn save(name: &str, text: &str) -> std::io::Result<()> {
    let file = data_file(name);
    std::fs::create_dir_all(file.parent().unwrap())?;
    std::fs::write(file, text)
}

pub fn load_ticked() -> BTreeSet<String> {
    std::fs::read_to_string(data_file("liste.txt")).unwrap_or_default().lines().filter(|l| !l.is_empty()).map(String::from).collect()
}
pub fn save_ticked(t: &BTreeSet<String>) -> std::io::Result<()> {
    save("liste.txt", &t.iter().map(|s| format!("{s}\n")).collect::<String>())
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode { Off, Lean, Ultra }

/// The mode lives in the list of closed programs, so it also survives a crash or restart.
pub fn mode() -> Mode {
    match std::fs::read_to_string(data_file("beendet.txt")) {
        Err(_) => Mode::Off,
        Ok(t) if t.lines().next() == Some("ultra") => Mode::Ultra,
        Ok(_) => Mode::Lean,
    }
}

pub fn parse_stopped(text: &str) -> Vec<(bool, &str)> {
    text.lines().filter_map(|l| l.strip_prefix("dienst|").map(|s| (true, s)).or_else(|| l.strip_prefix("app|").map(|s| (false, s)))).collect()
}

/// New file content: the mode, everything already noted, then what is new. No entry twice.
fn merge_stopped(ultra: bool, old: &str, new: &[String]) -> String {
    let mut lines: Vec<&str> = old.lines().filter(|l| *l != "ultra").collect();
    for n in new { if !lines.contains(&n.as_str()) { lines.push(n); } }
    let mut out = String::from(if ultra { "ultra\n" } else { "" });
    for l in lines { out += l; out.push('\n'); }
    out
}

/// Turns the start block off and leaves everything closed.
pub fn ultra_to_lean() -> String {
    let old = std::fs::read_to_string(data_file("beendet.txt")).unwrap_or_default();
    match save("beendet.txt", &merge_stopped(false, &old, &[])) {
        Ok(()) => "Startsperre aufgehoben.".into(),
        Err(e) => format!("Startsperre nicht aufgehoben: {e}"),
    }
}

/// Closes the ticked programs. Returns a sentence for the user and the processes left open.
pub fn close_ticked(ticked: &BTreeSet<String>, ultra: bool) -> (String, BTreeSet<u32>) {
    let none = BTreeSet::new();
    let before = totals();
    let procs = list();
    let (hit, roots) = select(&procs, ticked);
    if hit.is_empty() && !ultra { return ("Nichts Angehaktes läuft gerade.".into(), none); }

    let services: BTreeSet<_> = hit.iter().filter_map(|p| p.service.as_deref()).collect();
    let new: Vec<String> = services.iter().map(|s| format!("dienst|{s}")).chain(roots.iter().map(|r| format!("app|{}", command_line(r)))).collect();
    let old = std::fs::read_to_string(data_file("beendet.txt")).unwrap_or_default();
    // Written before anything is closed: without it nothing could be started again.
    if let Err(e) = save("beendet.txt", &merge_stopped(ultra, &old, &new)) { return (format!("Nichts beendet, Merkliste nicht speicherbar: {e}"), none); }
    if hit.is_empty() { return ("Angehaktes kann jetzt nicht mehr starten.".into(), none); }

    let mut failed = BTreeSet::new();
    for s in &services { if let Err(e) = stop_service(s) { failed.insert(format!("{s} ({})", e.message())); } }

    let pids: BTreeSet<u32> = hit.iter().filter(|p| p.service.is_none()).map(|p| p.pid).collect();
    unsafe { let _ = EnumWindows(Some(close_window), LPARAM(&pids as *const _ as isize)); }
    let alive = |pid: &u32| procs_still(&procs, *pid);
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until && pids.iter().any(alive) { std::thread::sleep(Duration::from_millis(100)); }

    // A window that is still open probably asks about unsaved work, so that program is left alone.
    let mut visible: BTreeSet<u32> = BTreeSet::new();
    unsafe { let _ = EnumWindows(Some(note_visible), LPARAM(&mut visible as *mut _ as isize)); }
    let open: BTreeSet<_> = hit.iter().filter(|p| visible.contains(&p.pid)).map(|p| p.name.as_str()).collect();
    for p in hit.iter().filter(|p| pids.contains(&p.pid) && !open.contains(p.name.as_str())) {
        if alive(&p.pid) && !terminate(p) { failed.insert(p.name.clone()); }
    }
    std::thread::sleep(Duration::from_millis(500));
    let after = totals();
    let spared = hit.iter().filter(|p| open.contains(p.name.as_str())).map(|p| p.pid).collect();
    let mut msg = format!("{} Prozesse und {} Handles weniger.", before.0.saturating_sub(after.0), thousands(before.1.saturating_sub(after.1)));
    if !open.is_empty() { msg += &format!(" Noch offen, bitte selbst schließen: {}.", open.into_iter().collect::<Vec<_>>().join(", ")); }
    if !failed.is_empty() { msg += &format!(" Nicht beendet: {}.", failed.into_iter().collect::<Vec<_>>().join(", ")); }
    (msg, spared)
}

/// Start block: ends ticked programs that appeared since the last look. `spared` are the ones
/// the user still has to close, they may hold unsaved work.
/// shortcut: a program runs up to a second before it is ended, use a driver if that ever matters.
/// `seen` are processes already found not to be in a ticked folder.
pub fn enforce(ticked: &BTreeSet<String>, spared: &mut BTreeSet<u32>, seen: &mut BTreeSet<u32>) -> BTreeSet<String> {
    let mut ended = BTreeSet::new();
    let now: BTreeMap<u32, String> = names().into_iter().collect();
    for known in [&mut *spared, &mut *seen] { known.retain(|pid| now.contains_key(pid)); }
    let folders = ticked.iter().any(|t| is_folder(t));
    let suspect = |(pid, name): (&u32, &String)| !spared.contains(pid) && (folders && !seen.contains(pid) || ticked.contains(name));
    if !now.iter().any(suspect) { return ended; }
    // Only now the slower look at paths and services, so an idle check stays cheap.
    let procs = list();
    let hit = select(&procs, ticked).0;
    seen.extend(procs.iter().map(|p| p.pid).filter(|pid| !hit.iter().any(|h| h.pid == *pid)));
    for p in hit.into_iter().filter(|p| !spared.contains(&p.pid)) {
        let ok = match &p.service { Some(s) => stop_service(s).is_ok(), None => terminate(p) };
        if ok { ended.insert(p.name.clone()); }
    }
    ended
}

/// True while the pid still belongs to the same program; pids get reused.
fn procs_still(before: &[Proc], pid: u32) -> bool {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid) else { return false };
        let h = Owned(h);
        if WaitForSingleObject(h.0, 0) == WAIT_OBJECT_0 { return false; }
        let (mut b, mut n) = ([0u16; 1024], 1024);
        QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok()
            && before.iter().any(|p| p.pid == pid && p.path == String::from_utf16_lossy(&b[..n as usize]))
    }
}

fn terminate(p: &Proc) -> bool {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, p.pid) else { return false };
        let h = Owned(h);
        TerminateProcess(h.0, 0).is_ok()
    }
}

fn stop_service(name: &str) -> Result<()> {
    unsafe {
        let scm = Service(OpenSCManagerW(None, None, SC_MANAGER_CONNECT)?);
        let s = Service(OpenServiceW(scm.0, &HSTRING::from(name), SERVICE_STOP)?);
        ControlService(s.0, SERVICE_CONTROL_STOP, &mut SERVICE_STATUS::default())
    }
}

fn start_service(name: &str) -> Result<()> {
    unsafe {
        let scm = Service(OpenSCManagerW(None, None, SC_MANAGER_CONNECT)?);
        let s = Service(OpenServiceW(scm.0, &HSTRING::from(name), SERVICE_START)?);
        match StartServiceW(s.0, None) {
            Err(e) if e.code() == ERROR_SERVICE_ALREADY_RUNNING.to_hresult() => Ok(()),
            r => r,
        }
    }
}

/// Starts a program with the rights of the desktop user. This app is elevated, its children must not be.
fn start_as_user(command: &str) -> Result<()> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid));
        let shell = Owned(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?);
        let mut t = HANDLE::default();
        OpenProcessToken(shell.0, TOKEN_DUPLICATE, &mut t)?;
        let t = Owned(t);
        let mut primary = HANDLE::default();
        DuplicateTokenEx(t.0, TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT | TOKEN_ADJUST_SESSIONID,
            None, SecurityImpersonation, TokenPrimary, &mut primary)?;
        let primary = Owned(primary);
        let mut line: Vec<u16> = command.encode_utf16().chain([0]).collect();
        let mut desktop: Vec<u16> = "winsta0\\default\0".encode_utf16().collect();
        let si = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, lpDesktop: PWSTR(desktop.as_mut_ptr()), ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        CreateProcessWithTokenW(primary.0, LOGON_WITH_PROFILE, PCWSTR::null(), Some(PWSTR(line.as_mut_ptr())), PROCESS_CREATION_FLAGS(0), None, w!("C:\\"), &si, &mut pi)?;
        drop((Owned(pi.hProcess), Owned(pi.hThread)));
        Ok(())
    }
}

/// Starts everything again that lean mode closed and names what did not start.
pub fn lean_off() -> String {
    let file = data_file("beendet.txt");
    let text = match std::fs::read_to_string(&file) { Ok(t) => t, Err(e) => return format!("Merkliste nicht lesbar: {e}") };
    let running: BTreeSet<String> = list().iter().filter(|p| p.service.is_none()).map(command_line).collect();
    let (mut ok, mut failed) = (0, Vec::new());
    for (is_service, what) in parse_stopped(&text) {
        if !is_service && running.contains(what) { continue; }
        match if is_service { start_service(what) } else { start_as_user(what) } {
            Ok(()) => ok += 1,
            Err(e) => failed.push(format!("{} ({})", what.chars().take(60).collect::<String>(), e.message())),
        }
    }
    let _ = std::fs::remove_file(&file);
    if failed.is_empty() { format!("{ok} Programme wieder gestartet.") } else { format!("{ok} gestartet. Bitte selbst starten: {}", failed.join(", ")) }
}

const GCC: &str = r"C:\Program Files\GIGABYTE\Control Center\GCC.exe";

/// Closes Gigabyte Control Center. True if it was running, so it can be started again on exit.
pub fn close_gcc() -> bool {
    list().iter().filter(|p| p.path.eq_ignore_ascii_case(GCC)).filter(|p| terminate(p)).count() > 0
}

/// Uses the task GCC installed for itself, which already has the right privileges.
pub fn start_gcc() {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new(r"C:\Windows\System32\schtasks.exe").args(["/run", "/tn", "GCC"]).creation_flags(CREATE_NO_WINDOW.0).status();
}

pub fn thousands(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 { out.push('.'); }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, parent: u32, name: &str, path: &str, service: Option<&str>) -> Proc {
        Proc { pid, parent, name: name.into(), path: path.into(), handles: 10, service: service.map(String::from) }
    }

    #[test]
    fn system_and_drivers_are_protected() {
        for path in ["", r"C:\Windows\explorer.exe", r"c:\windows\System32\DriverStore\x\RtkAudUService64.exe",
            r"C:\ProgramData\Microsoft\Windows Defender\Platform\MsMpEng.exe", r"C:\Program Files\NVIDIA Corporation\NvContainer\nvcontainer.exe",
            r"C:\Program Files\Kolibri\kolibri.exe"] { assert!(is_protected(path), "{path}"); }
        assert!(!is_protected(r"C:\Users\a\AppData\Local\Discord\Discord.exe"));
    }

    #[test]
    fn ticking_a_protected_name_selects_nothing() {
        let all = [p(1, 0, "explorer.exe", r"C:\Windows\explorer.exe", None)];
        assert!(select(&all, &["explorer.exe".to_string()].into()).0.is_empty());
    }

    #[test]
    fn only_roots_are_restarted_and_services_separately() {
        let all = [p(5, 1, "D.exe", r"C:\D.exe", None), p(6, 5, "D.exe", r"C:\D.exe", None),
            p(7, 2, "S.exe", r"C:\S.exe", Some("svc")), p(8, 0, "other.exe", r"C:\other.exe", None)];
        let t = ["D.exe".to_string(), "S.exe".to_string()].into();
        let (hit, roots) = select(&all, &t);
        assert_eq!(hit.iter().map(|p| p.pid).collect::<Vec<_>>(), [5, 6, 7]);
        assert_eq!(roots.iter().map(|p| p.pid).collect::<Vec<_>>(), [5]);
    }

    #[test]
    fn a_game_and_its_launcher_are_spared() {
        let all = [p(1, 0, "Steam.exe", r"C:\S\Steam.exe", None), p(2, 1, "spiel.exe", r"C:\S\g\spiel.exe", None), p(3, 0, "Discord.exe", r"C:\D\Discord.exe", None)];
        let t: BTreeSet<String> = ["Steam.exe", "Discord.exe", r"C:\S\"].map(String::from).into();
        assert_eq!(sparing(&t, &all, &[2].into()), ["Discord.exe".to_string()].into());
        assert_eq!(sparing(&t, &all, &BTreeSet::new()), t);
    }

    #[test]
    fn helpers_of_a_running_app_are_not_restarted() {
        let all = [p(1, 0, "explorer.exe", r"C:\Windows\explorer.exe", None), p(2, 1, "claude.exe", r"C:\c\claude.exe", None),
            p(3, 2, "cmd.exe", r"C:\Windows\System32\cmd.exe", None), p(4, 3, "node.exe", r"C:\n\node.exe", None)];
        assert!(select(&all, &["node.exe".to_string()].into()).1.is_empty());
        assert_eq!(select(&all, &["claude.exe".to_string()].into()).1.len(), 1);
    }

    #[test]
    fn ticked_programs_stay_listed_when_closed() {
        let g = groups(&[], &["Weg.exe".to_string()].into(), &BTreeSet::new());
        assert_eq!(g, [Group { name: "Weg.exe".into(), kind: Kind::Careful, count: 0, handles: 0 }]);
    }

    #[test]
    fn programs_are_sorted_and_found_by_name() {
        let all: Vec<_> = ["node.exe", "Discord.exe", "WINWORD.EXE", "claude.exe", "Docker Desktop.exe"].iter().enumerate()
            .map(|(i, n)| p(i as u32 + 10, 0, n, &format!(r"C:\x\{n}"), None)).collect();
        let g = groups(&all, &BTreeSet::new(), &BTreeSet::new());
        let names = |g: &[Group]| g.iter().map(|g| label(&g.name).to_string()).collect::<Vec<_>>();
        assert_eq!(names(&g), ["Discord", "claude", "node", "WINWORD", "Docker Desktop"]);
        assert_eq!(names(&filter(&g, " DO")), ["Docker Desktop"]);
        assert_eq!(names(&filter(&g, "d")), ["Discord", "claude", "node", "WINWORD", "Docker Desktop"]);
        // An own folder takes over what lies in it, an own program goes before a folder.
        let own: BTreeSet<_> = [r"C:\x\".to_string(), "node.exe".to_string()].into();
        let o = groups(&all, &BTreeSet::new(), &own);
        assert_eq!(o.iter().map(|g| (g.name.as_str(), g.kind, g.count)).collect::<Vec<_>>(), [(r"C:\x\", Kind::Own, 4), ("node.exe", Kind::Own, 1)]);
        assert_eq!(names(&filter(&g, "cord")), ["Discord"]);
        assert!(filter(&g, "exe").is_empty());
        assert_eq!(filter(&g, "").len(), 5);
    }

    #[test]
    fn command_lines_without_the_program_get_it() {
        let path = r"C:\a b\TabTip.exe";
        assert_eq!(startable("/QuitInfo:1;2;  ", path), r#""C:\a b\TabTip.exe" /QuitInfo:1;2;"#);
        assert_eq!(startable("", path), r#""C:\a b\TabTip.exe""#);
        for ok in [r#""C:\a b\TabTip.exe" -x"#, "tabtip -x", r"C:\a b\TabTip.exe -x"] { assert_eq!(startable(ok, path), ok); }
    }

    #[test]
    fn stopped_file_is_parsed() {
        assert_eq!(parse_stopped("dienst|abc\napp|\"C:\\a b.exe\" --x|y\nquatsch\n"), [(true, "abc"), (false, "\"C:\\a b.exe\" --x|y")]);
    }

    #[test]
    fn closed_programs_are_noted_once_and_the_mode_first() {
        let t = merge_stopped(true, "app|a\n", &["app|a".into(), "dienst|b".into()]);
        assert_eq!(t, "ultra\napp|a\ndienst|b\n");
        assert_eq!(merge_stopped(false, &t, &[]), "app|a\ndienst|b\n");
    }

    #[test]
    fn block_ends_new_processes_but_not_spared_ones() {
        let exe = std::env::temp_dir().join(format!("kolibrisperre{}.exe", std::process::id()));
        std::fs::copy(r"C:\Windows\System32\PING.EXE", &exe).unwrap();
        let ticked: BTreeSet<_> = [exe.file_name().unwrap().to_string_lossy().into_owned()].into();
        let mut child = std::process::Command::new(&exe).args(["-n", "20", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let mut spared: BTreeSet<_> = [child.id()].into();
        assert!(enforce(&ticked, &mut spared, &mut BTreeSet::new()).is_empty());
        assert!(child.try_wait().unwrap().is_none());
        assert_eq!(enforce(&ticked, &mut BTreeSet::new(), &mut BTreeSet::new()), ticked);
        child.wait().unwrap();
        assert!(enforce(&ticked, &mut spared, &mut BTreeSet::new()).is_empty() && spared.is_empty());
        // The same with a folder: the first look remembers all others, a new start is still found.
        let dir = std::env::temp_dir().join(format!("kolibriordner{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let inside = dir.join("innen.exe");
        std::fs::copy(&exe, &inside).unwrap();
        let folder: BTreeSet<_> = [format!("{}\\", dir.display())].into();
        let mut seen = BTreeSet::new();
        assert!(enforce(&folder, &mut spared, &mut seen).is_empty() && seen.contains(&std::process::id()));
        let mut child = std::process::Command::new(&inside).args(["-n", "20", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        assert_eq!(enforce(&folder, &mut spared, &mut seen), ["innen.exe".to_string()].into());
        child.wait().unwrap();
        std::fs::remove_file(inside).unwrap();
        std::fs::remove_dir(dir).unwrap();
        std::fs::remove_file(exe).unwrap();
    }

    #[test]
    fn thousands_are_grouped() {
        assert_eq!(thousands(119594), "119.594");
        assert_eq!(thousands(7), "7");
    }

    /// Uses a real dummy process, never one of the user's.
    #[test]
    fn terminate_closes_a_dummy_and_command_line_is_read() {
        let mut child = std::process::Command::new("ping").args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let all = list();
        let me = all.iter().find(|p| p.pid == child.id()).unwrap();
        assert!(command_line(me).contains("127.0.0.1"));
        assert!(procs_still(&all, me.pid));
        assert!(terminate(me));
        child.wait().unwrap();
        assert!(!procs_still(&all, me.pid));
    }

    /// Whole round trip with a dummy program. Needs admin rights: cargo test -- --ignored
    #[test]
    #[ignore]
    fn lean_mode_closes_and_restarts_a_dummy_without_admin_rights() {
        assert_eq!(mode(), Mode::Off, "lean mode is in use");
        let exe = std::env::temp_dir().join("kolibritest.exe");
        std::fs::copy(r"C:\Windows\System32\PING.EXE", &exe).unwrap();
        let find = || list().into_iter().find(|p| p.name == "kolibritest.exe");
        let mut child = std::process::Command::new(&exe).args(["-n", "20", "127.0.0.1"]).spawn().unwrap();
        let ticked: BTreeSet<_> = ["kolibritest.exe".to_string()].into();
        let (on, mut spared) = close_ticked(&ticked, true);
        child.wait().unwrap();
        assert!(find().is_none() && mode() == Mode::Ultra, "{on}");
        // Blocked while ticked, allowed again without the tick.
        let start = || std::process::Command::new(&exe).args(["-n", "20", "127.0.0.1"]).spawn().unwrap();
        let mut blocked = start();
        assert!(enforce(&ticked, &mut spared, &mut BTreeSet::new()).contains("kolibritest.exe"));
        blocked.wait().unwrap();
        let mut allowed = start();
        assert!(enforce(&BTreeSet::new(), &mut spared, &mut BTreeSet::new()).is_empty() && find().is_some());
        allowed.kill().unwrap();
        allowed.wait().unwrap();
        ultra_to_lean();
        assert_eq!(mode(), Mode::Lean);
        let off = lean_off();
        std::thread::sleep(Duration::from_millis(500));
        let again = find().expect(&off);
        assert!(command_line(&again).contains("-n 20 127.0.0.1"));
        assert_eq!(mode(), Mode::Off);
        assert!(!elevated(&again), "restarted program must not be elevated");
        assert!(terminate(&again));
        std::thread::sleep(Duration::from_millis(300));
        std::fs::remove_file(exe).unwrap();
    }

    fn elevated(p: &Proc) -> bool {
        unsafe {
            let h = Owned(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, p.pid).unwrap());
            let mut t = HANDLE::default();
            OpenProcessToken(h.0, TOKEN_QUERY, &mut t).unwrap();
            let t = Owned(t);
            let (mut e, mut n) = (TOKEN_ELEVATION::default(), 0);
            GetTokenInformation(t.0, TokenElevation, Some(&mut e as *mut _ as _), size_of::<TOKEN_ELEVATION>() as u32, &mut n).unwrap();
            e.TokenIsElevated != 0
        }
    }
}
