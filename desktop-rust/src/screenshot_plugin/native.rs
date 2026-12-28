const WIN: u16 = 0x5b;
const LEFT_SHIFT: u16 = 0xa0;
const S: u16 = 0x53;
const CHORD: [(u16, bool); 6] = [
    (WIN, false),
    (LEFT_SHIFT, false),
    (S, false),
    (S, true),
    (LEFT_SHIFT, true),
    (WIN, true),
];
pub(super) fn send_with(mut sender: impl FnMut(&[(u16, bool)]) -> usize) -> bool {
    if sender(&CHORD) == CHORD.len() {
        return true;
    }
    sender(&CHORD[3..]);
    false
}
pub(super) fn wait_for_release(
    mut active: impl FnMut() -> bool,
    mut held: impl FnMut() -> bool,
    mut sleep: impl FnMut(),
    poll_count: usize,
) -> bool {
    for index in 0..=poll_count {
        if !active() {
            return false;
        }
        if !held() {
            return true;
        }
        if index < poll_count {
            sleep();
        }
    }
    false
}
#[cfg(windows)]
mod windows {
    use super::send_with;
    use windows_sys::Win32::{
        Foundation::HANDLE,
        System::{
            StationsAndDesktops::{
                CloseDesktop, DESKTOP_READOBJECTS, GetProcessWindowStation, GetThreadDesktop,
                GetUserObjectInformationW, OpenInputDesktop, UOI_NAME,
            },
            Threading::GetCurrentThreadId,
        },
        UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
            SendInput, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
        },
    };
    fn user_object_name(handle: HANDLE) -> Option<String> {
        if handle.is_null() {
            return None;
        }
        let mut bytes = 0;
        unsafe {
            GetUserObjectInformationW(handle, UOI_NAME, std::ptr::null_mut(), 0, &mut bytes);
        }
        if !(2..=32768).contains(&bytes) || bytes % 2 != 0 {
            return None;
        }
        let mut buffer = vec![0u16; bytes as usize / 2];
        if unsafe {
            GetUserObjectInformationW(
                handle,
                UOI_NAME,
                buffer.as_mut_ptr().cast(),
                bytes,
                &mut bytes,
            )
        } == 0
        {
            return None;
        }
        let end = buffer.iter().position(|ch| *ch == 0)?;
        String::from_utf16(&buffer[..end]).ok()
    }
    pub(crate) fn current_input_desktop() -> bool {
        if !user_object_name(unsafe { GetProcessWindowStation() })
            .is_some_and(|name| name.eq_ignore_ascii_case("WinSta0"))
        {
            return false;
        }
        let Some(own) = user_object_name(unsafe { GetThreadDesktop(GetCurrentThreadId()) }) else {
            return false;
        };
        let input = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
        if input.is_null() {
            return false;
        }
        let name = user_object_name(input);
        unsafe { CloseDesktop(input) };
        name.is_some_and(|actual| own.eq_ignore_ascii_case(&actual))
    }
    pub(crate) fn held(original: u32) -> bool {
        [
            u32::from(VK_CONTROL),
            u32::from(VK_MENU),
            u32::from(VK_SHIFT),
            u32::from(VK_LWIN),
            u32::from(VK_RWIN),
            original,
        ]
        .into_iter()
        .any(|vk| unsafe { GetAsyncKeyState(vk as i32) } < 0)
    }
    pub(crate) fn send_chord() -> bool {
        if !current_input_desktop() {
            return false;
        }
        send_with(|events| {
            let keys: Vec<INPUT> = events
                .iter()
                .map(|&(vk, up)| INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: vk,
                            wScan: 0,
                            dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                            time: 0,
                            dwExtraInfo: 0,
                        },
                    },
                })
                .collect();
            (unsafe {
                SendInput(
                    keys.len() as _,
                    keys.as_ptr(),
                    std::mem::size_of::<INPUT>() as _,
                )
            }) as usize
        })
    }
}
#[cfg(windows)]
pub(super) use windows::{current_input_desktop, held, send_chord};
#[cfg(not(windows))]
pub(super) fn current_input_desktop() -> bool {
    false
}
#[cfg(not(windows))]
pub(super) fn held(_: u32) -> bool {
    false
}
#[cfg(not(windows))]
pub(super) fn send_chord() -> bool {
    false
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_desktop_timeout_and_cancel_do_not_inject() {
        assert!(!wait_for_release(
            || false,
            || panic!("private desktop must short circuit"),
            || panic!(),
            250
        ));
        let mut ticks = 0;
        assert!(!wait_for_release(|| true, || true, || ticks += 1, 250));
        assert_eq!(ticks, 250);
        let ticks = std::cell::Cell::new(0);
        assert!(!wait_for_release(
            || ticks.get() < 2,
            || true,
            || ticks.set(ticks.get() + 1),
            250
        ));
        let mut held_times = 2;
        assert!(wait_for_release(
            || true,
            || {
                if held_times > 0 {
                    held_times -= 1;
                    true
                } else {
                    false
                }
            },
            || {},
            250
        ));
    }
    #[test]
    fn release_sequence_for_partial_delivery_is_exact() {
        let mut issued = Vec::new();
        assert!(!send_with(|part| {
            issued.push(part.to_vec());
            1
        }));
        assert_eq!(
            issued,
            vec![
                vec![
                    (0x5b, false),
                    (0xa0, false),
                    (0x53, false),
                    (0x53, true),
                    (0xa0, true),
                    (0x5b, true)
                ],
                vec![(0x53, true), (0xa0, true), (0x5b, true)]
            ]
        );
        let mut calls = 0;
        assert!(send_with(|part| {
            calls += 1;
            part.len()
        }));
        assert_eq!(calls, 1);
    }
}
