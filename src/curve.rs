//! The user's own fan curve: rules, file format and the chart it is edited in.
use crate::procs;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

pub const POINTS: usize = 15;
/// The temperatures the firmware ships with, 3 °C apart. Only the speeds can be changed.
pub const TEMPS: [u8; POINTS] = [0, 50, 53, 56, 59, 62, 65, 68, 71, 74, 77, 80, 83, 86, 89];
/// The firmware's own speeds in percent.
pub const DEFAULT: Curve = [25, 30, 35, 40, 45, 50, 55, 60, 65, 70, 75, 80, 85, 90, 100];
/// Speeds in percent, one per temperature.
pub type Curve = [u8; POINTS];

/// Lowest speed allowed at a point. Nothing watches the temperature while the curve is active.
pub fn floor(i: usize) -> u8 {
    match TEMPS[i] { 86.. => 80, 80.. => 50, _ => 25 }
}

/// Moves one point and takes its neighbours along, so hotter never means slower.
pub fn set_point(c: &mut Curve, i: usize, percent: i32) {
    let v = percent.clamp(floor(i) as i32, 100) as u8;
    for (j, p) in c.iter_mut().enumerate() {
        *p = if j < i { (*p).min(v) } else if j > i { (*p).max(v) } else { v };
    }
}

/// First line the 15 speeds, second line "an" if the curve is in use.
pub fn parse(text: &str) -> Option<(Curve, bool)> {
    let mut lines = text.lines();
    let v: Vec<u8> = lines.next()?.split_whitespace().map(|n| n.parse().ok()).collect::<Option<_>>()?;
    let c: Curve = v.try_into().ok()?;
    let valid = c.is_sorted() && c[POINTS - 1] <= 100 && (0..POINTS).all(|i| c[i] >= floor(i));
    valid.then(|| (c, lines.next() == Some("an")))
}

/// A missing or damaged file gives the firmware's speeds, not in use.
pub fn load() -> (Curve, bool) {
    std::fs::read_to_string(procs::data_file("kurve.txt")).ok().and_then(|t| parse(&t)).unwrap_or((DEFAULT, false))
}

pub fn save(c: &Curve, active: bool) -> std::io::Result<()> {
    let speeds = c.map(|p| p.to_string()).join(" ");
    procs::save("kurve.txt", &format!("{speeds}\n{}\n", if active { "an" } else { "aus" }))
}

pub fn register(instance: HINSTANCE) -> Result<()> {
    unsafe {
        let wc = WNDCLASSW { lpfnWndProc: Some(chart_proc), hInstance: instance, lpszClassName: w!("KolibriKurve"), hCursor: LoadCursorW(None, IDC_HAND)?, ..Default::default() };
        RegisterClassW(&wc);
    }
    Ok(())
}

/// Plot area inside the chart: room for "100 %" on the left and the temperatures below.
struct Plot { left: i32, top: i32, width: i32, height: i32 }

impl Plot {
    fn of(r: &RECT, dpi: i32) -> Self {
        let s = |v: i32| v * dpi / 96;
        Self { left: s(44), top: s(10), width: r.right - s(44 + 12), height: r.bottom - s(10 + 24) }
    }
    fn x(&self, i: usize) -> i32 { self.left + self.width * i as i32 / (POINTS as i32 - 1) }
    fn y(&self, percent: u8) -> i32 { self.top + self.height * (100 - percent as i32) / 100 }
    fn point_at(&self, x: i32) -> usize {
        let step = self.width / (POINTS as i32 - 1);
        ((x - self.left + step / 2).max(0) / step.max(1)).min(POINTS as i32 - 1) as usize
    }
    fn percent_at(&self, y: i32) -> i32 { 100 - (y - self.top) * 100 / self.height.max(1) }
}

fn plot(hwnd: HWND) -> Plot {
    unsafe {
        let mut r = RECT::default();
        let _ = GetClientRect(hwnd, &mut r);
        Plot::of(&r, windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) as i32)
    }
}

