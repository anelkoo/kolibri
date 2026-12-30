#![windows_subsystem = "windows"]
mod autostart;
mod curve;
mod games;
mod hw;
mod kinds;
mod procs;
mod ui;

use hw::{Fan, Gigabyte, Profile, Status};
use kinds::Kind;
use procs::{Group, Mode};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

const WM_TRAY: u32 = WM_APP + 1;
const WM_LEAN_DONE: u32 = WM_APP + 2;
const WM_PICKED: u32 = WM_APP + 3;
const WM_FOLD: u32 = WM_APP + 4;
const TIMER_STATUS: usize = 1;
const TIMER_FAN_GUARD: usize = 2;
const TIMER_BLOCK: usize = 3;
const TIMER_SETTLE: usize = 4;
const TIMER_GAME: usize = 5;

const QUIET: i32 = 10; const NORMAL: i32 = 11; const BOOST: i32 = 12;
const FAN_AUTO: i32 = 20; const FAN_FIXED: i32 = 21; const FAN_MAX: i32 = 22; const FAN_SLIDER: i32 = 23;
const FAN_CURVE: i32 = 24; const FAN_CHART: i32 = 25; const FAN_RESET: i32 = 26;
const CHARGE_SLIDER: i32 = 30;
const LEAN_OFF: i32 = 40; const LEAN: i32 = 41; const ULTRA: i32 = 42; const LEAN_LIST: i32 = 43; const LEAN_HINT: i32 = 44;
const ADD_EXE: i32 = 45; const ADD_FOLDER: i32 = 46; const REMOVE: i32 = 47;
const OPEN: i32 = 50; const QUIT: i32 = 51;
const TEMP: i32 = 60; const RPM: i32 = 61; const COUNTS: i32 = 62; const MESSAGE: i32 = 63;
const FAN_LABEL: i32 = 64; const CHARGE_LABEL: i32 = 65; const PROFILE_HINT: i32 = 66; const HEADING: i32 = 70;
const COL_NAME: i32 = 79; const COL_COUNT: i32 = 80; const COL_HANDLES: i32 = 81; const TICKED: i32 = 82; const SEARCH: i32 = 83; const SEARCH_LABEL: i32 = 84; const PAGE_HINT: i32 = 85;
const PAGE_LEAN: i32 = 90; const PAGE_GAMES: i32 = 91; const PAGE_START: i32 = 92; const BATTERY_AUTO: i32 = 93;
const SS_RIGHT: u32 = 2;

/// Buttons that belong together and are drawn as one control.
const SEGMENTS: [&[i32]; 3] = [&[QUIET, NORMAL, BOOST], &[FAN_AUTO, FAN_CURVE, FAN_FIXED, FAN_MAX], &[LEAN_OFF, LEAN, ULTRA]];

/// What the list on the right shows.
const PAGES: [i32; 3] = [PAGE_LEAN, PAGE_GAMES, PAGE_START];

/// Client sizes at 100 % scaling: the tray window, the app window and its minimum.
const TRAY: (i32, i32) = (320, 424);
const APP_SIZE: (i32, i32) = (1000, 680);
const APP_MIN: (i32, i32) = (840, 656);
const APP_STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPEDWINDOW.0 | WS_CLIPCHILDREN.0);

/// A line of the list: the heading of a category if it has no id, or an entry.
struct Row { kind: Kind, id: Option<String>, cells: [String; 3], ticked: bool, section: Section }

/// For headings: how many entries the category has, how many are ticked, and whether it is open.
#[derive(Clone, Copy, PartialEq, Default)]
struct Section { count: usize, ticked: usize, open: bool }

/// Title and explanation of a category.
fn heading(page: i32, kind: Kind) -> (&'static str, &'static str) {
    match (page, kind) {
        (PAGE_START, Kind::Risky) => ("Nicht empfohlen", "Sicherheit, Treiber und Ähnliches"),
        (PAGE_START, _) => ("Programme", "kannst du abschalten"),
        _ => (kind.title(), kind.note()),
    }
}

impl std::fmt::Display for Section {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "{} von {} angehakt", self.ticked, self.count) }
}

struct App {
    /// The tray window. It lives as long as the app and gets all timers and messages.
    hwnd: HWND,
    elevated: bool,
    gb: Option<Gigabyte>,
    status: Option<Status>,
    profile: Option<Profile>,
    ticked: BTreeSet<String>,
    /// All programs, and those that match the search and are in the list.
    programs: Vec<Group>,
    rows: Vec<Row>,
    /// Which of PAGES the list shows.
    page: i32,
    starts: Vec<autostart::Entry>,
    games: games::Games,
    /// Set while a game runs: whether the game mode has switched lean mode on.
    game: Option<bool>,
    /// How many looks in a row found no game.
    game_gone: u8,
    /// Whether to use Leise on battery, and whether the laptop is on battery.
    battery_auto: bool,
    on_battery: bool,
    /// Programs and folders the user added.
    own: BTreeSet<String>,
    /// Categories the user has closed. A search shows all of them open.
    folded: BTreeSet<(i32, Kind)>,
    lean_busy: bool,
    mode: Mode,
    spared: BTreeSet<u32>,
    seen: BTreeSet<u32>,
    closed_gcc: bool,
    curve: curve::Curve,
    /// The point selected in the chart.
    point: usize,
    /// What the firmware has stored, None if GCC may have changed it.
    stored: Option<curve::Curve>,
    /// Speed used for "Fest", in percent.
    fixed: u8,
    /// Where the app window draws its cards, and the frame of the search field.
    cards: Vec<RECT>,
    field: RECT,
    tray_fonts: Vec<HFONT>,
    app_fonts: Vec<HFONT>,
    icon: HICON,
    ticks: u32,
}

// Outside of `App`, because painting needs it even while the app state is busy.
thread_local!(static WINDOW: Cell<HWND> = Cell::new(HWND::default()));
/// The app window, null while it is closed.
fn window() -> HWND { WINDOW.get() }

thread_local!(static TRAY_HIDDEN: Cell<Option<Instant>> = const { Cell::new(None) });

thread_local!(static APP: RefCell<Option<App>> = const { RefCell::new(None) });

/// Runs `f` on the app state. Returns None while a call is already in progress,
/// because Win32 can call the window procedure again from inside itself.
fn app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

impl App {
    /// Runs `f` for a control in both windows, as far as it exists there.
    fn each(&self, id: i32, f: impl Fn(HWND)) {
        for parent in [self.hwnd, window()] {
            if !parent.is_invalid() && let Ok(h) = unsafe { GetDlgItem(Some(parent), id) } { f(h); }
        }
    }
    fn text(&self, id: i32, s: &str) {
        self.each(id, |h| unsafe {
            let mut old = [0u16; 512];
            let n = GetWindowTextW(h, &mut old) as usize;
            if String::from_utf16_lossy(&old[..n]) != s { let _ = SetWindowTextW(h, &HSTRING::from(s)); }
        });
    }
    fn check(&self, id: i32, on: bool) { self.each(id, |h| unsafe { SendMessageW(h, BM_SETCHECK, Some(WPARAM(on as usize)), None); }); }
    fn enable(&self, id: i32, on: bool) { self.each(id, |h| unsafe { let _ = EnableWindow(h, on); }); }
    /// Sends a message to a control of the app window. Returns 0 while it is closed.
    fn send(&self, id: i32, msg: u32, w: usize, l: isize) -> isize {
        if window().is_invalid() { return 0; }
        unsafe { GetDlgItem(Some(window()), id).map_or(0, |h| SendMessageW(h, msg, Some(WPARAM(w)), Some(LPARAM(l))).0) }
    }
    fn small_font(&self) -> Option<HFONT> { self.app_fonts.get(3).copied() }

    fn gigabyte(&mut self) -> windows::core::Result<&Gigabyte> {
        if self.gb.is_none() { self.gb = Some(Gigabyte::connect()?); }
        Ok(self.gb.as_ref().unwrap())
    }

    fn refresh(&mut self) {
        let (p, h) = procs::totals();
        self.text(COUNTS, &format!("{} Prozesse, {} Handles", procs::thousands(p), procs::thousands(h)));
        match self.gigabyte().and_then(|g| g.status()) {
            Ok(s) => { self.status = Some(s); self.profile = hw::infer(hw::overlay(), s.gpu_140w, hw::cpu_turbo()); }
            Err(e) => {
                self.gb = None;
                self.status = None;
                self.profile = None;
                let why = if self.elevated { format!("Laptop antwortet nicht: {}", e.message()) } else { "Ohne Adminrechte nur Anzeige, keine Steuerung.".into() };
                self.text(MESSAGE, &why);
            }
        }
        self.show_status();
    }

    fn show_status(&mut self) {
        let on = self.status.is_some();
        self.layout();
        for id in [QUIET, NORMAL, BOOST, FAN_AUTO, FAN_CURVE, FAN_FIXED, FAN_MAX, CHARGE_SLIDER] { self.enable(id, on); }
        for (id, p) in [(QUIET, Profile::Quiet), (NORMAL, Profile::Normal), (BOOST, Profile::Boost)] { self.check(id, self.profile == Some(p)); }
        self.text(PROFILE_HINT, match self.profile {
            Some(Profile::Quiet) => "Sparsam: CPU-Turbo aus, Grafikkarte bis 115 W",
            Some(Profile::Normal) => "Ausgewogen: CPU-Turbo an, Grafikkarte bis 115 W",
            Some(Profile::Boost) => "Volle Leistung: CPU-Turbo an, Grafikkarte bis 140 W",
            None if on => "Eigene Einstellung, von einem anderen Programm gesetzt",
            None => "",
        });
        let Some(s) = self.status else {
            self.text(TEMP, "-- °C");
            self.text(RPM, "Lüfter --");
            self.text(CHARGE_LABEL, "Ladelimit");
            self.text(FAN_LABEL, "");
            return;
        };
        self.text(TEMP, &format!("{} °C", s.cpu_temp));
        self.text(RPM, &format!("Lüfter {} und {} U/min", procs::thousands(s.rpm.0 as u32), procs::thousands(s.rpm.1 as u32)));
        self.check(FAN_AUTO, matches!(s.fan, Fan::Auto | Fan::Quiet));
        self.check(FAN_CURVE, s.fan == Fan::Curve);
        self.check(FAN_FIXED, matches!(s.fan, Fan::Fixed(_)));
        self.check(FAN_MAX, s.fan == Fan::Max);
        if let Fan::Fixed(p) = s.fan { self.fixed = p; }
        // Leave a slider alone while it is being dragged.
        if unsafe { GetCapture() }.is_invalid() {
            for (id, v) in [(FAN_SLIDER, self.fixed), (CHARGE_SLIDER, s.charge_stop)] {
                if self.send(id, WM_USER, 0, 0) == v as isize { continue; } // TBM_GETPOS
                self.send(id, TBM_SETPOS, 1, v as isize);
                self.each(id, |h| unsafe { let _ = InvalidateRect(Some(h), None, false); });
            }
            self.text(CHARGE_LABEL, &format!("Laden bis {} %", s.charge_stop));
            self.fan_label();
        }
        if s.fan == Fan::Curve { self.each(FAN_CHART, |h| unsafe { let _ = InvalidateRect(Some(h), None, false); }); }
    }

