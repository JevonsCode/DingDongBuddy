//! Carbon uses hardware key codes, not the VK values in the Windows host.
use super::super::model::Chord;
use anyhow::{Result, anyhow};

#[cfg(target_os = "macos")]
#[path = "macos/carbon.rs"]
mod carbon;
#[cfg(target_os = "macos")]
pub(crate) use carbon::GlobalHost;

fn carbon_key(chord: &Chord) -> Result<(u32, u32)> {
    // kVK_ANSI_A..Z, kVK_ANSI_0..9 and kVK_F1..F12 in HIToolbox/Events.h.
    const LETTERS: [u32; 26] = [
        0x00, 0x0B, 0x08, 0x02, 0x0E, 0x03, 0x05, 0x04, 0x22, 0x26, 0x28, 0x25, 0x2E, 0x2D, 0x1F,
        0x23, 0x0C, 0x0F, 0x01, 0x11, 0x20, 0x09, 0x0D, 0x07, 0x10, 0x06,
    ];
    const DIGITS: [u32; 10] = [0x1D, 0x12, 0x13, 0x14, 0x15, 0x17, 0x16, 0x1A, 0x1C, 0x19];
    const FUNCTION: [u32; 12] = [
        0x7A, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6D, 0x67, 0x6F,
    ];
    let key = match chord.key.as_bytes() {
        [c @ b'A'..=b'Z'] => LETTERS[(c - b'A') as usize],
        [c @ b'0'..=b'9'] => DIGITS[(c - b'0') as usize],
        [b'F', n @ b'1'..=b'9'] => FUNCTION[(n - b'1') as usize],
        [b'F', b'1', n @ b'0'..=b'2'] => FUNCTION[9 + (n - b'0') as usize],
        b"RETURN" => 0x24,
        b"SPACE" => 0x31,
        b"LEFT" => 0x7B,
        b"RIGHT" => 0x7C,
        b"DOWN" => 0x7D,
        b"UP" => 0x7E,
        _ => return Err(anyhow!("键名无效")),
    };
    let modifiers = (u32::from(chord.primary) << 8)
        | (u32::from(chord.shift) << 9)
        | (u32::from(chord.alt) << 11)
        | (u32::from(chord.secondary) << 12);
    anyhow::ensure!(
        modifiers != 0 && !chord.automatic_modifier,
        "全局快捷键无效"
    );
    Ok((key, modifiers))
}

// A registration owns its OS reservation. Reserve before writing the new
// setting and publish only after the write succeeds. Dropping an uncommitted
// reservation releases it while the previous key is still live.
struct Binding<K>(Option<(Chord, K)>);

impl<K> Binding<K> {
    fn change(
        &mut self,
        new: &Chord,
        reserve: impl FnOnce(&Chord) -> Result<K>,
        persist: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        if self.0.as_ref().is_some_and(|(chord, _)| chord == new) {
            return persist();
        }
        let pending = if new == &Chord::default() {
            None
        } else {
            Some((new.clone(), reserve(new)?))
        };
        persist()?;
        self.0 = pending;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashSet;

    #[test]
    fn mac_key_codes_cover_every_supported_key_without_collisions() {
        assert_eq!(carbon_key(&Chord::global_default()).unwrap(), (0x09, 0x300));
        let custom = Chord::record("F12", false, true, true, false).unwrap();
        assert_eq!(carbon_key(&custom).unwrap(), (0x6F, 0x1800));
        let mut codes = HashSet::new();
        for key in ('A'..='Z')
            .chain('0'..='9')
            .map(|k| k.to_string())
            .chain((1..=12).map(|i| format!("F{i}")))
            .chain(["RETURN", "SPACE", "LEFT", "RIGHT", "DOWN", "UP"].map(String::from))
        {
            let chord = Chord::record(&key, false, false, true, false).unwrap();
            assert!(codes.insert(carbon_key(&chord).unwrap().0), "{key}");
        }
        assert_eq!(codes.len(), 54);
        assert!(carbon_key(&Chord::default()).is_err());
        assert!(carbon_key(&Chord::workspace_default(1)).is_err());
    }

    #[test]
    fn registration_failure_save_failure_disable_and_drop_are_transactional() -> Result<()> {
        struct Key<'a>(&'a RefCell<Vec<String>>, String);
        impl Drop for Key<'_> {
            fn drop(&mut self) {
                self.0.borrow_mut().retain(|key| key != &self.1);
            }
        }
        let held = RefCell::new(vec![]);
        let reserve = |chord: &Chord| {
            anyhow::ensure!(!held.borrow().contains(&chord.key), "already held");
            held.borrow_mut().push(chord.key.clone());
            Ok(Key(&held, chord.key.clone()))
        };
        let mut binding = Binding(None);
        let v = Chord::global_default();
        let k = Chord::record("K", false, true, true, false)?;
        let conflict = |_: &Chord| Err(anyhow!("occupied"));
        assert!(binding.change(&v, conflict, || panic!()).is_err());
        assert!(binding.0.is_none());
        binding.change(&v, reserve, || Ok(()))?;
        binding.change(&v, |_| panic!(), || Ok(()))?;
        assert!(binding.change(&k, conflict, || panic!()).is_err());
        assert!(
            binding
                .change(&k, reserve, || {
                    assert_eq!(*held.borrow(), ["V", "K"]);
                    Err(anyhow!("save failed"))
                })
                .is_err()
        );
        assert_eq!(*held.borrow(), ["V"]);
        assert_eq!(binding.0.as_ref().unwrap().0, v);
        binding.change(&k, reserve, || Ok(()))?;
        assert_eq!(*held.borrow(), ["K"]);
        assert!(
            binding
                .change(&Chord::default(), reserve, || Err(anyhow!("save failed")))
                .is_err()
        );
        assert_eq!(*held.borrow(), ["K"]);
        binding.change(&Chord::default(), |_| panic!(), || Ok(()))?;
        assert!(held.borrow().is_empty());
        assert!(binding.0.is_none());
        binding.change(&v, reserve, || Ok(()))?;
        drop(binding);
        assert!(held.borrow().is_empty());
        Ok(())
    }
}
