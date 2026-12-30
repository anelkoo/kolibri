//! Gigabyte firmware (WMI) and Windows power settings.
use crate::curve::{Curve, POINTS, TEMPS};
use windows::Win32::Security::PSECURITY_DESCRIPTOR;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::*;
use windows::Win32::System::Wmi::*;
use windows::core::{BSTR, Error, GUID, HSTRING, Result, w};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Profile { Quiet, Normal, Boost }

impl Profile {
    const NAMES: [(Profile, &str); 3] = [(Profile::Quiet, "leise"), (Profile::Normal, "normal"), (Profile::Boost, "boost")];

    /// The profile chosen last, to be set again after sign-in.
    pub fn load() -> Option<Self> { Self::parse(&std::fs::read_to_string(crate::procs::data_file("profil.txt")).ok()?) }
    fn parse(text: &str) -> Option<Self> { Self::NAMES.iter().find(|(_, n)| *n == text.trim()).map(|(p, _)| *p) }
    pub fn save(self) -> std::io::Result<()> {
        crate::procs::save("profil.txt", Self::NAMES.iter().find(|(p, _)| *p == self).unwrap().1)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fan { Auto, Quiet, Curve, Fixed(u8), Max }

#[derive(Clone, Copy, Debug)]
pub struct Status {
    pub cpu_temp: u16,
    pub rpm: (u16, u16),
    pub fan: Fan,
    pub gpu_140w: bool,
    pub charge_stop: u8,
}

/// Highest duty value GCC uses; it corresponds to 100 %.
const DUTY_MAX: u32 = 229;
pub const FAN_MIN_PERCENT: u8 = 30;
/// A fixed speed is given up in favour of the firmware curve from here on.
pub const FAN_GUARD_TEMP: u16 = 90;

pub fn percent_to_duty(p: u8) -> u8 {
    duty(p.clamp(FAN_MIN_PERCENT, 100))
}
fn duty(p: u8) -> u8 { ((p as u32 * DUTY_MAX + 50) / 100) as u8 }
pub fn duty_to_percent(d: u8) -> u8 {
    ((d as u32 * 100 + DUTY_MAX / 2) / DUTY_MAX).min(100) as u8
}

const OVERLAY_SAVER: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const OVERLAY_BALANCED: GUID = GUID::zeroed();
const OVERLAY_BEST: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);
const SUB_PROCESSOR: GUID = GUID::from_u128(0x54533251_82be_4824_96c1_47b60b740d00);
const BOOST_MODE: GUID = GUID::from_u128(0xbe337238_0d82_4146_a960_4f3749d470c7);

#[link(name = "powrprof", kind = "raw-dylib")]
unsafe extern "system" {
    fn PowerSetActiveOverlayScheme(scheme: GUID) -> u32;
    fn PowerGetActualOverlayScheme(scheme: *mut GUID) -> u32;
}

/// Which profile the current values amount to, or None if something else set them.
pub fn infer(overlay: GUID, gpu_140w: bool, turbo: bool) -> Option<Profile> {
    match (overlay, gpu_140w, turbo) {
        (OVERLAY_SAVER, false, false) => Some(Profile::Quiet),
        (OVERLAY_BALANCED, false, true) => Some(Profile::Normal),
        (OVERLAY_BEST, true, true) => Some(Profile::Boost),
        _ => None,
    }
}

pub fn overlay() -> GUID {
    let mut g = GUID::zeroed();
    unsafe { PowerGetActualOverlayScheme(&mut g) };
    g
}

fn win32(code: u32) -> Result<()> {
    windows::Win32::Foundation::WIN32_ERROR(code).ok()
}

pub fn cpu_turbo() -> bool {
    unsafe {
        let mut scheme: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut scheme).is_err() { return true; }
        let mut v = 2;
        let _ = PowerReadACValueIndex(None, Some(scheme), Some(&SUB_PROCESSOR), Some(&BOOST_MODE), &mut v);
        windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(scheme as _)));
        v != 0
    }
}

/// 0 switches CPU turbo off, 2 is the aggressive mode this laptop ships with.
pub fn set_cpu_boost(mode: u32) -> Result<()> {
    unsafe {
        let mut scheme: *mut GUID = std::ptr::null_mut();
        win32(PowerGetActiveScheme(None, &mut scheme).0)?;
        let r = win32(PowerWriteACValueIndex(None, scheme, Some(&SUB_PROCESSOR), Some(&BOOST_MODE), mode).0)
            .and_then(|_| win32(PowerWriteDCValueIndex(None, scheme, Some(&SUB_PROCESSOR), Some(&BOOST_MODE), mode)))
            .and_then(|_| win32(PowerSetActiveScheme(None, Some(scheme)).0));
        windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(scheme as _)));
        r
    }
}