    fn fan_label(&self) {
        let point = format!("Bei {} °C: {} %", curve::TEMPS[self.point], self.curve[self.point]);
        self.text(FAN_LABEL, &match self.status.map(|s| s.fan) {
            Some(Fan::Curve) => point.clone(),
            Some(Fan::Fixed(_)) => format!("Feste Drehzahl: {} %", self.fixed),
            Some(Fan::Max) => "Volle Drehzahl".into(),
            Some(_) => "Der Laptop regelt nach Temperatur".into(),
            None => String::new(),
        });
        self.text(FAN_CHART, &format!("Lüfterkurve. {point}")); // read out by screen readers
    }

    /// A slider of the app window was moved; `done` once it is released.
    fn slid(&mut self, id: i32, done: bool) {
        let v = self.send(id, WM_USER, 0, 0) as u8; // TBM_GETPOS
        if id == FAN_SLIDER { self.fixed = v; self.fan_label(); } else { self.text(CHARGE_LABEL, &format!("Laden bis {v} %")); }
        if done { if id == FAN_SLIDER { self.command(FAN_FIXED); } else { self.apply("Ladelimit", |g| g.set_charge_stop(v)); } }
    }

    /// GCC would overwrite our values, so it is closed as soon as this app sets one.
    fn take_control(&mut self) {
        if self.elevated && procs::close_gcc() {
            self.closed_gcc = true;
            self.stored = None;
        }
    }

    /// Writes to the laptop, then shows what it really reports afterwards.
    fn apply(&mut self, what: &str, f: impl FnOnce(&Gigabyte) -> windows::core::Result<()>) {
        self.take_control();
        let r = self.gigabyte().and_then(f);
        self.text(MESSAGE, "");
        self.refresh();
        if let Err(e) = r { self.text(MESSAGE, &format!("{what} nicht gesetzt: {} ({:#010X})", e.message(), e.code().0)); }
        unsafe {
            if matches!(self.status, Some(Status { fan: Fan::Fixed(_), .. })) { SetTimer(Some(self.hwnd), TIMER_FAN_GUARD, 3000, None); }
            else { let _ = KillTimer(Some(self.hwnd), TIMER_FAN_GUARD); }
        }
    }

    fn edit_curve(&mut self, point: usize, percent: Option<i32>) {
        self.point = point;
        if let Some(p) = percent { curve::set_point(&mut self.curve, point, p); }
        self.fan_label();
        self.each(FAN_CHART, |h| unsafe { let _ = InvalidateRect(Some(h), None, false); });
    }

    /// Stores the curve in the firmware and switches to it.
    fn apply_curve(&mut self) {
        self.take_control(); // may clear `stored`
        let (c, known) = (self.curve, self.stored.take());
        let mut ok = false;
        self.apply("Lüfterkurve", |g| {
            g.store_curve(&c, known)?;
            ok = true;
            g.set_fan(Fan::Curve)
        });
        if ok { self.stored = Some(c); }
        self.remember_fan();
    }

    /// Notes whether the curve is in use, so it comes back after a restart.
    fn remember_fan(&self) {
        let Some(s) = self.status else { return };
        if let Err(e) = curve::save(&self.curve, s.fan == Fan::Curve) { self.text(MESSAGE, &format!("Lüfterkurve nicht gespeichert: {e}")); }
    }

    fn choose(&mut self, p: Profile, name: &str) {
        self.apply(name, |g| g.set_profile(p));
        if self.profile == Some(p) && let Err(e) = p.save() { self.text(MESSAGE, &format!("Profil nicht gespeichert: {e}")); }
    }

    /// The profile that should apply now.
    fn target(&self) -> Option<Profile> { games::target(self.game.is_some(), self.on_battery && self.battery_auto, Profile::load()) }

    fn apply_target(&mut self) {
        if !self.elevated { return; }
        self.refresh();
        if let Some(p) = self.target() && self.profile != Some(p) { self.apply("Profil", |g| g.set_profile(p)); }
    }

    /// Before the first automatic change: remember the current profile as the one to come back to.
    fn keep_profile(&mut self) {
        self.refresh();
        if Profile::load().is_none() { let _ = self.profile.unwrap_or(Profile::Normal).save(); }
    }

    /// After sign-in and standby the laptop may be back on its own values, or on those of GCC.
    fn restore(&mut self) {
        if !self.elevated { return; }
        self.on_battery = on_battery();
        if self.on_battery && self.battery_auto { self.keep_profile(); }
        let curve = curve::load().1;
        if self.target().is_none() && !curve { return; }
        self.take_control();
        self.apply_target();
        if curve { self.stored = None; self.apply_curve(); }
    }

    fn power_changed(&mut self) {
        let now = on_battery();
        if now == self.on_battery || !self.elevated { return; }
        self.on_battery = now;
        if !self.battery_auto { return; }
        if now { self.keep_profile(); }
        self.apply_target();
    }

    fn game_timer(&self) {
        unsafe {
            if self.elevated && (self.games.any() || self.game.is_some()) { SetTimer(Some(self.hwnd), TIMER_GAME, 2000, None); }
            else { let _ = KillTimer(Some(self.hwnd), TIMER_GAME); }
        }
    }

    fn set_game(&mut self, game: Option<bool>) {
        self.game = game;
        self.game_gone = 0;
        if let Err(e) = games::save_active(game) { self.text(MESSAGE, &format!("Spielmodus nicht gespeichert: {e}")); }
    }

    fn watch_games(&mut self) {
        if self.lean_busy { return; }
        let found = self.games.poll().map(|n| procs::label(n).to_string());
        match (self.game, found) {
            (None, Some(name)) => {
                self.keep_profile();
                let ticked = procs::sparing(&self.ticked, &procs::list(), &self.games.pids());
                let lean = self.mode == Mode::Off && !ticked.is_empty();
                self.set_game(Some(lean));
                self.apply_target();
                self.text(MESSAGE, &format!("{name} läuft, Spielmodus an."));
                if lean { self.start_switch(Mode::Lean, ticked); }
            }
            (Some(_), Some(_)) => return self.game_gone = 0,
            // Some games start themselves again, so wait a moment before going back.
            (Some(_), None) if self.game_gone < 2 => return self.game_gone += 1,
            (Some(lean), None) => {
                self.set_game(None);
                self.apply_target();
                self.text(MESSAGE, "Spiel beendet, alles wieder wie vorher.");
                if lean && self.mode == Mode::Lean { self.switch(Mode::Off); }
                self.game_timer();
            }
            (None, None) => return,
        }
        self.show_mode();
    }

    fn fan_guard(&mut self) {
        let too_hot = self.gigabyte().and_then(|g| g.cpu_temp()).map(|t| t >= hw::FAN_GUARD_TEMP).unwrap_or(true);
        if too_hot {
            self.gb = None; // reconnect in case the reading failed
            self.apply("Lüfterautomatik", |g| g.set_fan(Fan::Auto));
            self.text(MESSAGE, "Zu heiß oder keine Messung: Lüfter wieder auf Automatik.");
        }
    }

    fn read_programs(&mut self) {
        match self.page {
            PAGE_LEAN => self.programs = procs::groups(&procs::list(), &self.ticked, &self.own),
            PAGE_START => self.starts = autostart::list(),
            _ => {}
        }
        self.show_programs();
    }

    /// The entries of the current page, without headings.
    fn entries(&self, query: &str) -> Vec<Row> {
        let row = |kind, id: &str, cells, ticked| Row { kind, id: Some(id.into()), cells, ticked, section: Section::default() };
        match self.page {
            PAGE_GAMES => self.games.list.iter().map(|(e, on)| row(Kind::Own, e, [procs::label(e).into(), String::new(), String::new()], *on)).collect(),
            PAGE_START => self.starts.iter().map(|e| row(e.kind, &e.id, [e.name.clone(), String::new(), if e.for_all { "für alle".into() } else { String::new() }], e.on)).collect(),
            _ => procs::filter(&self.programs, query).iter()
                .map(|g| row(g.kind, &g.name, [procs::label(&g.name).into(), g.count.to_string(), procs::thousands(g.handles)], self.ticked.contains(&g.name))).collect(),
        }
    }

