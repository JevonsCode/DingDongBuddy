//! One application handler for DingDong's global clipboard shortcut.
//! No keyboard monitor, accessibility permission, polling or tray dependency.
use super::{Binding, Chord, carbon_key};
use crate::platform::Event;
use anyhow::{Result, anyhow, ensure};
use async_channel::Sender;
use objc2::MainThreadMarker;
use objc2_app_kit::NSRunningApplication;
use objc2_foundation::NSString;
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr::{NonNull, null_mut},
};

const SIGNATURE: u32 = u32::from_be_bytes(*b"DDGH");
const EXCLUSIVE: u32 = 1; // kEventHotKeyExclusive
const NOT_HANDLED: i32 = -9874;
const ALREADY_REGISTERED: i32 = -9878;

#[repr(C)]
#[derive(Default)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

#[repr(C)]
struct EventTypeSpec {
    class: u32,
    kind: u32,
}

type Handle = *mut c_void;
#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> Handle;
    fn InstallEventHandler(
        target: Handle,
        handler: unsafe extern "C" fn(Handle, Handle, Handle) -> i32,
        count: usize,
        events: *const EventTypeSpec,
        context: Handle,
        handler_ref: *mut Handle,
    ) -> i32;
    fn RemoveEventHandler(handler_ref: Handle) -> i32;
    fn RegisterEventHotKey(
        code: u32,
        modifiers: u32,
        id: HotKeyId,
        target: Handle,
        options: u32,
        key_ref: *mut Handle,
    ) -> i32;
    fn UnregisterEventHotKey(key_ref: Handle) -> i32;
    fn GetEventParameter(
        event: Handle,
        name: u32,
        desired_type: u32,
        actual_type: *mut u32,
        size: usize,
        actual_size: *mut usize,
        data: Handle,
    ) -> i32;
}

// All registration and delivery happens on the main thread. Carbon never
// holds a pointer to a Rust object. Never recycle IDs, even across host
// restarts, so queued presses cannot activate a replacement shortcut.
thread_local! {
    static NEXT_ID: Cell<u32> = const { Cell::new(1) };
    static ACTIVE: RefCell<Option<(u32, Sender<Event>)>> = const { RefCell::new(None) };
}

unsafe extern "C" fn on_pressed(_: Handle, event: Handle, _: Handle) -> i32 {
    let mut key = HotKeyId::default();
    // SAFETY: Carbon supplies a borrowed EventRef for this callback. The
    // direct object of kEventHotKeyPressed is an EventHotKeyID.
    let status = unsafe {
        GetEventParameter(
            event,
            u32::from_be_bytes(*b"----"),
            u32::from_be_bytes(*b"hkid"),
            null_mut(),
            size_of::<HotKeyId>(),
            null_mut(),
            (&raw mut key).cast(),
        )
    };
    if status != 0 || key.signature != SIGNATURE {
        return NOT_HANDLED;
    }
    std::panic::catch_unwind(|| {
        let sender = ACTIVE.with_borrow(|route| {
            route
                .as_ref()
                .filter(|(id, _)| *id == key.id)
                .map(|(_, sender)| sender.clone())
        });
        if let Some(sender) = sender {
            let _ = sender.try_send(Event::GlobalShortcut);
            return 0;
        }
        NOT_HANDLED
    })
    .unwrap_or(NOT_HANDLED)
}

struct Key {
    id: u32,
    handle: NonNull<c_void>,
}