pub struct Gigabyte { svc: IWbemServices, get: BSTR, set: BSTR }

impl Gigabyte {
    pub fn connect() -> Result<Self> {
        let svc = open_namespace()?;
        Ok(Self { get: instance_path(&svc, "GB_WMIACPI_Get")?, set: instance_path(&svc, "GB_WMIACPI_Set")?, svc })
    }

    fn get(&self, method: &str) -> Result<u16> {
        unsafe {
            let mut out = None;
            self.svc.ExecMethod(&self.get, &BSTR::from(method), WBEM_GENERIC_FLAG_TYPE(0), None, None, Some(&mut out), None)?;
            let out = out.ok_or_else(Error::empty)?;
            let mut v = VARIANT::default();
            out.Get(w!("Data"), 0, &mut v, None, None)?;
            let n = VariantToInt32(&v)?;
            VariantClear(&mut v)?;
            Ok(n as u16)
        }
    }

    fn set(&self, method: &str, value: u8) -> Result<()> {
        let args = set_args(&self.svc, method, &[("Data", value)])?;
        unsafe { self.svc.ExecMethod(&self.set, &BSTR::from(method), WBEM_GENERIC_FLAG_TYPE(0), None, &args, None, None) }
    }

    pub fn status(&self) -> Result<Status> {
        let fan = if self.get("GetFixedFanStatus")? == 1 {
            match duty_to_percent(self.get("GetFixedFanSpeed")? as u8) { 100 => Fan::Max, p => Fan::Fixed(p) }
        } else if self.get("GetStepFanStatus")? == 1 { Fan::Curve } else if self.get("GetAutoFanStatus")? == 1 { Fan::Auto } else { Fan::Quiet };
        Ok(Status {
            cpu_temp: self.get("getCpuTemp")?,
            // The firmware returns the two RPM bytes in swapped order.
            rpm: (self.get("getRpm1")?.swap_bytes(), self.get("getRpm2")?.swap_bytes()),
            fan,
            gpu_140w: self.get("GetDynamicBoostStatus")? == 0,
            charge_stop: self.get("GetChargeStop")? as u8,
        })
    }

    pub fn cpu_temp(&self) -> Result<u16> { self.get("getCpuTemp") }

    pub fn set_profile(&self, p: Profile) -> Result<()> {
        let (overlay, boost, gpu) = match p {
            Profile::Quiet => (OVERLAY_SAVER, 0, 0),
            Profile::Normal => (OVERLAY_BALANCED, 2, 0),
            Profile::Boost => (OVERLAY_BEST, 2, 1),
        };
        // Set is inverted against Get: writing 1 gives 140 W and reads back as 0.
        self.set("SetDynamicBoostStatus", gpu)?;
        set_cpu_boost(boost)?;
        win32(unsafe { PowerSetActiveOverlayScheme(overlay) })?;
        // A speed the user fixed stays; otherwise the firmware curve follows the profile.
        match self.status()?.fan {
            Fan::Fixed(_) | Fan::Max | Fan::Curve => Ok(()),
            _ => self.set_fan(if p == Profile::Quiet { Fan::Quiet } else { Fan::Auto }),
        }
    }

    pub fn set_fan(&self, f: Fan) -> Result<()> {
        let percent = match f {
            Fan::Auto | Fan::Quiet => {
                // Try all three even if one fails, so the fans never stay half switched.
                let r = [self.set("SetFixedFanStatus", 0), self.set("SetStepFanStatus", 0), self.set("SetAutoFanStatus", (f == Fan::Auto) as u8)];
                return r.into_iter().collect();
            }
            Fan::Curve => {
                // The firmware follows the stored curve on its own from here on.
                let r = self.set("SetFixedFanStatus", 0)
                    .and_then(|_| self.set("SetAutoFanStatus", 0))
                    .and_then(|_| self.set("SetStepFanStatus", 1));
                if r.is_err() { let _ = self.set_fan(Fan::Auto); }
                return r;
            }
            Fan::Fixed(p) => p,
            Fan::Max => 100,
        };
        let r = self.set("SetFixedFanSpeed", percent_to_duty(percent))
            .and_then(|_| self.set("SetAutoFanStatus", 0))
            .and_then(|_| self.set("SetStepFanStatus", 1))
            .and_then(|_| self.set("SetFixedFanStatus", 1))
            .and_then(|_| self.set("SetFixedFanSpeed", percent_to_duty(percent)));
        if r.is_err() { let _ = self.set_fan(Fan::Auto); }
        r
    }

