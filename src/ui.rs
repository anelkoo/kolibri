//! Colours and painting. The controls stay native, so keyboard and screen readers keep working.
use std::cell::Cell;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::GdiPlus::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

#[derive(Clone, Copy)]
pub struct Colors {
    pub back: COLORREF, pub card: COLORREF, pub control: COLORREF, pub text: COLORREF, pub muted: COLORREF,
    pub accent: COLORREF, pub on_accent: COLORREF, pub dark: bool,
}

thread_local!(static COLORS: Cell<Colors> = Cell::new(read_colors()));
pub fn colors() -> Colors { COLORS.get() }
pub fn reload_colors() { COLORS.set(read_colors()); }

fn rgb(v: u32) -> COLORREF { COLORREF((v >> 16) | (v & 0xFF00) | ((v & 0xFF) << 16)) }

fn read_colors() -> Colors {
    unsafe {
        let mut hc = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
        let _ = SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, Some(&mut hc as *mut _ as _), Default::default());
        if hc.dwFlags.contains(HCF_HIGHCONTRASTON) {
            let c = |i| COLORREF(GetSysColor(i));
            return Colors { back: c(COLOR_WINDOW), card: c(COLOR_WINDOW), control: c(COLOR_BTNFACE), text: c(COLOR_WINDOWTEXT), muted: c(COLOR_WINDOWTEXT),
                accent: c(COLOR_HIGHLIGHT), on_accent: c(COLOR_HIGHLIGHTTEXT), dark: false };
        }
        let (mut light, mut size) = (1u32, 4u32);
        let _ = RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some(&mut light as *mut _ as _), Some(&mut size));
        if light == 0 {
            Colors { back: rgb(0x1C1C1E), card: rgb(0x2A2A2D), control: rgb(0x3A3A3E), text: rgb(0xF2F2F7), muted: rgb(0xAEAEB2), accent: rgb(0x4CC2FF), on_accent: rgb(0x000000), dark: true }
        } else {
            Colors { back: rgb(0xF3F3F6), card: rgb(0xFFFFFF), control: rgb(0xE4E4EA), text: rgb(0x1D1D1F), muted: rgb(0x5F5F64), accent: rgb(0x0067C0), on_accent: rgb(0xFFFFFF), dark: false }
        }
    }
}

/// Converts a length at 100 % scaling to pixels.
pub fn px(hwnd: HWND, v: i32) -> i32 { v * unsafe { GetDpiForWindow(hwnd) } as i32 / 96 }

/// Text, bold text, the big temperature, small text.
pub fn fonts(hwnd: HWND) -> Vec<HFONT> {
    [(14, 400), (14, 600), (36, 600), (12, 400)].into_iter().map(|(size, weight)| unsafe {
        CreateFontW(-px(hwnd, size), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI Variable Text"))
    }).collect()
}

pub fn start() {
    let mut token = 0;
    unsafe { GdiplusStartup(&mut token, &GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() }, std::ptr::null_mut()); }
}

/// Smooth shapes through GDI+. Drop it before drawing text with GDI.
pub struct Painter(*mut GpGraphics);

impl Drop for Painter { fn drop(&mut self) { unsafe { GdipDeleteGraphics(self.0); } } }

fn argb(c: COLORREF) -> u32 { 0xFF00_0000 | (c.0 & 0xFF) << 16 | (c.0 & 0xFF00) | (c.0 >> 16) & 0xFF }

impl Painter {
    pub fn new(dc: HDC) -> Self {
        let mut g = std::ptr::null_mut();
        unsafe {
            GdipCreateFromHDC(dc, &mut g);
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
        }
        Self(g)
    }

    fn shape(&self, r: &RECT, inset: f32, radius: i32, then: impl FnOnce(*mut GpPath)) {
        let (x, y) = (r.left as f32 + inset, r.top as f32 + inset);
        let (w, h) = ((r.right - r.left) as f32 - 2.0 * inset, (r.bottom - r.top) as f32 - 2.0 * inset);
        let d = (2.0 * (radius as f32 - inset)).clamp(1.0, w.min(h).max(1.0));
        unsafe {
            let mut path = std::ptr::null_mut();
            GdipCreatePath(FillModeAlternate, &mut path);
            for (cx, cy, start) in [(x, y, 180.0), (x + w - d, y, 270.0), (x + w - d, y + h - d, 0.0), (x, y + h - d, 90.0)] { GdipAddPathArc(path, cx, cy, d, d, start, 90.0); }
            GdipClosePathFigure(path);
            then(path);
            GdipDeletePath(path);
        }
    }

    pub fn fill(&self, r: &RECT, radius: i32, c: COLORREF) {
        self.shape(r, 0.0, radius, |path| unsafe {
            let mut brush = std::ptr::null_mut();
            GdipCreateSolidFill(argb(c), &mut brush);
            GdipFillPath(self.0, brush as _, path);
            GdipDeleteBrush(brush as _);
        });
    }