    fn show_programs(&mut self) {
        if window().is_invalid() { return; }
        let mut buf = [0u16; 128];
        let n = unsafe { GetDlgItem(Some(window()), SEARCH).map_or(0, |h| GetWindowTextW(h, &mut buf)) } as usize;
        let query = String::from_utf16_lossy(&buf[..n]);
        let mut rows = self.entries(&query);
        if self.page != PAGE_GAMES {
            let searching = self.page == PAGE_LEAN && !query.trim().is_empty();
            let mut with_headings: Vec<Row> = vec![];
            for r in rows {
                if with_headings.last().is_none_or(|l| l.kind != r.kind) {
                    let open = searching || !self.folded.contains(&(self.page, r.kind));
                    with_headings.push(Row { kind: r.kind, id: None, cells: Default::default(), ticked: false, section: Section { open, ..Default::default() } });
                }
                with_headings.push(r);
            }
            for i in 0..with_headings.len() {
                if with_headings[i].id.is_some() { continue; }
                let kind = with_headings[i].kind;
                let part = || with_headings.iter().filter(|r| r.kind == kind && r.id.is_some());
                let section = Section { count: part().count(), ticked: part().filter(|r| r.ticked).count(), ..with_headings[i].section };
                // Only for screen readers, the heading is drawn from its parts.
                with_headings[i].cells[0] = format!("{}, {}, {}", heading(self.page, kind).0, if section.open { "aufgeklappt" } else { "zugeklappt" }, section);
                with_headings[i].section = section;
            }
            let closed: BTreeSet<Kind> = with_headings.iter().filter(|r| r.id.is_none() && !r.section.open).map(|r| r.kind).collect();
            with_headings.retain(|r| r.id.is_none() || !closed.contains(&r.kind));
            rows = with_headings;
        }
        let same = rows.iter().map(|r| (r.kind, &r.id)).eq(self.rows.iter().map(|r| (r.kind, &r.id))) && self.send(LEAN_LIST, LVM_GETITEMCOUNT, 0, 0) == rows.len() as isize;
        let set = |i: usize, col: usize, s: &str, msg: u32| {
            let mut wide: Vec<u16> = s.encode_utf16().chain([0]).collect();
            let item = LVITEMW { mask: LVIF_TEXT, iItem: i as i32, iSubItem: col as i32, pszText: PWSTR(wide.as_mut_ptr()), ..Default::default() };
            self.send(LEAN_LIST, msg, 0, &item as *const _ as isize);
        };
        // 0 is no checkbox at all, for headings.
        let tick = |i: usize, row: &Row| {
            let image = if row.id.is_none() { 0 } else if row.ticked { 2 } else { 1 };
            let item = LVITEMW { stateMask: LVIS_STATEIMAGEMASK, state: LIST_VIEW_ITEM_STATE_FLAGS(image << 12), ..Default::default() };
            self.send(LEAN_LIST, LVM_SETITEMSTATE, i, &item as *const _ as isize);
        };
        if same {
            for (i, (new, old)) in rows.iter().zip(&self.rows).enumerate() {
                for col in 0..3 { if new.cells[col] != old.cells[col] { set(i, col, &new.cells[col], LVM_SETITEMW); } }
                if new.id.is_some() && new.ticked != old.ticked { tick(i, new); }
            }
        } else {
            let top = self.rows.get(self.send(LEAN_LIST, LVM_GETTOPINDEX, 0, 0) as usize).map(|r| (r.kind, r.id.clone()));
            self.send(LEAN_LIST, WM_SETREDRAW, 0, 0);
            self.send(LEAN_LIST, LVM_DELETEALLITEMS, 0, 0);
            for (i, row) in rows.iter().enumerate() {
                for (col, s) in row.cells.iter().enumerate() { set(i, col, s, if col == 0 { LVM_INSERTITEMW } else { LVM_SETITEMW }); }
                tick(i, row);
            }
            // Keep the place the user has scrolled to.
            if let Some(i) = rows.iter().position(|r| top.as_ref().is_some_and(|(k, id)| r.kind == *k && r.id == *id)) {
                self.send(LEAN_LIST, LVM_ENSUREVISIBLE, rows.len() - 1, 0);
                self.send(LEAN_LIST, LVM_ENSUREVISIBLE, i, 0);
            }
            self.send(LEAN_LIST, WM_SETREDRAW, 1, 0);
        }
        self.rows = rows;
        self.each(LEAN_LIST, |h| unsafe { let _ = InvalidateRect(Some(h), None, false); });
        self.show_mode();
    }

    /// Opens or closes a category and stays on its heading.
    fn fold(&mut self, row: usize) {
        let Some(kind) = self.rows.get(row).filter(|r| r.id.is_none()).map(|r| r.kind) else { return };
        if self.page == PAGE_LEAN && self.send(SEARCH, WM_GETTEXTLENGTH, 0, 0) > 0 { return; }
        if !self.folded.remove(&(self.page, kind)) { self.folded.insert((self.page, kind)); }
        self.show_programs();
        let Some(i) = self.rows.iter().position(|r| r.kind == kind) else { return };
        let bits = LIST_VIEW_ITEM_STATE_FLAGS(LVIS_FOCUSED.0 | LVIS_SELECTED.0);
        let item = LVITEMW { stateMask: bits, state: bits, ..Default::default() };
        self.send(LEAN_LIST, LVM_SETITEMSTATE, i, &item as *const _ as isize);
        self.send(LEAN_LIST, LVM_ENSUREVISIBLE, i, 0);
    }

