#![windows_subsystem = "windows"]
mod curve;
mod hw;
mod procs;

use hw::{Fan, Gigabyte, Profile, Status};
use procs::Mode;
use std::cell::RefCell;
use std::collections::BTreeSet;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

const WM_TRAY: u32 = WM_APP + 1;
const WM_LEAN_DONE: u32 = WM_APP + 2;
const TIMER_STATUS: usize = 1;
const TIMER_FAN_GUARD: usize = 2;
const TIMER_BLOCK: usize = 3;

const QUIET: i32 = 10; const NORMAL: i32 = 11; const BOOST: i32 = 12;
const FAN_AUTO: i32 = 20; const FAN_FIXED: i32 = 21; const FAN_MAX: i32 = 22; const FAN_SLIDER: i32 = 23;
const FAN_CURVE: i32 = 24; const FAN_CHART: i32 = 25; const FAN_RESET: i32 = 26;
const CHARGE_SLIDER: i32 = 30;
const LEAN_OFF: i32 = 40; const LEAN: i32 = 41; const ULTRA: i32 = 42; const LEAN_LIST: i32 = 43; const LEAN_HINT: i32 = 44;
const OPEN: i32 = 50; const QUIT: i32 = 51;
const TEMP: i32 = 60; const RPM: i32 = 61; const COUNTS: i32 = 62; const MESSAGE: i32 = 63;
const FAN_LABEL: i32 = 64; const CHARGE_LABEL: i32 = 65; const PROFILE_HINT: i32 = 66; const HEADING: i32 = 70; const COL_COUNT: i32 = 80; const COL_HANDLES: i32 = 81;

const SS_RIGHT: u32 = 2;
const WIDTH: i32 = 420;
const HEIGHT: i32 = 664;
/// Extra height while the fan curve is shown.
const CHART_EXTRA: i32 = 138;
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_OVERLAPPED.0 | WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_CLIPCHILDREN.0);

#[derive(Clone, Copy)]
struct Colors { back: COLORREF, control: COLORREF, text: COLORREF, muted: COLORREF, accent: COLORREF, on_accent: COLORREF, dark: bool }

fn rgb(v: u32) -> COLORREF { COLORREF((v >> 16) | (v & 0xFF00) | ((v & 0xFF) << 16)) }

fn colors() -> Colors {
    unsafe {
        let mut hc = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
        let _ = SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, Some(&mut hc as *mut _ as _), Default::default());
        if hc.dwFlags.contains(HCF_HIGHCONTRASTON) {
            let c = |i| COLORREF(GetSysColor(i));
            return Colors { back: c(COLOR_WINDOW), control: c(COLOR_BTNFACE), text: c(COLOR_WINDOWTEXT), muted: c(COLOR_WINDOWTEXT),
                accent: c(COLOR_HIGHLIGHT), on_accent: c(COLOR_HIGHLIGHTTEXT), dark: false };
        }
        let (mut light, mut size) = (1u32, 4u32);
        let _ = RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut light as *mut _ as _), Some(&mut size));
        if light == 0 {
            Colors { back: rgb(0x1C1C1E), control: rgb(0x3A3A3C), text: rgb(0xF2F2F7), muted: rgb(0xAEAEB2), accent: rgb(0x4CC2FF), on_accent: rgb(0x000000), dark: true }
        } else {
            Colors { back: rgb(0xF5F5F7), control: rgb(0xE1E1E6), text: rgb(0x1D1D1F), muted: rgb(0x5F5F64), accent: rgb(0x0067C0), on_accent: rgb(0xFFFFFF), dark: false }
        }
    }
}

struct App {
    hwnd: HWND,
    elevated: bool,
    gb: Option<Gigabyte>,
    status: Option<Status>,
    profile: Option<Profile>,
    ticked: BTreeSet<String>,
    rows: Vec<String>,
    lean_busy: bool,
    mode: Mode,
    spared: BTreeSet<u32>,
    closed_gcc: bool,
    curve: curve::Curve,
    /// The point selected in the chart.
    point: usize,
    /// What the firmware has stored, None if GCC may have changed it.
    stored: Option<curve::Curve>,
    /// Whether the chart is shown instead of the slider.
    chart: bool,
    colors: Colors,
    fonts: Vec<HFONT>,
    icon: HICON,
}

thread_local!(static APP: RefCell<Option<App>> = const { RefCell::new(None) });

