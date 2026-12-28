#[cfg(windows)]
mod windows {
    use super::super::model::Chord;
    use crate::platform::Event;
    use anyhow::{Context, Result};
    use async_channel::Sender;
    use std::{
        cell::Cell,
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey},
            WindowsAndMessaging::*,
        },
    };
    const CLASS_NAME: &[u16] = &[
        68, 101, 110, 105, 110, 103, 68, 111, 110, 103, 72, 111, 116, 107, 101, 121, 0,
    ];

    struct Dispatch {
        sender: Sender<Event>,
        kind: fn() -> Event,
        active: Cell<Option<(i32, u32, u32)>>,
    }

    pub(crate) struct GlobalHost {
        hwnd: HWND,
        dispatch: Box<Dispatch>,
        active_chord: Option<Chord>,
        owned: [bool; 2],
    }

    impl GlobalHost {
        pub(crate) fn new(sender: Sender<Event>) -> Result<Self> {
            Self::new_for(sender, || Event::GlobalShortcut)
        }
        pub(crate) fn new_for(sender: Sender<Event>, kind: fn() -> Event) -> Result<Self> {
            let dispatch = Box::new(Dispatch {
                sender,
                kind,
                active: Cell::new(None),
            });
            let instance = unsafe { GetModuleHandleW(null()) };
            let class_ok = unsafe {
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(wnd_proc),
                    hInstance: instance,
                    lpszClassName: CLASS_NAME.as_ptr(),
                    ..std::mem::zeroed()
                })
            };
            if class_ok == 0 {
                let err = unsafe { GetLastError() };
                if err != ERROR_CLASS_ALREADY_EXISTS {
                    return Err(std::io::Error::from_raw_os_error(err as i32))
                        .context("创建快捷键窗口类失败");
                }
            }
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    CLASS_NAME.as_ptr(),
                    CLASS_NAME.as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    null_mut(),
                    instance,
                    null(),
                )
            };
            if hwnd.is_null() {
                return Err(std::io::Error::last_os_error()).context("创建快捷键窗口失败");
            }
            unsafe { SetLastError(0) };
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*dispatch as *const Dispatch as isize)
            };
            let err = unsafe { GetLastError() };
            if err != 0 {
                unsafe { DestroyWindow(hwnd) };
                return Err(std::io::Error::from_raw_os_error(err as i32))
                    .context("关联快捷键窗口失败");
            }
            Ok(Self {
                hwnd,
                dispatch,
                active_chord: None,
                owned: [false, false],
            })
        }
        fn release(&mut self, slot: usize) -> Result<()> {
            if self.owned[slot] {
                if unsafe { UnregisterHotKey(self.hwnd, 701 + slot as i32) } == 0 {
                    return Err(std::io::Error::last_os_error()).context("释放快捷键失败");
                }
                self.owned[slot] = false;
            }
            Ok(())
        }
        pub(crate) fn active(&self) -> Option<&Chord> {
            self.active_chord.as_ref()
        }
        pub(crate) fn change(
            &mut self,
            new: &Chord,
            persist: impl FnOnce() -> Result<()>,
        ) -> Result<()> {
            let vk = match new.vk() {
                Some(v) => v,
                None => return Err(anyhow::anyhow!("快捷键未指定受支持的按键")),
            };
            self.bind(new, vk, persist)
        }
        #[cfg(test)]
        pub(crate) fn change_nonphysical(
            &mut self,
            new: &Chord,
            persist: impl FnOnce() -> Result<()>,
        ) -> Result<()> {
            // VK_NONAME is reserved and has no physical key. The rest of the binding path is shared.
            self.bind(new, 0xfc, persist)
        }
        fn bind(
            &mut self,
            new: &Chord,
            vk: u32,
            persist: impl FnOnce() -> Result<()>,
        ) -> Result<()> {
            let mods = new.modifiers();

            let current = self.dispatch.active.get();
            if current.is_some_and(|(_, previous_mods, previous_vk)| {
                previous_mods == mods && previous_vk == vk
            }) {
                persist()?;
                return Ok(());
            }

            let previous_slot = current.map(|(id, _, _)| (id - 701) as usize);
            let slot = if previous_slot == Some(0) { 1 } else { 0 };
            self.release(slot)?;
            let new_id = 701 + slot as i32;
            if unsafe { RegisterHotKey(self.hwnd, new_id, mods | MOD_NOREPEAT, vk) } == 0 {
                let error = std::io::Error::last_os_error();
                return Err(error).with_context(|| {
                    format!("Windows 未能注册 {}，该组合可能已被占用", new.label())
                });
            }
            self.owned[slot] = true;
            if let Err(error) = persist() {
                self.release(slot).context("保存失败后未能释放候选快捷键")?;
                return Err(error);
            }
            self.active_chord = Some(new.clone());
            self.dispatch.active.set(Some((new_id, mods, vk)));
            if let Some(old) = previous_slot {
                // A failed release remains owned. The next change retries before reusing its ID.
                let _ = self.release(old);
            }
            Ok(())
        }
        #[cfg(test)]
        pub(crate) fn hwnd(&self) -> isize {
            self.hwnd as isize
        }
        #[cfg(test)]
        pub(crate) fn binding(&self) -> Option<(i32, u32, u32)> {
            self.dispatch.active.get()
        }
    }
    impl Drop for GlobalHost {
        fn drop(&mut self) {
            let _ = self.release(0);
            let _ = self.release(1);
            unsafe {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                DestroyWindow(self.hwnd);
            }
        }
    }
    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe {
            let data = GetWindowLongPtrW(hwnd, GWLP_USERDATA);
            if data == 0 {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }

            let dispatch = &*(data as *const Dispatch);

            if msg == WM_HOTKEY {
                let id = wparam as i32;
                if let Some((expected_id, expected_mods, expected_vk)) = dispatch.active.get()
                    && id == expected_id
                {
                    let low_mods = (lparam & 0xFFFF) as u32;
                    let high_vk = ((lparam >> 16) & 0xFFFF) as u32;
                    if low_mods == expected_mods && high_vk == expected_vk {
                        let _ = dispatch.sender.try_send((dispatch.kind)());
                    }
                }
            } else if msg == WM_NCDESTROY {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }

            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }
}
#[cfg(windows)]
pub(crate) use windows::GlobalHost;
#[cfg(any(test, target_os = "macos"))]
#[path = "macos.rs"]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::GlobalHost;
#[cfg(not(any(windows, target_os = "macos")))]
mod unsupported {
    use super::super::model::Chord;
    use crate::platform::Event;
    use anyhow::Result;
    use async_channel::Sender;
    pub(crate) struct GlobalHost;
    impl GlobalHost {
        pub(crate) fn new(sender: Sender<Event>) -> Result<Self> {
            Self::new_for(sender, || Event::GlobalShortcut)
        }
        pub(crate) fn new_for(_: Sender<Event>, _: fn() -> Event) -> Result<Self> {
            anyhow::bail!("当前平台不支持 Windows 全局快捷键")
        }
        pub(crate) fn active(&self) -> Option<&Chord> {
            None
        }
        pub(crate) fn change(&mut self, _: &Chord, _: impl FnOnce() -> Result<()>) -> Result<()> {
            anyhow::bail!("当前平台不支持 Windows 全局快捷键")
        }
    }
}
#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) use unsupported::GlobalHost;