    /// The own entry that is selected in the list.
    fn selected_own(&self) -> Option<String> {
        let i = self.send(LEAN_LIST, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
        self.rows.get(i as usize).filter(|r| r.kind == Kind::Own).and_then(|r| r.id.clone())
    }

    fn show_remove(&self) { self.enable(REMOVE, !self.list_locked() && self.selected_own().is_some()); }

    fn add_own(&mut self, path: &str, folder: bool) {
        let msg = match kinds::entry_for(path, folder) {
            Err(why) => why.to_string(),
            Ok(entry) => {
                let name = procs::label(&entry).to_string();
                let (saved, then) = if self.page == PAGE_GAMES {
                    self.games.list.insert(entry, true);
                    (self.games.save(), "")
                } else {
                    self.own.insert(entry);
                    self.folded.remove(&(PAGE_LEAN, Kind::Own));
                    (kinds::save_own(&self.own), " Zum Beenden anhaken.")
                };
                match saved { Ok(()) => format!("{name} hinzugefügt.{then}"), Err(e) => format!("Einträge nicht gespeichert: {e}") }
            }
        };
        self.game_timer();
        self.read_programs();
        self.send(LEAN_LIST, LVM_ENSUREVISIBLE, 0, 0); // own entries are at the top
        self.text(MESSAGE, &msg);
    }

    fn remove_own(&mut self) {
        let Some(name) = self.selected_own() else { return };
        if self.list_locked() { return; }
        let saved = if self.page == PAGE_GAMES {
            self.games.list.remove(&name);
            self.games.save()
        } else {
            self.own.remove(&name);
            self.ticked.remove(&name);
            self.seen.clear();
            kinds::save_own(&self.own).and_then(|_| procs::save_ticked(&self.ticked))
        };
        self.game_timer();
        self.read_programs();
        self.text(MESSAGE, &match saved { Ok(()) => format!("{} entfernt.", procs::label(&name)), Err(e) => format!("Einträge nicht gespeichert: {e}") });
    }

    fn show_page(&mut self, page: i32) {
        self.page = page;
        self.rows.clear();
        self.send(LEAN_LIST, LVM_DELETEALLITEMS, 0, 0);
        self.text(PAGE_HINT, match page {
            PAGE_GAMES => "Läuft eines dieser Spiele, schaltet Kolibri auf Boost und beendet, was im Schlank-Modus angehakt ist. Danach stellt es alles zurück.",
            _ => "Das startet mit Windows. Ohne Häkchen startet es nicht mehr mit, bleibt aber installiert.",
        });
        for id in PAGES { self.check(id, id == page); }
        self.layout();
        self.read_programs();
    }

    /// Keeps the numbers current, but never moves rows under the mouse.
    fn update_programs(&mut self) {
        let mut p = POINT::default();
        let mut r = RECT::default();
        let w = window();
        if w.is_invalid() || self.lean_busy || unsafe { IsIconic(w) }.as_bool() { return; }
        unsafe {
            if let Ok(h) = GetDlgItem(Some(w), LEAN_LIST) { let _ = GetWindowRect(h, &mut r); }
            let _ = GetCursorPos(&mut p);
            if !PtInRect(&r, p).as_bool() { self.read_programs(); }
        }
    }

    fn show_mode(&self) {
        for (id, m) in [(LEAN_OFF, Mode::Off), (LEAN, Mode::Lean), (ULTRA, Mode::Ultra)] {
            self.check(id, self.mode == m);
            self.enable(id, self.can_switch());
        }
        self.show_remove();
        self.check(BATTERY_AUTO, self.battery_auto);
        self.text(TICKED, &if self.rows.is_empty() && !self.programs.is_empty() { "Kein Treffer".into() } else { format!("{} angehakt", self.ticked.len()) });
        self.each(LEAN_LIST, |h| unsafe { let _ = InvalidateRect(Some(h), None, false); });
        self.text(LEAN_HINT, match self.mode {
            _ if self.lean_busy => "Einen Moment",
            _ if self.game.is_some() => "Spielmodus ist an",
            Mode::Off if self.ticked.is_empty() => "Zuerst Programme anhaken",
            Mode::Off => "Alles darf laufen",
            Mode::Lean => "Angehaktes ist beendet, darf aber wieder starten",
            Mode::Ultra => "Angehaktes ist beendet und kann nicht starten",
        });
        unsafe {
            if self.mode == Mode::Ultra && self.elevated { SetTimer(Some(self.hwnd), TIMER_BLOCK, 1000, None); }
            else { let _ = KillTimer(Some(self.hwnd), TIMER_BLOCK); }
        }
    }

    /// In lean mode the ticks say what was closed, so they stay as they are.
    fn list_locked(&self) -> bool { self.page == PAGE_LEAN && (self.lean_busy || self.mode == Mode::Lean) }

    fn can_switch(&self) -> bool { self.elevated && !self.lean_busy && (self.mode != Mode::Off || !self.ticked.is_empty()) }

    fn list_ticked(&mut self, row: i32, on: bool) {
        let Some(name) = self.rows.get(row as usize).and_then(|r| r.id.clone()) else { return };
        if self.page != PAGE_LEAN {
            let shown = self.rows[row as usize].cells[0].clone();
            let error = if self.page == PAGE_GAMES {
                self.games.list.insert(name, on);
                self.games.save().err().map(|e| e.to_string())
            } else {
                autostart::set(&name, on).err().map(|e| e.message())
            };
            self.game_timer();
            self.read_programs();
            return self.text(MESSAGE, &match error {
                Some(e) => format!("{shown} nicht geändert: {e}"),
                None if self.page == PAGE_GAMES => String::new(),
                None => format!("{shown} startet {} mit Windows.", if on { "wieder" } else { "nicht mehr" }),
            });
        }
        if on { self.ticked.insert(name); } else { self.ticked.remove(&name); }
        self.seen.clear();
        self.show_programs(); // the headings count the ticks
        if let Err(e) = procs::save_ticked(&self.ticked) { self.text(MESSAGE, &format!("Auswahl nicht gespeichert: {e}")); }
        // With the block on, a new tick closes the program politely first; removing one frees it at once.
        if on && self.mode == Mode::Ultra { self.switch(Mode::Ultra); } else { self.show_mode(); }
    }

    fn switch(&mut self, to: Mode) {
        if !self.can_switch() || (to == self.mode && to != Mode::Ultra) { return self.show_mode(); }
        self.start_switch(to, self.ticked.clone());
    }

    fn start_switch(&mut self, to: Mode, ticked: BTreeSet<String>) {
        self.lean_busy = true;
        self.show_mode();
        let (hwnd, from) = (self.hwnd.0 as isize, self.mode);
        std::thread::spawn(move || {
            let done = match (from, to) {
                (_, Mode::Off) => (procs::lean_off(), BTreeSet::new()),
                (Mode::Ultra, Mode::Lean) => (procs::ultra_to_lean(), BTreeSet::new()),
                _ => procs::close_ticked(&ticked, to == Mode::Ultra),
            };
            let l = Box::into_raw(Box::new(done)) as isize;
            unsafe { let _ = PostMessageW(Some(HWND(hwnd as _)), WM_LEAN_DONE, WPARAM(0), LPARAM(l)); }
        });
    }

    fn block(&mut self) {
        if self.lean_busy { return; }
        let ended = procs::enforce(&self.ticked, &mut self.spared, &mut self.seen);
        if !ended.is_empty() { self.text(MESSAGE, &format!("Start verhindert: {}", ended.into_iter().collect::<Vec<_>>().join(", "))); }
    }

    fn command(&mut self, id: i32) {
        match id {
            QUIET => self.choose(Profile::Quiet, "Profil Leise"),
            NORMAL => self.choose(Profile::Normal, "Profil Normal"),
            BOOST => self.choose(Profile::Boost, "Profil Boost"),
            FAN_AUTO => {
                let curve = if self.profile == Some(Profile::Quiet) { Fan::Quiet } else { Fan::Auto };
                self.apply("Lüfterautomatik", |g| g.set_fan(curve));
                self.remember_fan();
            }
            FAN_CURVE => self.apply_curve(),
            FAN_RESET => { self.curve = curve::DEFAULT; self.edit_curve(self.point, None); self.apply_curve(); }
            FAN_FIXED => { let p = self.fixed; self.apply("Feste Drehzahl", |g| g.set_fan(Fan::Fixed(p.min(99)))); self.remember_fan(); }
            FAN_MAX => { self.apply("Volle Drehzahl", |g| g.set_fan(Fan::Max)); self.remember_fan(); }
            ADD_EXE | ADD_FOLDER => pick(self.hwnd, id == ADD_FOLDER),
            REMOVE => self.remove_own(),
            LEAN_OFF | LEAN | ULTRA => {
                // Chosen by hand, so the end of a game leaves it alone.
                if self.game == Some(true) { self.set_game(Some(false)); }
                self.switch(match id { LEAN => Mode::Lean, ULTRA => Mode::Ultra, _ => Mode::Off });
            }
            PAGE_LEAN | PAGE_GAMES | PAGE_START => self.show_page(id),
            BATTERY_AUTO => {
                self.battery_auto = !self.battery_auto;
                let saved = procs::save("akku.txt", if self.battery_auto { "an" } else { "aus" });
                if self.on_battery { self.keep_profile(); self.apply_target(); }
                if let Err(e) = saved { self.text(MESSAGE, &format!("Einstellung nicht gespeichert: {e}")); }
                self.show_mode();
            }
            _ => {}
        }
    }

    fn restyle(&self) {
        let c = ui::colors();
        unsafe {
            for h in [self.hwnd, window()] {
                if h.is_invalid() { continue; }
                let dark = windows::core::BOOL::from(c.dark);
                let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
                let _ = RedrawWindow(Some(h), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
            }
            self.each(LEAN_LIST, |h| { let _ = SetWindowTheme(h, if c.dark { w!("DarkMode_Explorer") } else { w!("Explorer") }, None); });
        }
        for msg in [LVM_SETBKCOLOR, LVM_SETTEXTBKCOLOR] { self.send(LEAN_LIST, msg, 0, c.card.0 as isize); }
    }

    /// Fonts and row height, needed again when the window moves to a screen with other scaling.
    fn scale(&mut self, hwnd: HWND) {
        let fonts = ui::fonts(hwnd);
        unsafe {
            let mut child = GetWindow(hwnd, GW_CHILD).unwrap_or_default();
            while !child.is_invalid() {
                let i = match GetDlgCtrlID(child) { TEMP => 2, HEADING..=78 => 1, COL_NAME | COL_COUNT | COL_HANDLES => 3, _ => 0 };
                SendMessageW(child, WM_SETFONT, Some(WPARAM(fonts[i].0 as usize)), Some(LPARAM(0)));
                child = GetWindow(child, GW_HWNDNEXT).unwrap_or_default();
            }
            let old = std::mem::replace(if hwnd == self.hwnd { &mut self.tray_fonts } else { &mut self.app_fonts }, fonts);
            for f in old { let _ = DeleteObject(f.into()); }
        }
        if hwnd == self.hwnd { return; }
        // Empty pictures: they only set the size of a row and of its clickable checkbox.
        for (kind, width) in [(LVSIL_STATE, ui::px(hwnd, ui::CHECK_WIDTH)), (LVSIL_SMALL, 1)] {
            unsafe {
                let images = ImageList_Create(width, ui::px(hwnd, 30), ILC_COLOR32, 2, 0);
                let _ = ImageList_SetImageCount(images, 2);
                let old = self.send(LEAN_LIST, LVM_SETIMAGELIST, kind as usize, images.0);
                if old != 0 { let _ = ImageList_Destroy(Some(HIMAGELIST(old))); }
            }
        }
    }

    fn place(&self, hwnd: HWND, id: i32, x: i32, y: i32, w: i32, h: i32) {
        unsafe {
            let Ok(c) = GetDlgItem(Some(hwnd), id) else { return };
            let s = |v| ui::px(hwnd, v);
            let new = RECT { left: s(x), top: s(y), right: s(x + w), bottom: s(y + h) };
            let mut old = [POINT::default(); 2];
            let mut r = RECT::default();
            let _ = GetWindowRect(c, &mut r);
            old[0] = POINT { x: r.left, y: r.top };
            old[1] = POINT { x: r.right, y: r.bottom };
            MapWindowPoints(None, Some(hwnd), &mut old);
            if (old[0].x, old[0].y, old[1].x, old[1].y) == (new.left, new.top, new.right, new.bottom) { return; }
            let _ = SetWindowPos(c, None, new.left, new.top, new.right - new.left, new.bottom - new.top, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    fn segments(&self, hwnd: HWND, ids: &[i32], x: i32, y: i32, w: i32) {
        let n = ids.len() as i32;
        for (i, id) in ids.iter().enumerate() {
            let (a, b) = (w * i as i32 / n, w * (i as i32 + 1) / n);
            self.place(hwnd, *id, x + a, y, b - a, 38);
        }
    }

    fn layout_tray(&self) {
        let (h, l, w) = (self.hwnd, 16, TRAY.0 - 32);
        self.place(h, TEMP, l, 10, 140, 48);
        self.place(h, COUNTS, l + w - 124, 16, 124, 40);
        for (i, ids) in SEGMENTS.iter().enumerate() {
            let y = 70 + 70 * i as i32;
            self.place(h, HEADING + i as i32, l, y, w, 20);
            self.segments(h, ids, l, y + 24, w);
        }
        self.place(h, LEAN_HINT, l, 278, w, 40);
        self.place(h, OPEN, l, 322, w, 36);
        self.place(h, MESSAGE, l, 366, w, 50);
    }

    /// Places everything in the app window. Cheap when nothing has changed.
    fn layout(&mut self) {
        let h = window();
        if h.is_invalid() { return; }
        let mut r = RECT::default();
        unsafe { let _ = GetClientRect(h, &mut r); }
        if r.right == 0 { return; } // minimised
        let dpi = unsafe { GetDpiForWindow(h) } as i32;
        let (width, height) = (r.right * 96 / dpi, r.bottom * 96 / dpi);
        let (l, w) = (36, 348);
        self.place(h, TEMP, l - 12, 12, 150, 50);
        self.place(h, RPM, l + 140, 18, 230, 20);
        self.place(h, COUNTS, l + 140, 38, 230, 20);
        self.place(h, HEADING, l, 88, w, 20);
        self.segments(h, SEGMENTS[0], l, 114, w);
        self.place(h, PROFILE_HINT, l, 160, w, 20);

        let fan = self.status.map(|s| s.fan);
        let (curve, fixed) = (fan == Some(Fan::Curve), matches!(fan, Some(Fan::Fixed(_))));
        let show = |id, on: bool| if let Ok(c) = unsafe { GetDlgItem(Some(h), id) } {
            unsafe { if (GetWindowLongW(c, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0) != on { let _ = ShowWindow(c, if on { SW_SHOWNA } else { SW_HIDE }); } }
        };
        for (id, on) in [(FAN_SLIDER, fixed), (FAN_CHART, curve), (FAN_RESET, curve)] { show(id, on); }
        self.place(h, HEADING + 1, l, 218, w, 20);
        self.segments(h, SEGMENTS[1], l, 244, w);
        self.place(h, FAN_LABEL, l, 294, w - 130, 20);
        self.place(h, FAN_RESET, l + w - 120, 290, 120, 30);
        self.place(h, FAN_SLIDER, l, 320, w, 28);
        self.place(h, FAN_CHART, l, 326, w, 150);
        let fan_end = if curve { 488 } else if fixed { 360 } else { 328 };
        self.place(h, CHARGE_LABEL, l, fan_end + 28, 120, 20);
        self.place(h, CHARGE_SLIDER, l + 130, fan_end + 24, w - 130, 28);
        self.place(h, BATTERY_AUTO, l - 2, fan_end + 58, w, 28);
        self.place(h, MESSAGE, 20, fan_end + 106, 380, 42);

        let (x, right) = (432, width - 36);
        let lean = self.page == PAGE_LEAN;
        for id in [LEAN_OFF, LEAN, ULTRA, LEAN_HINT, TICKED, SEARCH, SEARCH_LABEL, COL_NAME, COL_COUNT, COL_HANDLES] { show(id, lean); }
        for id in [ADD_EXE, ADD_FOLDER, REMOVE] { show(id, self.page != PAGE_START); }
        show(PAGE_HINT, !lean);
        self.segments(h, &PAGES, x, 30, right - x);
        self.segments(h, SEGMENTS[2], x, 80, right - x);
        self.place(h, PAGE_HINT, x, 80, right - x, 62);
        self.place(h, LEAN_HINT, x, 126, right - x - 130, 20);
        self.place(h, TICKED, right - 130, 126, 130, 20);
        self.place(h, SEARCH_LABEL, x + 12, 162, 54, 20);
        self.place(h, SEARCH, x + 70, 162, right - x - 82, 20);
        let top = if lean { 222 } else { 146 };
        self.place(h, LEAN_LIST, x, top, right - x, height - top - if self.page == PAGE_START { 28 } else { 72 });
        for (i, id) in [ADD_EXE, ADD_FOLDER, REMOVE].into_iter().enumerate() {
            let w = (right - x - 16) / 3;
            self.place(h, id, x + (w + 8) * i as i32, height - 62, w, 34);
        }
        let ends = columns(h, right - x);
        self.place(h, COL_NAME, x + ui::CHECK_WIDTH + 2, 200, 100, 18);
        self.place(h, COL_COUNT, x + ends[0] - 80, 200, 80, 18);
        self.place(h, COL_HANDLES, x + ends[1] - 80, 200, 80, 18);
        // Narrower than the list, so there is never a horizontal scroll bar.
        for (i, w) in [ends[0] - 80, 80, ends[1] - ends[0]].into_iter().enumerate() {
            let w = ui::px(h, w) as isize;
            if self.send(LEAN_LIST, LVM_GETCOLUMNWIDTH, i, 0) != w { self.send(LEAN_LIST, LVM_SETCOLUMNWIDTH, i, w); }
        }

        let s = |v| ui::px(h, v);
        let card = |l, t, r, b| RECT { left: s(l), top: s(t), right: s(r), bottom: s(b) };
        let cards = vec![card(20, 74, 400, 194), card(20, 206, 400, fan_end), card(20, fan_end + 12, 400, fan_end + 94), card(416, 16, width - 20, height - 16)];
        let field = if lean { card(x, 154, right, 190) } else { RECT::default() };
        if cards != self.cards || field != self.field {
            (self.cards, self.field) = (cards, field);
            unsafe { let _ = InvalidateRect(Some(h), None, false); }
        }
    }

    fn show_tray(&mut self) {
        self.refresh();
        self.show_mode();
        unsafe {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let work = work_area(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST));
            let (w, h, gap) = (ui::px(self.hwnd, TRAY.0), ui::px(self.hwnd, TRAY.1), ui::px(self.hwnd, 12));
            let x = (p.x - w / 2).min(work.right - w - gap).max(work.left + gap);
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, work.bottom - h - gap, w, h, SWP_SHOWWINDOW);
            let _ = SetForegroundWindow(self.hwnd);
            SetTimer(Some(self.hwnd), TIMER_STATUS, 2000, None);
        }
    }

    fn tray(&self, action: NOTIFY_ICON_MESSAGE) {
        let mut n = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY, hIcon: self.icon, ..Default::default() };
        for (d, c) in n.szTip.iter_mut().zip("Kolibri".encode_utf16()) { *d = c; }
        unsafe { let _ = Shell_NotifyIconW(action, &n); }
    }

    /// Fans must never stay on a fixed speed without this app watching the temperature.
    fn leave_safely(&mut self) {
        if matches!(self.gigabyte().and_then(|g| g.status()), Ok(Status { fan: Fan::Fixed(_), .. })) {
            let _ = self.gigabyte().and_then(|g| g.set_fan(Fan::Auto));
        }
        // No other program would switch the turbo on again.
        if self.elevated && !hw::cpu_turbo() { let _ = hw::set_cpu_boost(2); }
        if self.closed_gcc { procs::start_gcc(); self.closed_gcc = false; }
        self.tray(NIM_DELETE);
    }
}

fn tray_menu(hwnd: HWND) {
    let Some((profile, on, mode, can_switch)) = app(|a| {
        a.refresh();
        (a.profile, a.status.is_some(), a.mode, a.can_switch())
    }) else { return };
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let add = |id: i32, text: PCWSTR, checked: bool, enabled: bool| {
            let f = if checked { MF_CHECKED } else { MF_UNCHECKED } | if enabled { MF_ENABLED } else { MF_GRAYED };
            let _ = AppendMenuW(m, MF_STRING | f, id as usize, text);
        };
        add(QUIET, w!("Leise"), profile == Some(Profile::Quiet), on);
        add(NORMAL, w!("Normal"), profile == Some(Profile::Normal), on);
        add(BOOST, w!("Boost"), profile == Some(Profile::Boost), on);
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        add(LEAN_OFF, w!("Alles darf laufen"), mode == Mode::Off, can_switch);
        add(LEAN, w!("Schlank"), mode == Mode::Lean, can_switch);
        add(ULTRA, w!("Ultra-Schlank"), mode == Mode::Ultra, can_switch);
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        add(OPEN, w!("Kolibri öffnen"), false, true);
        add(QUIT, w!("Beenden"), false, true);
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(hwnd); // otherwise the menu does not close on an outside click
        let _ = TrackPopupMenu(m, TPM_RIGHTBUTTON, p.x, p.y, None, hwnd, None);
        let _ = DestroyMenu(m);
    }
}

const PICK_EXE: &str = "--exe-waehlen";
const PICK_FOLDER: &str = "--ordner-waehlen";

/// Lets the user choose a program or a folder; the answer comes as WM_PICKED. The dialog runs in a
/// process of its own, because it loads about 1,000 handles that stay until the process ends.
fn pick(tray: HWND, folder: bool) {
    let (tray, owner) = (tray.0 as isize, window().0 as isize);
    std::thread::spawn(move || {
        let Ok(exe) = std::env::current_exe() else { return };
        let Ok(out) = std::process::Command::new(exe).args([if folder { PICK_FOLDER } else { PICK_EXE }, &owner.to_string()]).output() else { return };
        let path = String::from_utf8_lossy(&out.stdout).into_owned();
        if path.is_empty() { return; } // cancelled
        unsafe { let _ = PostMessageW(Some(HWND(tray as _)), WM_PICKED, WPARAM(folder as usize), LPARAM(Box::into_raw(Box::new(path)) as isize)); }
    });
}

/// The dialog itself: prints the chosen path.
fn run_picker(folder: bool, owner: HWND) -> windows::core::Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        d.SetOptions(d.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_DONTADDTORECENT | if folder { FOS_PICKFOLDERS } else { FOS_FILEMUSTEXIST })?;
        if !folder { d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Programme"), pszSpec: w!("*.exe") }])?; }
        d.SetTitle(if folder { w!("Ordner für den Schlank-Modus wählen") } else { w!("Programm für den Schlank-Modus wählen") })?;
        if d.Show(Some(owner)).is_ok() {
            let name = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            print!("{}", name.to_string().unwrap_or_default());
            CoTaskMemFree(Some(name.0 as _));
        }
        Ok(())
    }
}

fn on_battery() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s).is_ok() && s.ACLineStatus == 0 }
}