unsafe extern "system" fn chart_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let (mx, my) = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
        match msg {
            WM_GETDLGCODE => return LRESULT(DLGC_WANTARROWS as isize),
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => paint(hwnd),
            WM_SETFOCUS | WM_KILLFOCUS => { let _ = InvalidateRect(Some(hwnd), None, false); }
            WM_LBUTTONDOWN => {
                let _ = SetFocus(Some(hwnd));
                SetCapture(hwnd);
                let p = plot(hwnd);
                crate::app(|a| a.edit_curve(p.point_at(mx), Some(p.percent_at(my))));
            }
            WM_MOUSEMOVE if GetCapture() == hwnd => {
                let p = plot(hwnd);
                crate::app(|a| a.edit_curve(a.point, Some(p.percent_at(my))));
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                crate::app(|a| a.apply_curve());
            }
            WM_KEYDOWN => {
                crate::app(|a| {
                    let (i, v) = (a.point, a.curve[a.point] as i32);
                    match VIRTUAL_KEY(wp.0 as u16) {
                        VK_LEFT => a.edit_curve(i.saturating_sub(1), None),
                        VK_RIGHT => a.edit_curve((i + 1).min(POINTS - 1), None),
                        VK_UP => a.edit_curve(i, Some(v + 1)),
                        VK_DOWN => a.edit_curve(i, Some(v - 1)),
                        VK_PRIOR => a.edit_curve(i, Some(v + 10)),
                        VK_NEXT => a.edit_curve(i, Some(v - 10)),
                        _ => {}
                    }
                });
            }
            // Written once the key is released, not on every repeat.
            WM_KEYUP if [VK_UP, VK_DOWN, VK_PRIOR, VK_NEXT].contains(&VIRTUAL_KEY(wp.0 as u16)) => { crate::app(|a| a.apply_curve()); }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

fn paint(hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let screen = BeginPaint(hwnd, &mut ps);
        let mut r = RECT::default();
        let _ = GetClientRect(hwnd, &mut r);
        // Drawn off screen first, otherwise it flickers while dragging.
        let dc = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, r.right, r.bottom);
        let old_bitmap = SelectObject(dc, bitmap.into());
        crate::app(|a| draw(dc, &r, &plot(hwnd), a, GetFocus() == hwnd));
        let _ = BitBlt(screen, 0, 0, r.right, r.bottom, Some(dc), 0, 0, SRCCOPY);
        SelectObject(dc, old_bitmap);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe fn draw(dc: HDC, r: &RECT, p: &Plot, a: &crate::App, focused: bool) {
    unsafe {
        let c = a.colors;
        let s = |v: i32| v * windows::Win32::UI::HiDpi::GetDpiForWindow(a.hwnd) as i32 / 96;
        let old_font = SelectObject(dc, a.fonts[3].into());
        let (old_pen, old_brush) = (SelectObject(dc, GetStockObject(DC_PEN)), SelectObject(dc, GetStockObject(DC_BRUSH)));
        SetDCBrushColor(dc, c.back);
        FillRect(dc, r, HBRUSH(GetStockObject(DC_BRUSH).0));
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, c.muted);
        SetDCPenColor(dc, c.control);
        for percent in [0u8, 50, 100] {
            let y = p.y(percent);
            let _ = MoveToEx(dc, p.left, y, None);
            let _ = LineTo(dc, p.left + p.width, y);
            let mut t: Vec<u16> = format!("{percent} %").encode_utf16().collect();
            DrawTextW(dc, &mut t, &mut RECT { left: 0, top: y - s(9), right: p.left - s(8), bottom: y + s(9) }, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
        }
        for i in [1, 5, 9, 13] {
            let mut t: Vec<u16> = format!("{} °C", TEMPS[i]).encode_utf16().collect();
            let top = p.top + p.height + s(4);
            DrawTextW(dc, &mut t, &mut RECT { left: p.x(i) - s(30), top, right: p.x(i) + s(30), bottom: top + s(18) }, DT_CENTER | DT_SINGLELINE);
        }
        let line: Vec<POINT> = (0..POINTS).map(|i| POINT { x: p.x(i), y: p.y(a.curve[i]) }).collect();
        let pen = CreatePen(PS_SOLID, s(2), c.accent);
        SelectObject(dc, pen.into());
        let _ = Polyline(dc, &line);
        for (i, q) in line.iter().enumerate() {
            let selected = i == a.point;
            // The selected point is bigger and hollow, so it does not depend on colour.
            SetDCBrushColor(dc, if selected { c.back } else { c.accent });
            let d = s(if selected { 6 } else { 3 });
            let _ = Ellipse(dc, q.x - d, q.y - d, q.x + d + 1, q.y + d + 1);
        }
        if focused {
            SelectObject(dc, GetStockObject(DC_PEN));
            SetDCPenColor(dc, c.text);
            SelectObject(dc, GetStockObject(NULL_BRUSH));
            let _ = Rectangle(dc, 0, 0, r.right, r.bottom);
        }
        SelectObject(dc, old_pen);
        SelectObject(dc, old_brush);
        SelectObject(dc, old_font);
        let _ = DeleteObject(pen.into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_a_point_keeps_the_curve_rising() {
        let mut c = DEFAULT;
        set_point(&mut c, 7, 90);
        assert_eq!(c, [25, 30, 35, 40, 45, 50, 55, 90, 90, 90, 90, 90, 90, 90, 100]);
        set_point(&mut c, 7, 33);
        assert_eq!(c[..8], [25, 30, 33, 33, 33, 33, 33, 33]);
        assert!(c.is_sorted());
    }

    #[test]
    fn hot_points_keep_a_minimum_speed() {
        let mut c = DEFAULT;
        for i in (0..POINTS).rev() { set_point(&mut c, i, -50); }
        assert_eq!(c, [25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 25, 50, 50, 80, 80]);
        set_point(&mut c, 0, 500);
        assert_eq!(c, [100; POINTS]);
    }

    #[test]
    fn only_a_safe_file_is_accepted() {
        let line = DEFAULT.map(|p| p.to_string()).join(" ");
        assert_eq!(parse(&format!("{line}\nan\n")), Some((DEFAULT, true)));
        assert_eq!(parse(&format!("{line}\naus\n")), Some((DEFAULT, false)));
        for bad in ["", "25 30", "0 0 0 0 0 0 0 0 0 0 0 0 0 0 0", "25 25 25 25 25 25 25 25 25 25 25 25 25 25 25",
            "25 30 35 40 45 50 55 60 65 70 75 80 85 90 101", "25 90 35 40 45 50 55 60 65 70 75 80 85 90 100", "a b"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn clicks_hit_the_nearest_point() {
        let p = Plot { left: 40, top: 10, width: 280, height: 100 };
        for i in 0..POINTS { assert_eq!(p.point_at(p.x(i)), i); assert_eq!(p.point_at(p.x(i) + 8), i); }
        assert_eq!((p.point_at(-50), p.point_at(9999)), (0, POINTS - 1));
        assert_eq!((p.percent_at(p.y(100)), p.percent_at(p.y(35))), (100, 35));
    }
}
