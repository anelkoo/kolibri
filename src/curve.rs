//! The user's own fan curve: rules, file format and the chart it is edited in.
use crate::{procs, ui};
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
    fn of(r: &RECT, s: impl Fn(i32) -> i32) -> Self {
        Self { left: s(44), top: s(10), width: r.right - s(44 + 12), height: r.bottom - s(10 + 24) }
    }
    fn x(&self, i: usize) -> i32 { self.left + self.width * i as i32 / (POINTS as i32 - 1) }
    fn y(&self, percent: u8) -> i32 { self.top + self.height * (100 - percent as i32) / 100 }
    fn point_at(&self, x: i32) -> usize {
        let step = self.width / (POINTS as i32 - 1);
        ((x - self.left + step / 2).max(0) / step.max(1)).min(POINTS as i32 - 1) as usize
    }
    fn percent_at(&self, y: i32) -> i32 { 100 - (y - self.top) * 100 / self.height.max(1) }
    /// Where a measured temperature lies between the points.
    fn x_of_temp(&self, t: u16) -> i32 {
        let t = (t as i32).min(TEMPS[POINTS - 1] as i32);
        let i = TEMPS.iter().rposition(|p| *p as i32 <= t).unwrap_or(0).min(POINTS - 2);
        let (a, b) = (TEMPS[i] as i32, TEMPS[i + 1] as i32);
        self.x(i) + (self.x(i + 1) - self.x(i)) * (t - a) / (b - a)
    }
}

fn plot(hwnd: HWND) -> Plot {
    unsafe {
        let mut r = RECT::default();
        let _ = GetClientRect(hwnd, &mut r);
        Plot::of(&r, |v| ui::px(hwnd, v))
    }
}

unsafe extern "system" fn chart_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let (mx, my) = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
        match msg {
            WM_GETDLGCODE => return LRESULT(DLGC_WANTARROWS as isize),
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => ui::paint(hwnd, |dc, r| { crate::app(|a| draw(hwnd, dc, r, a)); }),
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

fn draw(hwnd: HWND, dc: HDC, r: RECT, a: &crate::App) {
    let (c, p, s) = (ui::colors(), plot(hwnd), |v: i32| ui::px(hwnd, v));
    ui::flat(dc, &r, c.card);
    let g = ui::Painter::new(dc);
    let (right, bottom) = (p.left + p.width, p.top + p.height);
    for percent in [0u8, 50, 100] {
        let y = p.y(percent);
        g.lines(&[POINT { x: p.left, y }, POINT { x: right, y }], s(1).max(1), c.control, false);
    }
    // The temperature right now, so it is visible which part of the curve is in use.
    if let Some(status) = a.status {
        let x = p.x_of_temp(status.cpu_temp);
        g.lines(&[POINT { x, y: p.top }, POINT { x, y: bottom }], s(1).max(1), c.text, true);
    }
    let line: Vec<POINT> = (0..POINTS).map(|i| POINT { x: p.x(i), y: p.y(a.curve[i]) }).collect();
    g.lines(&line, s(2), c.accent, false);
    for (i, q) in line.iter().enumerate() {
        // The selected point is bigger and hollow, so it does not depend on colour.
        if i == a.point { g.dot(*q, s(7), c.text); g.dot(*q, s(5), c.card); } else { g.dot(*q, s(3), c.accent); }
    }
    if unsafe { GetFocus() } == hwnd && crate::shows_focus(hwnd) { g.outline(&r, s(6), s(2), c.text); }
    drop(g);
    let old = a.small_font().map(|f| unsafe { SelectObject(dc, f.into()) });
    for percent in [0u8, 50, 100] {
        let y = p.y(percent);
        ui::text(dc, &format!("{percent} %"), RECT { left: 0, top: y - s(9), right: p.left - s(8), bottom: y + s(9) }, c.muted, DT_RIGHT);
    }
    for i in [1, 5, 9, 13] {
        ui::text(dc, &format!("{} °C", TEMPS[i]), RECT { left: p.x(i) - s(30), top: bottom + s(4), right: p.x(i) + s(30), bottom: bottom + s(22) }, c.muted, DT_CENTER);
    }
    if let Some(f) = old { unsafe { SelectObject(dc, f); } }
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
        assert_eq!([p.x_of_temp(0), p.x_of_temp(62), p.x_of_temp(89), p.x_of_temp(200)], [p.x(0), p.x(5), p.x(14), p.x(14)]);
        assert!(p.x_of_temp(63) > p.x(5) && p.x_of_temp(63) < p.x(6));
    }
}