fn load_battery_auto() -> bool { std::fs::read_to_string(procs::data_file("akku.txt")).map_or(true, |t| t.trim() != "aus") }

fn work_area(m: HMONITOR) -> RECT {
    let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe { let _ = GetMonitorInfoW(m, &mut i); }
    i.rcWork
}

/// Right edges of the two number columns, leaving room for the scroll bar whether it is there or not.
fn columns(hwnd: HWND, list_width: i32) -> [i32; 2] {
    let bar = unsafe { GetSystemMetricsForDpi(SM_CXVSCROLL, GetDpiForWindow(hwnd)) * 96 / GetDpiForWindow(hwnd) as i32 };
    let end = list_width - bar - 12;
    [end - 90, end]
}

/// Focus is only marked once the keyboard is used, as everywhere in Windows.
fn shows_focus(h: HWND) -> bool { unsafe { SendMessageW(h, WM_QUERYUISTATE, None, None).0 as u32 & UISF_HIDEFOCUS == 0 } }

/// The colour behind a control: most of the app window is covered by cards.
fn surface(parent: HWND, id: i32) -> COLORREF {
    let c = ui::colors();
    if parent == window() && ![TEMP, RPM, COUNTS, MESSAGE, SEARCH_LABEL].contains(&id) { c.card } else { c.back }
}