    /// Stores the points that differ from `known`, the curve the firmware already has.
    pub fn store_curve(&self, c: &Curve, known: Option<Curve>) -> Result<()> {
        for i in (0..POINTS).filter(|i| known.is_none_or(|k| k[*i] != c[*i])) {
            let args = set_args(&self.svc, "SetFanIndexValue", &[("Index", i as u8), ("Temperture", TEMPS[i]), ("Value", duty(c[i]))])?;
            unsafe { self.svc.ExecMethod(&self.set, &BSTR::from("SetFanIndexValue"), WBEM_GENERIC_FLAG_TYPE(0), None, &args, None, None)?; }
        }
        Ok(())
    }

    pub fn set_charge_stop(&self, percent: u8) -> Result<()> {
        self.set("SetChargeStop", percent.clamp(60, 100))
    }
}

fn set_args(svc: &IWbemServices, method: &str, values: &[(&str, u8)]) -> Result<IWbemClassObject> {
    unsafe {
        let mut class = None;
        svc.GetObject(&BSTR::from("GB_WMIACPI_Set"), WBEM_GENERIC_FLAG_TYPE(0), None, Some(&mut class), None)?;
        let mut signature = None;
        class.ok_or_else(Error::empty)?.GetMethod(&HSTRING::from(method), 0, &mut signature, &mut None)?;
        let args = signature.ok_or_else(Error::empty)?.SpawnInstance(0)?;
        for (name, value) in values {
            let mut v = VARIANT::default();
            (*v.Anonymous.Anonymous).vt = VT_UI1;
            (*v.Anonymous.Anonymous).Anonymous.bVal = *value;
            args.Put(&HSTRING::from(*name), 0, &v, 0)?;
        }
        Ok(args)
    }
}

fn open_namespace() -> Result<IWbemServices> {
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let e = BSTR::new();
        let svc = locator.ConnectServer(&BSTR::from("ROOT\\WMI"), &e, &e, &e, 0, &e, None)?;
        CoSetProxyBlanket(&svc, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None,
            RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
        Ok(svc)
    }
}

fn instance_path(svc: &IWbemServices, class: &str) -> Result<BSTR> {
    unsafe {
        let e = svc.CreateInstanceEnum(&BSTR::from(class), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None)?;
        let (mut row, mut n) = ([None], 0);
        e.Next(10_000, &mut row, &mut n).ok()?;
        let obj = row[0].take().ok_or_else(Error::empty)?;
        let mut v = VARIANT::default();
        obj.Get(w!("__PATH"), 0, &mut v, None, None)?;
        let path = VariantToStringAlloc(&v)?;
        let s = BSTR::from(path.to_string().unwrap_or_default());
        CoTaskMemFree(Some(path.0 as _));
        VariantClear(&mut v)?;
        Ok(s)
    }
}

pub fn init_com() -> Result<()> {
    unsafe {
        // Multithreaded on purpose: a single-threaded apartment handles window messages during
        // every WMI call, and clicks arriving then would be lost.
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        CoInitializeSecurity(None::<PSECURITY_DESCRIPTOR>, -1, None, None, RPC_C_AUTHN_LEVEL_DEFAULT,
            RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duty_matches_values_seen_in_gcc() {
        assert_eq!(percent_to_duty(100), 229);
        assert_eq!(percent_to_duty(60), 137);
        assert_eq!([duty(25), duty(100)], [57, 229]);
        assert_eq!(percent_to_duty(0), percent_to_duty(FAN_MIN_PERCENT));
        for p in FAN_MIN_PERCENT..=100 { assert_eq!(duty_to_percent(percent_to_duty(p)), p); }
    }

    #[test]
    fn profile_is_recognised_from_values() {
        assert_eq!(["leise", "boost\n", "x"].map(Profile::parse), [Some(Profile::Quiet), Some(Profile::Boost), None]);
        assert_eq!(infer(OVERLAY_BALANCED, false, true), Some(Profile::Normal));
        assert_eq!(infer(OVERLAY_SAVER, false, false), Some(Profile::Quiet));
        assert_eq!(infer(OVERLAY_BEST, true, true), Some(Profile::Boost));
        assert_eq!(infer(OVERLAY_BALANCED, true, true), None);
        assert_eq!(infer(OVERLAY_BALANCED, false, false), None);
    }

    /// Only builds the arguments, nothing is sent. Runs on a Gigabyte laptop only.
    #[test]
    #[ignore]
    fn set_arguments_fit_the_firmware_methods() {
        init_com().unwrap();
        let svc = open_namespace().unwrap();
        for m in ["SetDynamicBoostStatus", "SetFixedFanStatus", "SetStepFanStatus", "SetAutoFanStatus", "SetFixedFanSpeed", "SetChargeStop"] {
            if let Err(e) = set_args(&svc, m, &[("Data", 1)]) { panic!("{m}: {e}"); }
        }
        set_args(&svc, "SetFanIndexValue", &[("Index", 1), ("Temperture", 50), ("Value", 57)]).unwrap();
    }
}