    fn pen(c: COLORREF, width: i32) -> *mut GpPen {
        let mut pen = std::ptr::null_mut();
        unsafe { GdipCreatePen1(argb(c), width as f32, UnitPixel, &mut pen); }
        pen
    }

    pub fn outline(&self, r: &RECT, radius: i32, width: i32, c: COLORREF) {
        self.shape(r, width as f32 / 2.0, radius, |path| unsafe {
            let pen = Self::pen(c, width);
            GdipDrawPath(self.0, pen, path);
            GdipDeletePen(pen);
        });
    }

    pub fn lines(&self, points: &[POINT], width: i32, c: COLORREF, dashed: bool) {
        let p: Vec<PointF> = points.iter().map(|p| PointF { X: p.x as f32, Y: p.y as f32 }).collect();
        unsafe {
            let pen = Self::pen(c, width);
            if dashed { GdipSetPenDashStyle(pen, DashStyleDash); }
            GdipDrawLines(self.0, pen, p.as_ptr(), p.len() as i32);
            GdipDeletePen(pen);
        }
    }

    pub fn dot(&self, p: POINT, radius: i32, c: COLORREF) {
        self.fill(&RECT { left: p.x - radius, top: p.y - radius, right: p.x + radius, bottom: p.y + radius }, radius, c);
    }
}

pub fn flat(dc: HDC, r: &RECT, c: COLORREF) {
    unsafe {
        SetDCBrushColor(dc, c);
        FillRect(dc, r, HBRUSH(GetStockObject(DC_BRUSH).0));
    }
}

pub fn text(dc: HDC, s: &str, mut r: RECT, c: COLORREF, align: DRAW_TEXT_FORMAT) {
    // DT_PATH_ELLIPSIS looks past the end of the text, so there is room and a zero behind it.
    let len = s.encode_utf16().count();
    let mut wide: Vec<u16> = s.encode_utf16().chain([0; 8]).collect();
    unsafe {
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, c);
        // Of a long path the last part matters most.
        let cut = if s.contains('\\') { DT_PATH_ELLIPSIS } else { DT_END_ELLIPSIS };
        DrawTextW(dc, &mut wide[..len], &mut r, align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | cut);
    }
}

/// Draws in memory first and copies the result, so nothing flickers. The closure draws from 0,0.
pub fn offscreen(target: HDC, r: &RECT, draw: impl FnOnce(HDC, RECT)) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w <= 0 || h <= 0 { return; }
    unsafe {
        let dc = CreateCompatibleDC(Some(target));
        let bitmap = CreateCompatibleBitmap(target, w, h);
        let old = SelectObject(dc, bitmap.into());
        let font = SelectObject(dc, GetCurrentObject(target, OBJ_FONT));
        draw(dc, RECT { left: 0, top: 0, right: w, bottom: h });
        let _ = BitBlt(target, r.left, r.top, w, h, Some(dc), 0, 0, SRCCOPY);
        SelectObject(dc, font);
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
    }
}

pub fn paint(hwnd: HWND, draw: impl FnOnce(HDC, RECT)) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut r = RECT::default();
        let _ = GetClientRect(hwnd, &mut r);
        offscreen(dc, &r, draw);
        let _ = EndPaint(hwnd, &ps);
    }
}

pub struct Look<'a> { pub label: &'a str, pub checked: bool, pub disabled: bool, pub hot: bool, pub focus: bool }

/// A push button, or one part of a segmented control if `ends` says whether it is the first and last part.
pub fn button(dc: HDC, r: RECT, scale: impl Fn(i32) -> i32, surface: COLORREF, look: Look, ends: Option<(bool, bool)>) {
    let c = colors();
    flat(dc, &r, surface);
    let p = Painter::new(dc);
    let mut pill = r;
    if let Some((first, last)) = ends {
        // The trough runs past the inner edges, where the neighbours continue it.
        let more = scale(20);
        p.fill(&RECT { left: if first { r.left } else { r.left - more }, right: if last { r.right } else { r.right + more }, ..r }, scale(8), c.control);
        let i = scale(3);
        pill = RECT { left: r.left + i, top: r.top + i, right: r.right - i, bottom: r.bottom - i };
    } else {
        p.fill(&r, scale(8), c.control);
    }
    if look.checked && !look.disabled { p.fill(&pill, scale(6), c.accent); }
    let on = look.checked && !look.disabled;
    if look.hot && !on && !look.disabled { p.outline(&pill, scale(6), scale(1).max(1), c.muted); }
    if look.focus { p.outline(&pill, scale(6), scale(2), if on { c.on_accent } else { c.text }); }
    drop(p);
    text(dc, look.label, r, if on { c.on_accent } else if look.disabled { c.muted } else { c.text }, DT_CENTER);
}