fn draw_button(parent: HWND, d: &NMCUSTOMDRAW) {
    let (h, id) = (d.hdr.hwndFrom, d.hdr.idFrom as i32);
    let has = |f: NMCUSTOMDRAW_DRAW_STATE_FLAGS| d.uItemState.0 & f.0 != 0;
    let mut buf = [0u16; 64];
    let n = unsafe { GetWindowTextW(h, &mut buf) } as usize;
    let label = String::from_utf16_lossy(&buf[..n]);
    let look = ui::Look {
        label: &label, checked: unsafe { SendMessageW(h, BM_GETCHECK, None, None).0 == 1 }, disabled: has(CDIS_DISABLED), hot: has(CDIS_HOT),
        focus: has(CDIS_FOCUS) && shows_focus(h),
    };
    if id == BATTERY_AUTO { return ui::offscreen(d.hdc, &d.rc, |dc, r| ui::check(dc, r, |v| ui::px(h, v), surface(parent, id), look)); }
    let ends = SEGMENTS.iter().chain([&&PAGES[..]]).find(|s| s.contains(&id)).map(|s| (s[0] == id, s[s.len() - 1] == id));
    ui::offscreen(d.hdc, &d.rc, |dc, r| ui::button(dc, r, |v| ui::px(h, v), surface(parent, id), look, ends));
}

/// Draws the whole slider at once: the round thumb is bigger than the one Windows knows about.
fn draw_slider(parent: HWND, d: &NMCUSTOMDRAW) {
    let h = d.hdr.hwndFrom;
    let (mut thumb, mut channel, mut all) = (RECT::default(), RECT::default(), RECT::default());
    unsafe {
        SendMessageW(h, TBM_GETTHUMBRECT, None, Some(LPARAM(&mut thumb as *mut _ as isize)));
        SendMessageW(h, TBM_GETCHANNELRECT, None, Some(LPARAM(&mut channel as *mut _ as isize)));
        let _ = GetClientRect(h, &mut all);
    }
    let focus = unsafe { GetFocus() } == h && shows_focus(h);
    ui::offscreen(d.hdc, &all, |dc, r| {
        let c = ui::colors();
        ui::flat(dc, &r, surface(parent, d.hdr.idFrom as i32));
        let (x, y, half) = ((thumb.left + thumb.right) / 2, (thumb.top + thumb.bottom) / 2, ui::px(h, 2));
        let p = ui::Painter::new(dc);
        let line = RECT { left: channel.left, right: channel.right, top: y - half, bottom: y + half };
        p.fill(&line, half, c.control);
        p.fill(&RECT { right: x, ..line }, half, c.accent);
        p.dot(POINT { x, y }, ui::px(h, 9), if focus { c.text } else { c.accent });
        p.dot(POINT { x, y }, ui::px(h, 6), c.accent);
    });
}

fn draw_row(d: &NMCUSTOMDRAW) {
    let (h, i) = (d.hdr.hwndFrom, d.dwItemSpec);
    unsafe {
        let mut r = RECT { left: 0, ..Default::default() }; // LVIR_BOUNDS
        SendMessageW(h, LVM_GETITEMRECT, Some(WPARAM(i)), Some(LPARAM(&mut r as *mut _ as isize)));
        let mut client = RECT::default();
        let _ = GetWindowRect(h, &mut client);
        let ends = columns(h, (client.right - client.left) * 96 / GetDpiForWindow(h) as i32).map(|v| ui::px(h, v));
        let state = SendMessageW(h, LVM_GETITEMSTATE, Some(WPARAM(i)), Some(LPARAM(0xF003))).0 as u32;
        let r = RECT { left: 0, right: client.right - client.left, ..r };
        app(|a| {
            let Some(line) = a.rows.get(i) else { return };
            let focus = state & 1 != 0 && GetFocus() == h && shows_focus(h);
            if line.id.is_none() {
                let Some(bold) = a.app_fonts.get(1) else { return };
                let (count, open) = (line.section.to_string(), line.section.open);
                let section = ui::Section { bold: *bold, title: heading(a.page, line.kind).0, note: heading(a.page, line.kind).1, count: &count, right: ends[1], open, focus };
                return ui::offscreen(d.hdc, &r, |dc, r| ui::section(dc, r, |v| ui::px(h, v), section));
            }
            let cells = &line.cells;
            let row = ui::Row {
                cells: [&cells[0], &cells[1], &cells[2]], right: ends, checked: state >> 12 == 2,
                selected: state & 2 != 0, focus, locked: a.list_locked(),
            };
            ui::offscreen(d.hdc, &r, |dc, r| ui::row(dc, r, |v| ui::px(h, v), row));
        });
    }
}

/// The dark theme draws column lines there.
fn clear_below_rows(d: &NMCUSTOMDRAW) {
    unsafe {
        let h = d.hdr.hwndFrom;
        let (mut r, mut last) = (RECT::default(), RECT::default());
        let _ = GetClientRect(h, &mut r);
        let n = SendMessageW(h, LVM_GETITEMCOUNT, None, None).0;
        if n > 0 { SendMessageW(h, LVM_GETITEMRECT, Some(WPARAM(n as usize - 1)), Some(LPARAM(&mut last as *mut _ as isize))); }
        if last.bottom < r.bottom { ui::flat(d.hdc, &RECT { top: last.bottom.max(0), ..r }, ui::colors().card); }
    }
}

fn low(v: usize) -> i32 { (v & 0xFFFF) as i32 }