impl Key {
    fn register(chord: &Chord) -> Result<Self> {
        let (code, modifiers) = carbon_key(chord)?;
        // The Flutter app registered its default non-exclusively. Don't
        // mask that binding even when Carbon allows an exclusive override.
        if chord == &Chord::global_default() {
            let legacy = NSRunningApplication::runningApplicationsWithBundleIdentifier(
                &NSString::from_str("com.dingdongbuddy.app"),
            );
            let another = (0..legacy.count())
                .any(|i| legacy.objectAtIndex(i).processIdentifier() != std::process::id() as i32);
            ensure!(
                !another,
                "{}",
                crate::locale::ui("这个快捷键已被占用，请换一个组合。")
            );
        }
        let id = NEXT_ID.with(|next| -> Result<u32> {
            let id = next.get();
            next.set(
                id.checked_add(1)
                    .ok_or_else(|| anyhow!("快捷键 ID 已耗尽"))?,
            );
            Ok(id)
        })?;
        let mut handle = null_mut();
        // SAFETY: GlobalHost is main-thread only and owns the handler.
        // The returned reference is owned by Key until its Drop.
        let status = unsafe {
            RegisterEventHotKey(
                code,
                modifiers,
                HotKeyId {
                    signature: SIGNATURE,
                    id,
                },
                GetApplicationEventTarget(),
                EXCLUSIVE,
                &mut handle,
            )
        };
        ensure!(
            status != ALREADY_REGISTERED,
            "{}",
            crate::locale::ui("这个快捷键已被占用，请换一个组合。")
        );
        ensure!(
            status == 0,
            "macOS 未能注册 {}（OSStatus {status}）",
            chord.label()
        );
        let handle = NonNull::new(handle).ok_or_else(|| anyhow!("macOS 未返回快捷键句柄"))?;
        Ok(Self { id, handle })
    }
}

// Only the reservation that published a route can retire it. A failed save
// or a retiring host may drop an older key after a replacement was published.
fn retire(id: u32) {
    let _ = ACTIVE.try_with(|slot| {
        let old = slot.borrow_mut().take_if(|(current, _)| *current == id);
        drop(old);
    });
}

impl Drop for Key {
    fn drop(&mut self) {
        retire(self.id);
        // SAFETY: this is the sole owner of a successful registration.
        unsafe { UnregisterEventHotKey(self.handle.as_ptr()) };
    }
}

pub(crate) struct GlobalHost {
    sender: Sender<Event>,
    binding: Binding<Key>,
    handler: NonNull<c_void>,
}

impl GlobalHost {
    pub(crate) fn new(sender: Sender<Event>) -> Result<Self> {
        ensure!(
            MainThreadMarker::new().is_some(),
            "请在主线程注册 macOS 全局快捷键"
        );
        let pressed = EventTypeSpec {
            class: u32::from_be_bytes(*b"keyb"),
            kind: 5, // kEventHotKeyPressed
        };
        let mut handler = null_mut();
        // SAFETY: the application event target is owned by Carbon and
        // InstallEventHandler copies the event specification.
        let status = unsafe {
            InstallEventHandler(
                GetApplicationEventTarget(),
                on_pressed,
                1,
                &pressed,
                null_mut(),
                &mut handler,
            )
        };
        ensure!(
            status == 0,
            "macOS 未能安装快捷键处理器（OSStatus {status}）"
        );
        let handler = NonNull::new(handler).ok_or_else(|| anyhow!("macOS 未返回快捷键处理器"))?;
        Ok(Self {
            sender,
            binding: Binding(None),
            handler,
        })
    }

    pub(crate) fn new_for(sender: Sender<Event>, kind: fn() -> Event) -> Result<Self> {
        // The screenshot plugin currently delegates to Win+Shift+S. Never
        // consume a user's global key for an unavailable backend.
        ensure!(
            matches!(kind(), Event::GlobalShortcut),
            "macOS 不支持 Windows 截图插件"
        );
        Self::new(sender)
    }

    pub(crate) fn active(&self) -> Option<&Chord> {
        self.binding.0.as_ref().map(|(chord, _)| chord)
    }

    pub(crate) fn change(
        &mut self,
        new: &Chord,
        persist: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let previous = self.binding.0.as_ref().map(|(_, key)| key.id);
        self.binding.change(new, Key::register, persist)?;
        if let Some((_, key)) = &self.binding.0
            && Some(key.id) != previous
        {
            ACTIVE.set(Some((key.id, self.sender.clone())));
        }
        Ok(())
    }
}

impl Drop for GlobalHost {
    fn drop(&mut self) {
        self.binding.0 = None;
        // SAFETY: this host owns the returned handler, and no keys remain.
        unsafe { RemoveEventHandler(self.handler.as_ptr()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn releasing_an_old_or_uncommitted_key_preserves_the_live_route() {
        let (tx, rx) = async_channel::unbounded();
        ACTIVE.set(Some((2, tx)));
        retire(1);
        retire(3);
        assert!(!rx.is_closed());
        retire(2);
        assert!(rx.is_closed());
    }
}