/// Runs `f` on the app state. Returns None while a call is already in progress,
/// because Win32 can call the window procedure again from inside itself.
fn app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

impl App {
    fn item(&self, id: i32) -> HWND { unsafe { GetDlgItem(Some(self.hwnd), id).unwrap_or_default() } }
    fn text(&self, id: i32, s: &str) {
        unsafe {
            let h = self.item(id);
            let mut old = [0u16; 512];
            let n = GetWindowTextW(h, &mut old) as usize;
            if String::from_utf16_lossy(&old[..n]) != s { let _ = SetWindowTextW(h, &HSTRING::from(s)); }
        }
    }
    fn send(&self, id: i32, msg: u32, w: usize, l: isize) -> isize { unsafe { SendMessageW(self.item(id), msg, Some(WPARAM(w)), Some(LPARAM(l))).0 } }
    fn enable(&self, id: i32, on: bool) { unsafe { let _ = EnableWindow(self.item(id), on); } }
    /// TBM_GETPOS is WM_USER, the crate does not define it under its own name.
    fn slider(&self, id: i32) -> u8 { self.send(id, WM_USER, 0, 0) as u8 }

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
        for id in [QUIET, NORMAL, BOOST, FAN_AUTO, FAN_CURVE, FAN_FIXED, FAN_MAX, CHARGE_SLIDER] { self.enable(id, on); }
        self.show_chart(matches!(self.status, Some(Status { fan: Fan::Curve, .. })));
        let check = |id, yes: bool| { self.send(id, BM_SETCHECK, yes as usize, 0); };
        for (id, p) in [(QUIET, Profile::Quiet), (NORMAL, Profile::Normal), (BOOST, Profile::Boost)] { check(id, self.profile == Some(p)); }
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
            self.enable(FAN_SLIDER, false);
            return;
        };
        self.text(TEMP, &format!("{} °C", s.cpu_temp));
        self.text(RPM, &format!("Lüfter {} und {} U/min", procs::thousands(s.rpm.0 as u32), procs::thousands(s.rpm.1 as u32)));
        check(FAN_AUTO, matches!(s.fan, Fan::Auto | Fan::Quiet));
        check(FAN_CURVE, s.fan == Fan::Curve);
        check(FAN_FIXED, matches!(s.fan, Fan::Fixed(_)));
        check(FAN_MAX, s.fan == Fan::Max);
        self.enable(FAN_SLIDER, matches!(s.fan, Fan::Fixed(_)));
        // Leave a slider alone while it is being dragged.
        if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() }.is_invalid() {
            if let Fan::Fixed(p) = s.fan { self.send(FAN_SLIDER, TBM_SETPOS, 1, p as isize); }
            self.send(CHARGE_SLIDER, TBM_SETPOS, 1, s.charge_stop as isize);
            self.slider_labels();
        }
    }

    fn slider_labels(&self) {
        let point = format!("Bei {} °C: {} %", curve::TEMPS[self.point], self.curve[self.point]);
        self.text(FAN_LABEL, &if self.chart { point.clone() } else { format!("Feste Drehzahl: {} %", self.slider(FAN_SLIDER)) });
        self.text(FAN_CHART, &format!("Lüfterkurve. {point}")); // read out by screen readers
        self.text(CHARGE_LABEL, &format!("Laden bis {} %", self.slider(CHARGE_SLIDER)));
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

    /// Swaps slider and chart and fits the window height to it.
    fn show_chart(&mut self, on: bool) {
        if self.chart == on { return; }
        self.chart = on;
        unsafe {
            for (id, visible) in [(FAN_SLIDER, !on), (FAN_CHART, on), (FAN_RESET, on)] { let _ = ShowWindow(self.item(id), if visible { SW_SHOWNA } else { SW_HIDE }); }
            self.layout();
            let dpi = GetDpiForWindow(self.hwnd);
            let height = HEIGHT + if on { CHART_EXTRA } else { 0 };
            let (mut r, mut new, mut work) = (RECT::default(), RECT { bottom: height * dpi as i32 / 96, ..Default::default() }, RECT::default());
            let _ = AdjustWindowRectExForDpi(&mut new, STYLE, false, WS_EX_CONTROLPARENT, dpi);
            let _ = GetWindowRect(self.hwnd, &mut r);
            let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut _ as _), Default::default());
            let h = new.bottom - new.top;
            // Grows and shrinks at the top if the window sits at the bottom of the screen.
            let at_bottom = work.bottom - r.bottom < 40 * dpi as i32 / 96 || r.top + h > work.bottom;
            let top = if at_bottom { (r.bottom - h).max(work.top) } else { r.top };
            let _ = SetWindowPos(self.hwnd, None, r.left, top, r.right - r.left, h, SWP_NOZORDER | SWP_NOACTIVATE);
            let _ = InvalidateRect(Some(self.hwnd), None, true);
        }
    }

    fn edit_curve(&mut self, point: usize, percent: Option<i32>) {
        self.point = point;
        if let Some(p) = percent { curve::set_point(&mut self.curve, point, p); }
        self.slider_labels();
        unsafe { let _ = InvalidateRect(Some(self.item(FAN_CHART)), None, false); }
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

    /// After sign-in and standby the firmware may be back on its automatic.
    fn restore_curve(&mut self) {
        if self.elevated && curve::load().1 {
            self.stored = None;
            self.apply_curve();
        }
    }

    fn fan_guard(&mut self) {
        let too_hot = self.gigabyte().and_then(|g| g.cpu_temp()).map(|t| t >= hw::FAN_GUARD_TEMP).unwrap_or(true);
        if too_hot {
            self.gb = None; // reconnect in case the reading failed
            self.apply("Lüfterautomatik", |g| g.set_fan(Fan::Auto));
            self.text(MESSAGE, "Zu heiß oder keine Messung: Lüfter wieder auf Automatik.");
        }
    }

    fn fill_list(&mut self) {
        let groups = procs::groups(&procs::list(), &self.ticked);
        self.send(LEAN_LIST, WM_SETREDRAW, 0, 0);
        self.send(LEAN_LIST, LVM_DELETEALLITEMS, 0, 0);
        for (i, g) in groups.iter().enumerate() {
            let cells = [label(&g.name).to_string(), g.count.to_string(), procs::thousands(g.handles)];
            for (col, cell) in cells.iter().enumerate() {
                let mut wide: Vec<u16> = cell.encode_utf16().chain([0]).collect();
                let item = LVITEMW { mask: LVIF_TEXT, iItem: i as i32, iSubItem: col as i32, pszText: PWSTR(wide.as_mut_ptr()), ..Default::default() };
                self.send(LEAN_LIST, if col == 0 { LVM_INSERTITEMW } else { LVM_SETITEMW }, 0, &item as *const _ as isize);
            }
            if self.ticked.contains(&g.name) {
                let item = LVITEMW { stateMask: LVIS_STATEIMAGEMASK, state: LIST_VIEW_ITEM_STATE_FLAGS(2 << 12), ..Default::default() };
                self.send(LEAN_LIST, LVM_SETITEMSTATE, i, &item as *const _ as isize);
            }
        }
        self.rows = groups.into_iter().map(|g| g.name).collect();
        self.send(LEAN_LIST, WM_SETREDRAW, 1, 0);
        self.show_mode();
    }

    fn show_mode(&self) {
        for (id, m) in [(LEAN_OFF, Mode::Off), (LEAN, Mode::Lean), (ULTRA, Mode::Ultra)] {
            self.send(id, BM_SETCHECK, (self.mode == m) as usize, 0);
            self.enable(id, self.can_switch());
        }
        self.enable(LEAN_LIST, !self.lean_busy && self.mode != Mode::Lean);
        self.text(LEAN_HINT, match self.mode {
            _ if self.lean_busy => "Einen Moment",
            Mode::Off if self.ticked.is_empty() => "Zuerst unten Programme anhaken",
            Mode::Off => "Alles darf laufen",
            Mode::Lean => "Angehaktes ist beendet, darf aber wieder starten",
            Mode::Ultra => "Angehaktes ist beendet und kann nicht starten",
        });
        unsafe {
            if self.mode == Mode::Ultra && self.elevated { SetTimer(Some(self.hwnd), TIMER_BLOCK, 1000, None); }
            else { let _ = KillTimer(Some(self.hwnd), TIMER_BLOCK); }
        }
    }

    fn can_switch(&self) -> bool { self.elevated && !self.lean_busy && (self.mode != Mode::Off || !self.ticked.is_empty()) }

    fn list_ticked(&mut self, row: i32, on: bool) {
        let Some(name) = self.rows.get(row as usize).cloned() else { return };
        if on { self.ticked.insert(name); } else { self.ticked.remove(&name); }
        if let Err(e) = procs::save_ticked(&self.ticked) { self.text(MESSAGE, &format!("Auswahl nicht gespeichert: {e}")); }
        // With the block on, a new tick closes the program politely first; removing one frees it at once.
        if on && self.mode == Mode::Ultra { self.switch(Mode::Ultra); } else { self.show_mode(); }
    }

    fn switch(&mut self, to: Mode) {
        if !self.can_switch() || (to == self.mode && to != Mode::Ultra) { return self.show_mode(); }
        self.lean_busy = true;
        self.show_mode();
        let (hwnd, ticked, from) = (self.hwnd.0 as isize, self.ticked.clone(), self.mode);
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
        let ended = procs::enforce(&self.ticked, &mut self.spared);
        if !ended.is_empty() { self.text(MESSAGE, &format!("Start verhindert: {}", ended.into_iter().collect::<Vec<_>>().join(", "))); }
    }

    fn command(&mut self, id: i32) {
        match id {
            QUIET => self.apply("Profil Leise", |g| g.set_profile(Profile::Quiet)),
            NORMAL => self.apply("Profil Normal", |g| g.set_profile(Profile::Normal)),
            BOOST => self.apply("Profil Boost", |g| g.set_profile(Profile::Boost)),
            FAN_AUTO => {
                let curve = if self.profile == Some(Profile::Quiet) { Fan::Quiet } else { Fan::Auto };
                self.apply("Lüfterautomatik", |g| g.set_fan(curve));
                self.remember_fan();
            }
            FAN_CURVE => self.apply_curve(),
            FAN_RESET => { self.curve = curve::DEFAULT; self.edit_curve(self.point, None); self.apply_curve(); }
            FAN_FIXED => { let p = self.slider(FAN_SLIDER); self.apply("Feste Drehzahl", |g| g.set_fan(Fan::Fixed(p.min(99)))); self.remember_fan(); }
            FAN_MAX => { self.apply("Volle Drehzahl", |g| g.set_fan(Fan::Max)); self.remember_fan(); }
            LEAN_OFF => self.switch(Mode::Off),
            LEAN => self.switch(Mode::Lean),
            ULTRA => self.switch(Mode::Ultra),
            _ => {}
        }
    }

    fn restyle(&mut self) {
        unsafe {
            self.colors = colors();
            let dark = windows::core::BOOL::from(self.colors.dark);
            let _ = DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
            let _ = SetWindowTheme(self.item(LEAN_LIST), if self.colors.dark { w!("DarkMode_Explorer") } else { w!("Explorer") }, None);
            self.send(LEAN_LIST, LVM_SETBKCOLOR, 0, self.colors.back.0 as isize);
            self.send(LEAN_LIST, LVM_SETTEXTBKCOLOR, 0, self.colors.back.0 as isize);
            self.send(LEAN_LIST, LVM_SETTEXTCOLOR, 0, self.colors.text.0 as isize);
            let _ = RedrawWindow(Some(self.hwnd), None, None, RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN);
        }
    }

    fn layout(&mut self) {
        unsafe {
            let dpi = GetDpiForWindow(self.hwnd) as i32;
            let s = |v: i32| v * dpi / 96;
            let font = |px: i32, weight: i32| CreateFontW(-s(px), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI Variable Text"));
            let fonts = vec![font(14, 400), font(14, 600), font(36, 600), font(12, 400)];
            let extra = if self.chart { CHART_EXTRA } else { 0 };
            let (l, r) = (24, WIDTH - 24);
            let third = (r - l) / 3;
            let place = |id: i32, x, y, w, h, f: usize| {
                let c = self.item(id);
                let _ = SetWindowPos(c, None, s(x), s(y), s(w), s(h), SWP_NOZORDER | SWP_NOACTIVATE);
                SendMessageW(c, WM_SETFONT, Some(WPARAM(fonts[f].0 as usize)), Some(LPARAM(1)));
            };
            place(TEMP, l, 14, 150, 48, 2);
            place(RPM, l + 150, 20, r - l - 150, 20, 0);
            place(COUNTS, l + 150, 41, r - l - 150, 20, 0);
            place(HEADING, l, 80, 200, 20, 1);
            for (i, id) in [QUIET, NORMAL, BOOST].into_iter().enumerate() { place(id, l + third * i as i32, 104, third, 36, 0); }
            place(PROFILE_HINT, l, 146, r - l, 20, 0);
            place(HEADING + 1, l, 184, 200, 20, 1);
            let quarter = (r - l) / 4;
            for (i, id) in [FAN_AUTO, FAN_CURVE, FAN_FIXED, FAN_MAX].into_iter().enumerate() { place(id, l + quarter * i as i32, 208, quarter, 36, 0); }
            place(FAN_RESET, r - 124, 252, 124, 28, 0);
            place(FAN_CHART, l, 286, r - l, 138, 3);
            place(FAN_LABEL, l, 256, 160, 20, 0);
            place(FAN_SLIDER, l + 160, 252, r - l - 160, 28, 0);
            place(HEADING + 2, l, 298 + extra, 200, 20, 1);
            place(CHARGE_LABEL, l, 326 + extra, 160, 20, 0);
            place(CHARGE_SLIDER, l + 160, 322 + extra, r - l - 160, 28, 0);
            place(HEADING + 3, l, 368 + extra, r - l, 20, 1);
            for (i, id) in [LEAN_OFF, LEAN, ULTRA].into_iter().enumerate() { place(id, l + third * i as i32, 392 + extra, third, 36, 0); }
            place(LEAN_HINT, l, 434 + extra, r - l, 20, 0);
            place(HEADING + 4, l, 466 + extra, 212, 20, 1);
            place(COL_COUNT, l + 212, 466 + extra, 60, 20, 0);
            place(COL_HANDLES, l + 278, 466 + extra, 66, 20, 0);
            place(LEAN_LIST, l, 490 + extra, r - l, 122, 0);
            place(MESSAGE, l, 618 + extra, r - l, 40, 0);
            for (col, w) in [212, 66, 72].into_iter().enumerate() { self.send(LEAN_LIST, LVM_SETCOLUMNWIDTH, col, s(w) as isize); }
            for f in std::mem::replace(&mut self.fonts, fonts) { let _ = DeleteObject(f.into()); }
        }
    }

    fn show(&mut self) {
        unsafe {
            self.fill_list();
            self.refresh();
            SetTimer(Some(self.hwnd), TIMER_STATUS, 2000, None);
            let _ = ShowWindow(self.hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(self.hwnd);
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
        add(OPEN, w!("Öffnen"), false, true);
        add(QUIT, w!("Beenden"), false, true);
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let _ = SetForegroundWindow(hwnd); // otherwise the menu does not close on an outside click
        let _ = TrackPopupMenu(m, TPM_RIGHTBUTTON, p.x, p.y, None, hwnd, None);
        let _ = DestroyMenu(m);
    }
}

/// Paints push buttons and segments flat in the current colours. They stay real
/// Windows buttons, so keyboard and screen reader behave as usual.
fn draw_button(c: Colors, d: &NMCUSTOMDRAW) {
    unsafe {
        let h = d.hdr.hwndFrom;
        let checked = SendMessageW(h, BM_GETCHECK, None, None).0 == 1;
        let has = |f: NMCUSTOMDRAW_DRAW_STATE_FLAGS| d.uItemState.0 & f.0 != 0;
        let disabled = has(CDIS_DISABLED);
        let (fill, text) = match (checked, disabled) {
            (true, false) => (c.accent, c.on_accent),
            (_, true) => (c.control, c.muted),
            _ => (c.control, c.text),
        };
        FillRect(d.hdc, &d.rc, CreateTemp(c.back).0);
        let pen = CreatePen(PS_SOLID, 1, if has(CDIS_HOT) && !disabled { c.accent } else { fill });
        let brush = CreateTemp(fill);
        let (op, ob) = (SelectObject(d.hdc, pen.into()), SelectObject(d.hdc, brush.0.into()));
        let round = (d.rc.bottom - d.rc.top) / 3;
        let _ = RoundRect(d.hdc, d.rc.left + 1, d.rc.top, d.rc.right - 1, d.rc.bottom, round, round);
        SelectObject(d.hdc, op);
        SelectObject(d.hdc, ob);
        let _ = DeleteObject(pen.into());
        let mut buf = [0u16; 64];
        let n = GetWindowTextW(h, &mut buf) as usize;
        SetBkMode(d.hdc, TRANSPARENT);
        SetTextColor(d.hdc, text);
        let mut r = d.rc;
        DrawTextW(d.hdc, &mut buf[..n], &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        if has(CDIS_FOCUS) {
            let ring = CreatePen(PS_SOLID, 2, text);
            let (op, ob) = (SelectObject(d.hdc, ring.into()), SelectObject(d.hdc, GetStockObject(NULL_BRUSH)));
            let _ = RoundRect(d.hdc, d.rc.left + 4, d.rc.top + 3, d.rc.right - 3, d.rc.bottom - 2, round, round);
            SelectObject(d.hdc, op);
            SelectObject(d.hdc, ob);
            let _ = DeleteObject(ring.into());
        }
    }
}

/// A brush that is deleted when it goes out of scope.
struct TempBrush(HBRUSH);
#[allow(non_snake_case)]
fn CreateTemp(c: COLORREF) -> TempBrush { TempBrush(unsafe { CreateSolidBrush(c) }) }
impl Drop for TempBrush { fn drop(&mut self) { unsafe { let _ = DeleteObject(self.0.into()); } } }

fn label(name: &str) -> &str {
    let cut = name.len().saturating_sub(4);
    if name.get(cut..).is_some_and(|e| e.eq_ignore_ascii_case(".exe")) { &name[..cut] } else { name }
}

fn low(v: usize) -> i32 { (v & 0xFFFF) as i32 }

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_COMMAND => match low(wp.0) {
                OPEN => { app(|a| a.show()); }
                id if id == IDCANCEL.0 => { let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); } // Esc
                QUIT => { let _ = DestroyWindow(hwnd); }
                id if (wp.0 >> 16) as u32 == BN_CLICKED => { app(|a| a.command(id)); }
                _ => {}
            },
            WM_HSCROLL => {
                let id = GetDlgCtrlID(HWND(lp.0 as _));
                app(|a| {
                    a.slider_labels();
                    if low(wp.0) as u32 == TB_ENDTRACK {
                        let v = a.slider(id);
                        if id == FAN_SLIDER { a.command(FAN_FIXED); } else { a.apply("Ladelimit", |g| g.set_charge_stop(v)); }
                    }
                });
            }
            WM_NOTIFY => {
                let h = &*(lp.0 as *const NMHDR);
                let id = h.idFrom as i32;
                if h.code == NM_CUSTOMDRAW && [QUIET, NORMAL, BOOST, FAN_AUTO, FAN_CURVE, FAN_FIXED, FAN_MAX, FAN_RESET, LEAN_OFF, LEAN, ULTRA].contains(&id) {
                    let d = &*(lp.0 as *const NMCUSTOMDRAW);
                    // Also needed while the app state is busy, so the colours are read without it if necessary.
                    if d.dwDrawStage == CDDS_PREPAINT { draw_button(app(|a| a.colors).unwrap_or_else(colors), d); return LRESULT(CDRF_SKIPDEFAULT as isize); }
                } else if h.code == LVN_ITEMCHANGED && id == LEAN_LIST {
                    let n = &*(lp.0 as *const NMLISTVIEW);
                    let (old, new) = ((n.uOldState >> 12) & 0xF, (n.uNewState >> 12) & 0xF);
                    if old != 0 && new != 0 && old != new { app(|a| a.list_ticked(n.iItem, new == 2)); }
                }
            }
            WM_CTLCOLORSTATIC => {
                let id = GetDlgCtrlID(HWND(lp.0 as _));
                let hdc = HDC(wp.0 as _);
                let c = app(|a| a.colors).unwrap_or_else(colors);
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, if [RPM, COUNTS, PROFILE_HINT, LEAN_HINT, COL_COUNT, COL_HANDLES].contains(&id) { c.muted } else { c.text });
                SetDCBrushColor(hdc, c.back);
                return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
            }
            WM_ERASEBKGND => {
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                FillRect(HDC(wp.0 as _), &r, CreateTemp(app(|a| a.colors).unwrap_or_else(colors).back).0);
                return LRESULT(1);
            }
            WM_TIMER if wp.0 == TIMER_STATUS => { app(|a| a.refresh()); }
            WM_TIMER if wp.0 == TIMER_BLOCK => { app(|a| a.block()); }
            WM_TIMER if wp.0 == TIMER_FAN_GUARD => { app(|a| a.fan_guard()); }
            WM_LEAN_DONE => {
                let (text, spared) = *Box::from_raw(lp.0 as *mut (String, BTreeSet<u32>));
                app(|a| { a.lean_busy = false; a.mode = procs::mode(); a.spared = spared; a.fill_list(); a.refresh(); a.text(MESSAGE, &text); });
            }
            WM_TRAY => match lp.0 as u32 {
                WM_LBUTTONUP => { app(|a| a.show()); }
                WM_RBUTTONUP => tray_menu(hwnd),
                _ => {}
            },
            WM_SETTINGCHANGE => { app(|a| a.restyle()); }
            WM_POWERBROADCAST => {
                if wp.0 as u32 == PBT_APMRESUMEAUTOMATIC { app(|a| a.restore_curve()); }
                return LRESULT(1);
            }
            WM_DPICHANGED => {
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                app(|a| a.layout());
            }
            WM_CLOSE => {
                let _ = KillTimer(Some(hwnd), TIMER_STATUS);
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            WM_ENDSESSION if wp.0 != 0 => { app(|a| a.leave_safely()); }
            WM_DESTROY => { app(|a| a.leave_safely()); PostQuitMessage(0); }
            m if m == taskbar_created() => { app(|a| a.tray(NIM_ADD)); }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

/// Explorer sends this after a restart; tray icons have to be added again then.
fn taskbar_created() -> u32 {
    static M: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

fn main() -> windows::core::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    unsafe {
        let elevated = IsUserAnAdmin().as_bool();
        // --ansicht shows the window without admin rights; everything that controls hardware is disabled.
        if !elevated && !has("--ansicht") {
            let exe = std::env::current_exe().unwrap_or_default();
            ShellExecuteW(None, w!("runas"), &HSTRING::from(exe.as_os_str()), &HSTRING::from(args.join(" ")), None, SW_SHOWNORMAL);
            return Ok(());
        }
        let class = w!("KolibriFenster");
        let _once = CreateMutexW(None, false, if elevated { w!("KolibriEinzeln") } else { w!("KolibriAnsicht") })?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(h) = FindWindowW(class, None) { let _ = PostMessageW(Some(h), WM_COMMAND, WPARAM(OPEN as usize), LPARAM(0)); }
            return Ok(());
        }
        hw::init_com()?;
        let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_BAR_CLASSES | ICC_LISTVIEW_CLASSES | ICC_STANDARD_CLASSES });
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let icon = CreateIconFromResourceEx(include_bytes!("../assets/icon.png"), true, 0x30000, 0, 0, LR_DEFAULTCOLOR)?;
        let wc = WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: instance, lpszClassName: class, hIcon: icon, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(WS_EX_CONTROLPARENT, class, w!("Kolibri"), STYLE, 0, 0, 0, 0, None, None, Some(instance), None)?;

        let child = |class: PCWSTR, text: PCWSTR, style: u32, id: i32| {
            CreateWindowExW(WINDOW_EX_STYLE(0), class, text, WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style), 0, 0, 0, 0, Some(hwnd), Some(HMENU(id as _)), Some(instance), None)
        };
        let (group, tab) = (WS_GROUP.0, WS_TABSTOP.0);
        let segment = BS_AUTORADIOBUTTON as u32 | BS_PUSHLIKE as u32;
        for id in [TEMP, RPM, COUNTS] { child(WC_STATICW, w!(""), 0, id)?; }
        child(WC_STATICW, w!("Leistung"), group, HEADING)?;
        child(WC_BUTTONW, w!("Leise"), segment | group | tab, QUIET)?;
        child(WC_BUTTONW, w!("Normal"), segment, NORMAL)?;
        child(WC_BUTTONW, w!("Boost"), segment, BOOST)?;
        child(WC_STATICW, w!(""), group, PROFILE_HINT)?;
        child(WC_STATICW, w!("Lüfter"), group, HEADING + 1)?;
        child(WC_BUTTONW, w!("Automatik"), segment | group | tab, FAN_AUTO)?;
        child(WC_BUTTONW, w!("Kurve"), segment, FAN_CURVE)?;
        child(WC_BUTTONW, w!("Fest"), segment, FAN_FIXED)?;
        child(WC_BUTTONW, w!("Maximum"), segment, FAN_MAX)?;
        child(WC_STATICW, w!(""), group, FAN_LABEL)?;
        child(TRACKBAR_CLASSW, w!("Feste Drehzahl"), tab | TBS_NOTICKS, FAN_SLIDER)?;
        child(WC_BUTTONW, w!("Zurücksetzen"), tab | BS_PUSHBUTTON as u32, FAN_RESET)?;
        curve::register(instance)?;
        child(w!("KolibriKurve"), w!("Lüfterkurve"), tab, FAN_CHART)?;
        for id in [FAN_RESET, FAN_CHART] { let _ = ShowWindow(GetDlgItem(Some(hwnd), id)?, SW_HIDE); }
        child(WC_STATICW, w!("Akku"), group, HEADING + 2)?;
        child(WC_STATICW, w!(""), 0, CHARGE_LABEL)?;
        child(TRACKBAR_CLASSW, w!("Ladelimit"), tab | TBS_NOTICKS, CHARGE_SLIDER)?;
        child(WC_STATICW, w!("Schlank-Modus"), group, HEADING + 3)?;
        child(WC_BUTTONW, w!("Aus"), segment | group | tab, LEAN_OFF)?;
        child(WC_BUTTONW, w!("Schlank"), segment, LEAN)?;
        child(WC_BUTTONW, w!("Ultra"), segment, ULTRA)?;
        child(WC_STATICW, w!(""), group, LEAN_HINT)?;
        child(WC_STATICW, w!("Beenden"), 0, HEADING + 4)?;
        for (id, t) in [(COL_COUNT, w!("Anzahl")), (COL_HANDLES, w!("Handles"))] { child(WC_STATICW, t, SS_RIGHT, id)?; }
        child(WC_LISTVIEWW, w!("Programme"), tab | LVS_NOCOLUMNHEADER | LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS, LEAN_LIST)?;
        child(WC_STATICW, w!(""), 0, MESSAGE)?;

        let dpi = GetDpiForWindow(hwnd);
        let mut r = RECT { left: 0, top: 0, right: WIDTH * dpi as i32 / 96, bottom: HEIGHT * dpi as i32 / 96 };
        AdjustWindowRectExForDpi(&mut r, STYLE, false, WS_EX_CONTROLPARENT, dpi)?;
        let mut work = RECT::default();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut _ as _), Default::default())?;
        let (w, h, gap) = (r.right - r.left, r.bottom - r.top, 12 * dpi as i32 / 96);
        SetWindowPos(hwnd, None, work.right - w - gap, (work.bottom - h - gap).max(work.top), w, h, SWP_NOZORDER | SWP_NOACTIVATE)?;

        APP.with(|a| *a.borrow_mut() = Some(App {
            hwnd, elevated, gb: None, status: None, profile: None, ticked: procs::load_ticked(), rows: vec![], lean_busy: false, mode: procs::mode(), spared: BTreeSet::new(),
            closed_gcc: false, curve: curve::load().0, point: 5, stored: None, chart: false, colors: colors(), fonts: vec![], icon,
        }));
        app(|a| {
            a.send(FAN_SLIDER, TBM_SETRANGE, 0, (hw::FAN_MIN_PERCENT as isize) | (99 << 16));
            a.send(FAN_SLIDER, TBM_SETPOS, 0, 60);
            a.send(CHARGE_SLIDER, TBM_SETRANGE, 0, 60 | (100 << 16));
            let ex = (LVS_EX_CHECKBOXES | LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize;
            a.send(LEAN_LIST, LVM_SETEXTENDEDLISTVIEWSTYLE, 0, ex);
            for (i, name) in ["Programm", "Anzahl", "Handles"].into_iter().enumerate() {
                let mut t: Vec<u16> = name.encode_utf16().chain([0]).collect();
                let c = LVCOLUMNW { mask: LVCF_TEXT | LVCF_FMT, fmt: if i == 0 { LVCFMT_LEFT } else { LVCFMT_RIGHT }, pszText: PWSTR(t.as_mut_ptr()), ..Default::default() };
                a.send(LEAN_LIST, LVM_INSERTCOLUMNW, i, &c as *const _ as isize);
            }
            a.layout();
            a.restyle();
            a.slider_labels();
            a.tray(NIM_ADD);
            // A fixed speed left behind by a crash gets its watchdog back.
            a.refresh();
            a.restore_curve();
            if matches!(a.status, Some(Status { fan: Fan::Fixed(_), .. })) { SetTimer(Some(hwnd), TIMER_FAN_GUARD, 3000, None); }
            // Closes politely what started before this app did, then the block takes over.
            if a.mode == Mode::Ultra { a.switch(Mode::Ultra); }
            if !has("--tray") { a.show(); }
        });

        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            if !IsDialogMessageW(hwnd, &m).as_bool() { let _ = TranslateMessage(&m); DispatchMessageW(&m); }
        }
        // Release the WMI connection here. Left to thread cleanup it blocks and the process never ends.
        drop(APP.with(|a| a.take()));
        Ok(())
    }
}