/// What both windows have in common. None means the message was not handled.
fn common(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    unsafe {
        match msg {
            WM_COMMAND => match (low(wp.0), (wp.0 >> 16) as u32) {
                (OPEN, _) => open_window(),
                (QUIT, _) => { app(|a| a.hwnd).map(|h| DestroyWindow(h)); }
                (SEARCH, EN_CHANGE) => { app(|a| a.show_programs()); }
                (SEARCH, EN_SETFOCUS | EN_KILLFOCUS) => { app(|a| InvalidateRect(Some(hwnd), Some(&a.field), false)); }
                (id, BN_CLICKED) => { app(|a| a.command(id)); }
                _ => {}
            },
            WM_HSCROLL => {
                // Windows only repaints around its own smaller thumb, which would leave marks behind.
                let _ = InvalidateRect(Some(HWND(lp.0 as _)), None, false);
                app(|a| a.slid(GetDlgCtrlID(HWND(lp.0 as _)), low(wp.0) as u32 == TB_ENDTRACK));
            }
            WM_NOTIFY => {
                let h = &*(lp.0 as *const NMHDR);
                let id = h.idFrom as i32;
                if h.code == NM_CUSTOMDRAW {
                    let d = &*(lp.0 as *const NMCUSTOMDRAW);
                    let part = d.dwDrawStage == CDDS_ITEMPREPAINT;
                    return Some(LRESULT(match id {
                        LEAN_LIST if d.dwDrawStage == CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT,
                        FAN_SLIDER | CHARGE_SLIDER if d.dwDrawStage == CDDS_PREPAINT => { draw_slider(hwnd, d); CDRF_SKIPDEFAULT }
                        LEAN_LIST if d.dwDrawStage == CDDS_POSTPAINT => { clear_below_rows(d); CDRF_DODEFAULT }
                        LEAN_LIST if part => { draw_row(d); CDRF_SKIPDEFAULT }
                        LEAN_LIST | FAN_SLIDER | CHARGE_SLIDER => CDRF_DODEFAULT,
                        _ if d.dwDrawStage == CDDS_PREPAINT => { draw_button(hwnd, d); CDRF_SKIPDEFAULT }
                        _ => CDRF_DODEFAULT,
                    } as isize));
                }
                // Folding rebuilds the list, so it waits until the list is done with this message.
                let fold = |row: i32, wanted: Option<bool>| {
                    app(|a| {
                        let heading = a.rows.get(row as usize).filter(|r| r.id.is_none());
                        if heading.is_some_and(|r| wanted != Some(r.section.open)) { let _ = PostMessageW(Some(a.hwnd), WM_FOLD, WPARAM(row as usize), LPARAM(0)); }
                    });
                };
                if id == LEAN_LIST && (h.code == NM_CLICK || h.code == NM_DBLCLK) { fold((*(lp.0 as *const NMITEMACTIVATE)).iItem, None); }
                if id == LEAN_LIST && h.code == LVN_KEYDOWN {
                    let row = SendMessageW(h.hwndFrom, LVM_GETNEXTITEM, Some(WPARAM(usize::MAX)), Some(LPARAM(LVNI_FOCUSED as isize))).0 as i32;
                    match VIRTUAL_KEY((*(lp.0 as *const NMLVKEYDOWN)).wVKey) {
                        VK_SPACE => fold(row, None),
                        VK_RIGHT => fold(row, Some(true)),
                        VK_LEFT => fold(row, Some(false)),
                        _ => {}
                    }
                }
                if id == LEAN_LIST && (h.code == LVN_ITEMCHANGING || h.code == LVN_ITEMCHANGED) {
                    let n = &*(lp.0 as *const NMLISTVIEW);
                    let (old, new) = ((n.uOldState >> 12) & 0xF, (n.uNewState >> 12) & 0xF);
                    // A heading has no checkbox and must not get one.
                    if h.code == LVN_ITEMCHANGING && old == 0 && new != 0 && app(|_| ()).is_some() { return Some(LRESULT(1)); }
                    if h.code == LVN_ITEMCHANGED && (n.uOldState ^ n.uNewState) & LVIS_SELECTED.0 != 0 { app(|a| a.show_remove()); }
                    if old != 0 && new != 0 && old != new {
                        // Both are skipped while the list is being filled.
                        if h.code == LVN_ITEMCHANGED { app(|a| a.list_ticked(n.iItem, new == 2)); }
                        else if app(|a| a.list_locked()) == Some(true) { return Some(LRESULT(1)); }
                    }
                }
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
                let (id, hdc, c) = (GetDlgCtrlID(HWND(lp.0 as _)), HDC(wp.0 as _), ui::colors());
                let back = if msg == WM_CTLCOLOREDIT { c.back } else { surface(hwnd, id) };
                SetBkColor(hdc, back);
                SetTextColor(hdc, if [RPM, COUNTS, PROFILE_HINT, LEAN_HINT, PAGE_HINT, TICKED, SEARCH_LABEL, COL_NAME, COL_COUNT, COL_HANDLES].contains(&id) { c.muted } else { c.text });
                SetDCBrushColor(hdc, back);
                return Some(LRESULT(GetStockObject(DC_BRUSH).0 as isize));
            }
            WM_ERASEBKGND => return Some(LRESULT(1)),
            WM_PAINT => ui::paint(hwnd, |dc, r| {
                let c = ui::colors();
                ui::flat(dc, &r, c.back);
                if hwnd != window() { return; }
                app(|a| {
                    let p = ui::Painter::new(dc);
                    for card in &a.cards { p.fill(card, ui::px(hwnd, 12), c.card); }
                    if a.field == RECT::default() { return; }
                    p.fill(&a.field, ui::px(hwnd, 8), c.back);
                    let focus = GetDlgItem(Some(hwnd), SEARCH).is_ok_and(|e| e == GetFocus());
                    p.outline(&a.field, ui::px(hwnd, 8), ui::px(hwnd, if focus { 2 } else { 1 }), if focus { c.accent } else { c.muted });
                });
            }),
            WM_DPICHANGED => {
                let r = &*(lp.0 as *const RECT);
                app(|a| a.scale(hwnd));
                let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                app(|a| if hwnd == a.hwnd { a.layout_tray() } else { a.layout() });
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_COMMAND if low(wp.0) == IDCANCEL.0 => hide_tray(hwnd), // Esc
            WM_ACTIVATE if low(wp.0) as u32 == WA_INACTIVE => hide_tray(hwnd),
            WM_TIMER => match wp.0 {
                TIMER_STATUS => {
                    if !IsWindowVisible(hwnd).as_bool() && window().is_invalid() { let _ = KillTimer(Some(hwnd), TIMER_STATUS); }
                    else { app(|a| { a.refresh(); a.ticks += 1; if a.ticks % 2 == 0 { a.update_programs(); } }); }
                }
                TIMER_BLOCK => { app(|a| a.block()); }
                TIMER_FAN_GUARD => { app(|a| a.fan_guard()); }
                TIMER_GAME => { app(|a| a.watch_games()); }
                TIMER_SETTLE => { let _ = KillTimer(Some(hwnd), TIMER_SETTLE); app(|a| a.restore()); }
                _ => {}
            },
            WM_LEAN_DONE => {
                let (text, spared) = *Box::from_raw(lp.0 as *mut (String, BTreeSet<u32>));
                app(|a| { a.lean_busy = false; a.mode = procs::mode(); a.spared = spared; a.read_programs(); a.show_mode(); a.refresh(); a.text(MESSAGE, &text); });
            }
            WM_FOLD => { app(|a| a.fold(wp.0)); }
            WM_PICKED => {
                let path = *Box::from_raw(lp.0 as *mut String);
                app(|a| a.add_own(&path, wp.0 != 0));
            }
            WM_TRAY => match lp.0 as u32 {
                // The click that opens the menu bar icon has already closed an open window.
                WM_LBUTTONUP if TRAY_HIDDEN.get().is_none_or(|t| t.elapsed() > Duration::from_millis(300)) => { app(|a| a.show_tray()); }
                WM_RBUTTONUP => tray_menu(hwnd),
                _ => {}
            },
            WM_SETTINGCHANGE => { ui::reload_colors(); app(|a| a.restyle()); }
            WM_POWERBROADCAST => {
                match wp.0 as u32 {
                    PBT_APMRESUMEAUTOMATIC => { app(|a| a.restore()); }
                    PBT_APMPOWERSTATUSCHANGE => { app(|a| a.power_changed()); }
                    _ => {}
                }
                return LRESULT(1);
            }
            WM_ENDSESSION if wp.0 != 0 => { app(|a| a.leave_safely()); }
            WM_CLOSE => hide_tray(hwnd),
            WM_DESTROY => { app(|a| a.leave_safely()); PostQuitMessage(0); }
            m if m == registered(w!("TaskbarCreated")) => { app(|a| a.tray(NIM_ADD)); }
            m if m == registered(OPEN_MESSAGE) => open_window(),
            _ => return common(hwnd, msg, wp, lp).unwrap_or_else(|| DefWindowProcW(hwnd, msg, wp, lp)),
        }
        LRESULT(0)
    }
}

fn hide_tray(hwnd: HWND) {
    unsafe {
        if IsWindowVisible(hwnd).as_bool() { TRAY_HIDDEN.set(Some(Instant::now())); }
        let _ = ShowWindow(hwnd, SW_HIDE);
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_COMMAND if low(wp.0) == IDCANCEL.0 => {} // Esc does not close an app window
            WM_SIZE => { app(|a| a.layout()); }
            WM_GETMINMAXINFO => {
                let (w, h) = outer(APP_MIN, GetDpiForWindow(hwnd));
                (*(lp.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: w, y: h };
            }
            WM_NCDESTROY => {
                WINDOW.set(HWND::default());
                app(|a| { a.rows.clear(); a.programs.clear(); a.cards.clear(); for f in a.app_fonts.drain(..) { let _ = DeleteObject(f.into()); } });
            }
            _ => return common(hwnd, msg, wp, lp).unwrap_or_else(|| DefWindowProcW(hwnd, msg, wp, lp)),
        }
        LRESULT(0)
    }
}

/// Size of the app window including its frame.
fn outer(client: (i32, i32), dpi: u32) -> (i32, i32) {
    let mut r = RECT { left: 0, top: 0, right: client.0 * dpi as i32 / 96, bottom: client.1 * dpi as i32 / 96 };
    unsafe { let _ = AdjustWindowRectExForDpi(&mut r, APP_STYLE, false, WS_EX_CONTROLPARENT, dpi); }
    (r.right - r.left, r.bottom - r.top)
}

const OPEN_MESSAGE: PCWSTR = w!("KolibriFensterOeffnen");
/// Number of a message that is known by name, such as the one Explorer sends after a restart.
fn registered(name: PCWSTR) -> u32 {
    thread_local!(static IDS: RefCell<Vec<(usize, u32)>> = const { RefCell::new(vec![]) });
    IDS.with_borrow_mut(|ids| {
        if let Some((_, id)) = ids.iter().find(|(n, _)| *n == name.0 as usize) { return *id; }
        let id = unsafe { RegisterWindowMessageW(name) };
        ids.push((name.0 as usize, id));
        id
    })
}

const TAB: u32 = WS_TABSTOP.0;
const GROUP: u32 = WS_GROUP.0;

fn child(parent: HWND, class: PCWSTR, text: PCWSTR, style: u32, id: i32) -> windows::core::Result<HWND> {
    unsafe {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        CreateWindowExW(WINDOW_EX_STYLE(0), class, text, WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style), 0, 0, 0, 0, Some(parent), Some(HMENU(id as _)), Some(instance), None)
    }
}

fn segment(parent: HWND, ids: &[i32], names: &[PCWSTR]) -> windows::core::Result<()> {
    for (i, (id, name)) in ids.iter().zip(names).enumerate() {
        child(parent, WC_BUTTONW, *name, BS_AUTORADIOBUTTON as u32 | BS_PUSHLIKE as u32 | if i == 0 { GROUP | TAB } else { 0 }, *id)?;
    }
    Ok(())
}

const PROFILES: [PCWSTR; 3] = [w!("Leise"), w!("Normal"), w!("Boost")];
const MODES: [PCWSTR; 3] = [w!("Aus"), w!("Schlank"), w!("Ultra")];

fn fill_tray(h: HWND) -> windows::core::Result<()> {
    child(h, WC_STATICW, w!(""), 0, TEMP)?;
    child(h, WC_STATICW, w!(""), SS_RIGHT, COUNTS)?;
    child(h, WC_STATICW, w!("Leistung"), GROUP, HEADING)?;
    segment(h, SEGMENTS[0], &PROFILES)?;
    child(h, WC_STATICW, w!("Lüfter"), GROUP, HEADING + 1)?;
    segment(h, SEGMENTS[1], &[w!("Auto"), w!("Kurve"), w!("Fest"), w!("Max")])?;
    child(h, WC_STATICW, w!("Schlank-Modus"), GROUP, HEADING + 2)?;
    segment(h, SEGMENTS[2], &MODES)?;
    child(h, WC_STATICW, w!(""), GROUP, LEAN_HINT)?;
    child(h, WC_BUTTONW, w!("Kolibri öffnen"), TAB | BS_PUSHBUTTON as u32, OPEN)?;
    child(h, WC_STATICW, w!(""), 0, MESSAGE)?;
    Ok(())
}

fn fill_window(h: HWND) -> windows::core::Result<()> {
    for id in [TEMP, RPM, COUNTS] { child(h, WC_STATICW, w!(""), 0, id)?; }
    child(h, WC_STATICW, w!("Leistung"), GROUP, HEADING)?;
    segment(h, SEGMENTS[0], &PROFILES)?;
    child(h, WC_STATICW, w!(""), GROUP, PROFILE_HINT)?;
    child(h, WC_STATICW, w!("Lüfter"), GROUP, HEADING + 1)?;
    segment(h, SEGMENTS[1], &[w!("Automatik"), w!("Kurve"), w!("Fest"), w!("Maximum")])?;
    child(h, WC_STATICW, w!(""), GROUP, FAN_LABEL)?;
    child(h, TRACKBAR_CLASSW, w!("Feste Drehzahl"), TAB | TBS_NOTICKS, FAN_SLIDER)?;
    child(h, WC_BUTTONW, w!("Zurücksetzen"), TAB | BS_PUSHBUTTON as u32, FAN_RESET)?;
    child(h, w!("KolibriKurve"), w!("Lüfterkurve"), TAB, FAN_CHART)?;
    child(h, WC_STATICW, w!("Ladelimit"), GROUP, CHARGE_LABEL)?;
    child(h, TRACKBAR_CLASSW, w!("Ladelimit"), TAB | TBS_NOTICKS, CHARGE_SLIDER)?;
    child(h, WC_BUTTONW, w!("Ohne Netzteil auf Leise schalten"), TAB | BS_AUTOCHECKBOX as u32, BATTERY_AUTO)?;
    child(h, WC_STATICW, w!(""), 0, MESSAGE)?;
    segment(h, &PAGES, &[w!("Schlank-Modus"), w!("Spiele"), w!("Autostart")])?;
    child(h, WC_STATICW, w!(""), GROUP, PAGE_HINT)?;
    child(h, WC_STATICW, w!(""), SS_RIGHT, TICKED)?;
    segment(h, SEGMENTS[2], &MODES)?;
    child(h, WC_STATICW, w!(""), GROUP, LEAN_HINT)?;
    // The label before a field is its name for screen readers.
    child(h, WC_STATICW, w!("Suchen"), 0, SEARCH_LABEL)?;
    child(h, WC_EDITW, w!(""), TAB | ES_AUTOHSCROLL as u32, SEARCH)?;
    child(h, WC_STATICW, w!("Programm"), 0, COL_NAME)?;
    for (id, t) in [(COL_COUNT, w!("Anzahl")), (COL_HANDLES, w!("Handles"))] { child(h, WC_STATICW, t, SS_RIGHT, id)?; }
    child(h, WC_LISTVIEWW, w!("Programme"), TAB | LVS_NOCOLUMNHEADER | LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS, LEAN_LIST)?;
    for (id, t) in [(ADD_EXE, w!("EXE hinzufügen")), (ADD_FOLDER, w!("Ordner hinzufügen")), (REMOVE, w!("Entfernen"))] { child(h, WC_BUTTONW, t, TAB | BS_PUSHBUTTON as u32, id)?; }
    Ok(())
}

