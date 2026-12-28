// Explicit-selection extraction follows the MIT-licensed selection-hook adapter.
// MIT License
//
// Copyright (c) 2025 0xfullex (https://github.com/0xfullex/selection-hook)
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.
use super::monitor::{Area, Request};
use windows::{
    Win32::{
        System::{
            Com::{
                CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize, SAFEARRAY,
            },
            Ole::{
                SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetDim, SafeArrayGetElemsize,
                SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData,
            },
            Variant::{
                VARIANT, VT_ARRAY, VT_BOOL, VT_BSTR, VT_DISPATCH, VT_I4, VT_UNKNOWN, VariantClear,
            },
        },
        UI::Accessibility::*,
    },
    core::Interface,
};
struct Variant(VARIANT);
impl Drop for Variant {
    fn drop(&mut self) {
        unsafe {
            let _ = VariantClear(&mut self.0);
        }
    }
}
#[derive(Default)]
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}
pub(super) struct Reader {
    api: IUIAutomation,
    _apartment: Apartment,
}
impl Reader {
    pub fn new() -> windows::core::Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        let guard = Apartment;
        let api = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }?;
        Ok(Self {
            api,
            _apartment: guard,
        })
    }
    pub fn read(&self, req: &Request, active: impl Fn() -> bool) -> Option<(String, Area)> {
        if !active() {
            return None;
        }
        let focus = unsafe { self.api.GetFocusedElement() }.ok()?;
        self.read_element(focus, req, active)
    }
    #[cfg(test)]
    pub(super) fn read_fixture(&self, hwnd: isize, req: &Request) -> Option<(String, Area)> {
        let el = match unsafe {
            self.api
                .ElementFromHandle(windows::Win32::Foundation::HWND(hwnd as _))
        } {
            Ok(e) => e,
            Err(e) => {
                eprintln!("fixture UIA ElementFromHandle HRESULT {:x}", e.code().0);
                return None;
            }
        };
        let variant = unsafe { el.GetCurrentPropertyValueEx(UIA_IsPasswordPropertyId, true) }
            .ok()
            .map(Variant);
        let ty = variant
            .as_ref()
            .map(|v| unsafe { v.0.Anonymous.Anonymous.vt.0 });
        eprintln!(
            "fixture UIA pid={:?} password_vt={:?} safe={} text_pattern={}",
            unsafe { el.CurrentProcessId() }.ok(),
            ty,
            safe(&el, req.pid),
            unsafe {
                el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                    .is_ok()
            }
        );
        if safe(&el, req.pid)
            && let Ok(p) =
                unsafe { el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) }
            && let Ok(rr) = unsafe { p.GetSelection() }
            && let Ok(len) = unsafe { rr.Length() }
        {
            eprintln!(
                "fixture native selection ranges={len} first_range_units={:?}",
                unsafe { rr.GetElement(0) }
                    .ok()
                    .and_then(|r| unsafe { r.GetText(16384) }.ok())
                    .map(|b| b.len())
            );
        }
        self.read_element(el, req, || true)
    }
    fn read_element(
        &self,
        focus: IUIAutomationElement,
        req: &Request,
        active: impl Fn() -> bool,
    ) -> Option<(String, Area)> {
        if !safe(&focus, req.pid) || !active() {
            return None;
        }
        if let Some((s, rect)) = text_range(&focus) {
            return active().then_some((s, rect.unwrap_or(req.anchor)));
        }
        match legacy(&focus) {
            Legacy::Text(s) => return active().then_some((s, req.anchor)),
            Legacy::Object => return None,
            Legacy::Unknown => (),
        }
        let walker = unsafe { self.api.ControlViewWalker() }.ok()?;
        let mut el = focus;
        for _ in 0..10 {
            if !active() {
                return None;
            }
            el = unsafe { walker.GetParentElement(&el) }.ok()?;
            if !safe(&el, req.pid) {
                return None;
            }
            if let Some((s, rect)) = text_range(&el) {
                return active().then_some((s, rect.unwrap_or(req.anchor)));
            }
        }
        None
    }
}
fn safe(element: &IUIAutomationElement, pid: u32) -> bool {
    if unsafe { element.CurrentProcessId() }.ok().map(|n| n as u32) != Some(pid) {
        return false;
    }
    let Ok(v) = (unsafe { element.GetCurrentPropertyValueEx(UIA_IsPasswordPropertyId, true) })
    else {
        return false;
    };
    let v = Variant(v);
    unsafe {
        v.0.Anonymous.Anonymous.vt == VT_BOOL && v.0.Anonymous.Anonymous.Anonymous.boolVal.0 == 0
    }
}
fn clean(units: &[u16]) -> Option<String> {
    let s = String::from_utf16_lossy(&units[..units.len().min(16_384)]).replace('\u{fffc}', "");
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}
fn text_range(el: &IUIAutomationElement) -> Option<(String, Option<Area>)> {
    let p =
        unsafe { el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) }.ok()?;
    let ranges = unsafe { p.GetSelection() }.ok()?;
    let n = unsafe { ranges.Length() }.ok()?.clamp(0, 64);
    for i in 0..n {
        let Ok(range) = (unsafe { ranges.GetElement(i) }) else {
            continue;
        };
        let Ok(raw) = (unsafe { range.GetText(16384) }) else {
            continue;
        };
        if let Some(text) = clean(&raw) {
            return Some((text, rectangles(&range)));
        }
    }
    None
}
enum Legacy {
    Text(String),
    Object,
    Unknown,
}
fn classify_role(accessible: &IAccessible, child: &VARIANT) -> Legacy {
    let Ok(role) = (unsafe { accessible.get_accRole(child) }) else {
        return Legacy::Unknown;
    };
    let role = Variant(role);
    unsafe {
        let v = &role.0.Anonymous.Anonymous;
        if v.vt == VT_I4 {
            let role = v.Anonymous.lVal as u32;
            if role != ROLE_SYSTEM_TEXT
                && (ROLE_SYSTEM_TITLEBAR..=ROLE_SYSTEM_OUTLINEBUTTON).contains(&role)
            {
                return Legacy::Object;
            }
        }
    }
    Legacy::Unknown
}
fn legacy(el: &IUIAutomationElement) -> Legacy {
    let Some(accessible) = (unsafe {
        el.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
            UIA_LegacyIAccessiblePatternId,
        )
    })
    .ok()
    .and_then(|p| unsafe { p.GetIAccessible() }.ok()) else {
        return Legacy::Unknown;
    };
    let mut child = VARIANT::default();
    unsafe {
        let inner = &mut *child.Anonymous.Anonymous;
        inner.vt = VT_I4;
        inner.Anonymous.lVal = 0;
    }
    let Ok(state) = (unsafe { accessible.get_accState(&child) }) else {
        return Legacy::Object;
    };
    let state = Variant(state);
    if unsafe {
        let v = &state.0.Anonymous.Anonymous;
        v.vt != VT_I4 || v.Anonymous.lVal as u32 & 0x20000000 != 0
    } {
        return Legacy::Object;
    }
    let Ok(value) = (unsafe { accessible.accSelection() }) else {
        return Legacy::Unknown;
    };
    let value = Variant(value);
    unsafe {
        let v = &value.0.Anonymous.Anonymous;
        if v.vt == VT_BSTR {
            return clean(&v.Anonymous.bstrVal).map_or(Legacy::Unknown, Legacy::Text);
        }
        if v.vt == VT_UNKNOWN || v.vt.0 & VT_ARRAY.0 != 0 {
            return Legacy::Object;
        }
        if v.vt == VT_I4 {
            return classify_role(&accessible, &value.0);
        }
        if v.vt == VT_DISPATCH
            && let Some(obj) = v.Anonymous.pdispVal.as_ref()
            && let Ok(obj) = obj.cast::<IAccessible>()
        {
            return classify_role(&obj, &child);
        }
    }
    Legacy::Unknown
}
struct Array {
    ptr: *mut SAFEARRAY,
    accessed: bool,
}
impl Drop for Array {
    fn drop(&mut self) {
        unsafe {
            if self.accessed {
                let _ = SafeArrayUnaccessData(self.ptr);
            }
            let _ = SafeArrayDestroy(self.ptr);
        }
    }
}
fn rectangles(r: &IUIAutomationTextRange) -> Option<Area> {
    let ptr = unsafe { r.GetBoundingRectangles() }.ok()?;
    if ptr.is_null() {
        return None;
    }
    let mut arr = Array {
        ptr,
        accessed: false,
    };
    unsafe {
        if SafeArrayGetDim(ptr) != 1 || SafeArrayGetElemsize(ptr) != 8 {
            return None;
        }
        let lo = SafeArrayGetLBound(ptr, 1).ok()?;
        let hi = SafeArrayGetUBound(ptr, 1).ok()?;
        let count = i64::from(hi) - i64::from(lo) + 1;
        if !(4..=65536).contains(&count) || count % 4 != 0 {
            return None;
        }
        let mut buf = std::ptr::null_mut();
        SafeArrayAccessData(ptr, &mut buf).ok()?;
        arr.accessed = true;
        if buf.is_null() {
            return None;
        }
        let native = std::slice::from_raw_parts(buf.cast::<f64>(), count as usize);
        let mut rows = native.as_chunks::<4>().0.iter().filter(|r| {
            r.iter().all(|v| v.is_finite())
                && r[0].abs() < 1e6
                && r[1].abs() < 1e6
                && r[2] > 1.
                && r[2] < 1e5
                && r[3] > 0.
                && r[3] < 1e4
        });
        let first = rows.next()?;
        let last = rows.next_back().unwrap_or(first);
        let x = first[0] as i32;
        let end = (last[0] + last[2]) as i32;
        Some(Area {
            left: x.min(end),
            right: x.max(end),
            top: (first[1].min(last[1])) as i32,
            bottom: (first[1] + first[3]).max(last[1] + last[3]) as i32,
        })
    }
}