pub struct Row<'a> { pub cells: [&'a str; 3], pub right: [i32; 2], pub checked: bool, pub selected: bool, pub focus: bool, pub locked: bool }

/// Width of the checkbox column, also the area that reacts to a click.
pub const CHECK_WIDTH: i32 = 30;

pub struct Section<'a> { pub bold: HFONT, pub title: &'a str, pub note: &'a str, pub count: &'a str, pub right: i32, pub open: bool, pub focus: bool }

/// Heading of a category inside the list, with an arrow that shows whether it is open.
pub fn section(dc: HDC, r: RECT, scale: impl Fn(i32) -> i32, s: Section) {
    let c = colors();
    flat(dc, &r, c.card);
    let mut size = SIZE::default();
    let wide: Vec<u16> = s.title.encode_utf16().collect();
    let p = Painter::new(dc);
    let (x, y, d) = (r.left + scale(CHECK_WIDTH) / 2, (r.top + r.bottom) / 2, scale(4));
    let at = |dx: i32, dy: i32| POINT { x: x + dx, y: y + dy };
    let arrow = if s.open { [at(-d, -d / 2), at(0, d / 2), at(d, -d / 2)] } else { [at(-d / 2, -d), at(d / 2, 0), at(-d / 2, d)] };
    p.lines(&arrow, scale(2), c.muted, false);
    if s.focus { p.outline(&RECT { top: r.top + scale(1), bottom: r.bottom - scale(1), right: s.right + scale(8), ..r }, scale(6), scale(2), c.accent); }
    drop(p);
    let left = r.left + scale(CHECK_WIDTH + 2);
    unsafe {
        let normal = SelectObject(dc, s.bold.into());
        let _ = GetTextExtentPoint32W(dc, &wide, &mut size);
        text(dc, s.title, RECT { left, ..r }, c.text, DT_LEFT);
        SelectObject(dc, normal);
    }
    text(dc, s.count, RECT { left, right: s.right, ..r }, c.muted, DT_RIGHT);
    text(dc, s.note, RECT { left: left + scale(12) + size.cx, right: s.right - scale(140), ..r }, c.muted, DT_LEFT);
}

fn check_box(p: &Painter, left: i32, mid: i32, scale: &impl Fn(i32) -> i32, checked: bool, locked: bool) {
    let c = colors();
    let size = scale(16);
    let b = RECT { left, top: mid - size / 2, right: left + size, bottom: mid - size / 2 + size };
    if checked {
        p.fill(&b, scale(4), if locked { c.muted } else { c.accent });
        let at = |x: i32, y: i32| POINT { x: b.left + size * x / 16, y: b.top + size * y / 16 };
        p.lines(&[at(4, 8), at(7, 11), at(12, 5)], scale(2), if locked { c.card } else { c.on_accent }, false);
    } else {
        p.outline(&b, scale(4), scale(1).max(1), c.muted);
    }
}

/// A checkbox with its text, outside of the list.
pub fn check(dc: HDC, r: RECT, scale: impl Fn(i32) -> i32, surface: COLORREF, look: Look) {
    let c = colors();
    flat(dc, &r, surface);
    let p = Painter::new(dc);
    check_box(&p, r.left + scale(2), (r.top + r.bottom) / 2, &scale, look.checked, look.disabled);
    if look.focus { p.outline(&r, scale(6), scale(2), c.text); }
    drop(p);
    text(dc, look.label, RECT { left: r.left + scale(28), ..r }, if look.disabled { c.muted } else { c.text }, DT_LEFT);
}

pub fn row(dc: HDC, r: RECT, scale: impl Fn(i32) -> i32, row: Row) {
    let c = colors();
    flat(dc, &r, c.card);
    let p = Painter::new(dc);
    let body = RECT { top: r.top + scale(1), bottom: r.bottom - scale(1), right: row.right[1] + scale(8), ..r };
    if row.selected { p.fill(&body, scale(6), c.control); }
    if row.focus { p.outline(&body, scale(6), scale(2), c.accent); }
    check_box(&p, r.left + (scale(CHECK_WIDTH) - scale(16)) / 2, (r.top + r.bottom) / 2, &scale, row.checked, row.locked);
    drop(p);
    let color = if row.locked { c.muted } else { c.text };
    text(dc, row.cells[0], RECT { left: r.left + scale(CHECK_WIDTH + 2), right: row.right[0] - scale(60), ..r }, color, DT_LEFT);
    for i in 0..2 { text(dc, row.cells[i + 1], RECT { left: row.right[i] - scale(80), right: row.right[i], ..r }, color, DT_RIGHT); }
}