/// Opens the app window, or brings it to the front.
fn open_window() {
    unsafe {
        let open = window();
        if !open.is_invalid() {
            if IsIconic(open).as_bool() { let _ = ShowWindow(open, SW_RESTORE); }
            let _ = SetForegroundWindow(open);
            return;
        }
        let Some(tray) = app(|a| a.hwnd) else { return };
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let work = work_area(MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST));
        // Created on the right screen first, so that its scaling is known.
        let Ok(h) = CreateWindowExW(WS_EX_CONTROLPARENT, w!("KolibriApp"), w!("Kolibri"), APP_STYLE, work.left, work.top, 100, 100, None, None, Some(HINSTANCE(instance.0)), None) else { return };
        if fill_window(h).is_err() { let _ = DestroyWindow(h); return; }
        SendMessageW(h, WM_CHANGEUISTATE, Some(WPARAM(UIS_INITIALIZE as usize)), None);
        WINDOW.set(h);
        let (w, height) = outer(APP_SIZE, GetDpiForWindow(h));
        let (w, height) = (w.min(work.right - work.left), height.min(work.bottom - work.top));
        app(|a| {
            a.send(FAN_SLIDER, TBM_SETRANGE, 0, (hw::FAN_MIN_PERCENT as isize) | (99 << 16));
            a.send(CHARGE_SLIDER, TBM_SETRANGE, 0, 60 | (100 << 16));
            a.send(LEAN_LIST, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, (LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize);
            for (i, name) in ["Programm", "Anzahl", "Handles"].into_iter().enumerate() {
                let mut t: Vec<u16> = name.encode_utf16().chain([0]).collect();
                let c = LVCOLUMNW { mask: LVCF_TEXT, pszText: PWSTR(t.as_mut_ptr()), ..Default::default() };
                a.send(LEAN_LIST, LVM_INSERTCOLUMNW, i, &c as *const _ as isize);
            }
            a.scale(h);
            let _ = SetWindowPos(h, None, (work.left + work.right - w) / 2, (work.top + work.bottom - height) / 2, w, height, SWP_NOZORDER | SWP_NOACTIVATE);
            a.restyle();
            a.refresh();
            a.show_page(PAGE_LEAN);
        });
        SetTimer(Some(tray), TIMER_STATUS, 2000, None);
        let _ = ShowWindow(h, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(h);
        if let Ok(e) = GetDlgItem(Some(h), SEARCH) { let _ = SetFocus(Some(e)); }
    }
}

/// Ctrl+F jumps to the search, Esc empties it. True if the key was used.
fn shortcut(m: &MSG) -> bool {
    unsafe {
        if m.message != WM_KEYDOWN || window().is_invalid() || GetAncestor(m.hwnd, GA_ROOT) != window() { return false; }
        let Ok(search) = GetDlgItem(Some(window()), SEARCH) else { return false };
        match VIRTUAL_KEY(m.wParam.0 as u16) {
            VK_F if GetKeyState(VK_CONTROL.0 as i32) < 0 => {
                let _ = SetFocus(Some(search));
                SendMessageW(search, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                true
            }
            VK_ESCAPE if m.hwnd == search => { let _ = SetWindowTextW(search, w!("")); true }
            _ => false,
        }
    }
}

/// For the uninstaller: puts the laptop back on its own values and starts what lean mode closed.
fn reset() -> windows::core::Result<()> {
    if procs::mode() != Mode::Off { procs::lean_off(); }
    hw::init_com()?;
    let g = Gigabyte::connect()?;
    // Every step is tried, even if one before it fails.
    let done = [g.store_curve(&curve::DEFAULT, None), g.set_fan(Fan::Auto), g.set_profile(Profile::Normal)];
    drop(g);
    done.into_iter().collect()
}

fn main() -> windows::core::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [kind @ (PICK_EXE | PICK_FOLDER), owner] = args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        return run_picker(kind == PICK_FOLDER, HWND(owner.parse::<isize>().unwrap_or(0) as _));
    }
    let has = |a: &str| args.iter().any(|x| x == a);
    unsafe {
        let elevated = IsUserAnAdmin().as_bool();
        if has("--zuruecksetzen") { return reset(); }
        let class = w!("KolibriFenster");
        // Already running: ask that instance to open its window. Needs no admin rights.
        let show_running = || {
            let Ok(h) = FindWindowW(class, None) else { return false };
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
            PostMessageW(Some(h), registered(OPEN_MESSAGE), WPARAM(0), LPARAM(0)).is_ok()
        };
        // --ansicht shows the window without admin rights; everything that controls hardware is disabled.
        if !elevated && !has("--ansicht") {
            if show_running() { return Ok(()); }
            let exe = std::env::current_exe().unwrap_or_default();
            ShellExecuteW(None, w!("runas"), &HSTRING::from(exe.as_os_str()), &HSTRING::from(args.join(" ")), None, SW_SHOWNORMAL);
            return Ok(());
        }
        let _once = CreateMutexW(None, false, if elevated { w!("KolibriEinzeln") } else { w!("KolibriAnsicht") })?;
        if GetLastError() == ERROR_ALREADY_EXISTS { show_running(); return Ok(()); }
        hw::init_com()?;
        ui::start();
        let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_BAR_CLASSES | ICC_LISTVIEW_CLASSES | ICC_STANDARD_CLASSES });
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        #[allow(clippy::manual_dangling_ptr)]
        let icon = |size| LoadImageW(Some(instance), PCWSTR(1 as _), IMAGE_ICON, GetSystemMetrics(size), GetSystemMetrics(size), LR_DEFAULTCOLOR).map(|h| HICON(h.0));
        let (big, small) = (icon(SM_CXICON)?, icon(SM_CXSMICON)?);
        for (name, proc) in [(class, tray_proc as unsafe extern "system" fn(_, _, _, _) -> _), (w!("KolibriApp"), window_proc)] {
            RegisterClassExW(&WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, style: CS_HREDRAW | CS_VREDRAW, lpfnWndProc: Some(proc), hInstance: instance,
                lpszClassName: name, hIcon: big, hIconSm: small, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() });
        }
        curve::register(instance)?;
        let hwnd = CreateWindowExW(WS_EX_CONTROLPARENT | WS_EX_TOOLWINDOW, class, w!("Kolibri"), WS_POPUP | WS_CLIPCHILDREN, 0, 0, 0, 0, None, None, Some(instance), None)?;
        fill_tray(hwnd)?;
        SendMessageW(hwnd, WM_CHANGEUISTATE, Some(WPARAM(UIS_INITIALIZE as usize)), None);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_ROUND as *const _ as _, 4);
        // The only message a program without admin rights may send: open the window.
        let _ = ChangeWindowMessageFilterEx(hwnd, registered(OPEN_MESSAGE), MSGFLT_ALLOW, None);

        APP.with(|a| *a.borrow_mut() = Some(App {
            hwnd, elevated, gb: None, status: None, profile: None, ticked: procs::load_ticked(), programs: vec![], rows: vec![], lean_busy: false,
            mode: procs::mode(), spared: BTreeSet::new(), seen: BTreeSet::new(), page: PAGE_LEAN, starts: vec![], games: games::Games::load(), game: games::load_active(), game_gone: 0,
            battery_auto: load_battery_auto(), on_battery: on_battery(), own: kinds::load_own(), folded: BTreeSet::new(), closed_gcc: false, curve: curve::load().0, point: 5, stored: None, fixed: 60,
            cards: vec![], field: RECT::default(), tray_fonts: vec![], app_fonts: vec![], icon: small, ticks: 0,
        }));
        app(|a| {
            a.scale(hwnd);
            a.layout_tray();
            a.restyle();
            a.show_mode();
            a.tray(NIM_ADD);
            // A fixed speed left behind by a crash gets its watchdog back.
            a.refresh();
            a.restore();
            if matches!(a.status, Some(Status { fan: Fan::Fixed(_), .. })) { SetTimer(Some(hwnd), TIMER_FAN_GUARD, 3000, None); }
            a.game_timer();
            // GCC may start after this app at sign-in and set its own values, so look once more.
            if has("--tray") { SetTimer(Some(hwnd), TIMER_SETTLE, 60_000, None); }
            // Closes politely what started before this app did, then the block takes over.
            if a.mode == Mode::Ultra { a.switch(Mode::Ultra); }
        });
        if !has("--tray") { open_window(); }

        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if shortcut(&m) || [hwnd, window()].iter().any(|h| !h.is_invalid() && IsDialogMessageW(*h, &m).as_bool()) { continue; }
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        // Release the WMI connection here. Left to thread cleanup it blocks and the process never ends.
        drop(APP.with(|a| a.take()));
        Ok(())
    }
}
