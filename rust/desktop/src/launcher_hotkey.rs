//! A launcher key is held until its replacement is actually registered.
use crate::Result;

const KEY_A: i32 = 0x1850;
const KEY_B: i32 = 0x1851;

#[cfg(windows)]
pub(crate) fn is_launcher_hotkey(id: usize) -> bool {
    [KEY_A as usize, KEY_B as usize].contains(&id)
}

pub(crate) trait Registry {
    type Owner: Copy;
    type Chord;
    fn parse(value: &str) -> Result<Self::Chord>;
    fn register(&mut self, owner: Self::Owner, id: i32, chord: Self::Chord) -> bool;
    fn unregister(&mut self, owner: Self::Owner, id: i32) -> Result<()>;
}

pub(crate) struct Binding<R: Registry> {
    pub current: String,
    pub error: String,
    active: Option<(R::Owner, i32)>,
    registry: R,
}

impl<R: Registry + Default> Default for Binding<R> {
    fn default() -> Self {
        Self::new(R::default())
    }
}

impl<R: Registry> Binding<R> {
    fn new(registry: R) -> Self {
        Self {
            current: String::new(),
            error: String::new(),
            active: None,
            registry,
        }
    }

    pub(crate) fn bind(&mut self, owner: R::Owner, value: &str) -> Result<()> {
        if self.current == value && self.active.is_some() {
            self.error.clear();
            return Ok(());
        }
        let next = if value.is_empty() {
            None
        } else {
            let chord = R::parse(value)?;
            let id = if self.active.is_some_and(|(_, id)| id == KEY_A) {
                KEY_B
            } else {
                KEY_A
            };
            if !self.registry.register(owner, id, chord) {
                self.error = format!("{value} 已被占用，请换一个组合键");
                return Err(self.error.clone().into());
            }
            Some((owner, id))
        };
        if let Some((window, id)) = self.active {
            if let Err(error) = self.registry.unregister(window, id) {
                if let Some((owner, id)) = next {
                    let _ = self.registry.unregister(owner, id);
                }
                return Err(error);
            }
        }
        self.active = next;
        self.current = value.to_owned();
        self.error.clear();
        Ok(())
    }
}

impl<R: Registry> Drop for Binding<R> {
    fn drop(&mut self) {
        if let Some((owner, id)) = self.active.take() {
            let _ = self.registry.unregister(owner, id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

    #[derive(Default)]
    struct Fixture {
        keys: BTreeMap<(u8, i32), String>,
        calls: Vec<(&'static str, u8, i32)>,
        release_error: Option<(u8, i32)>,
    }

    #[derive(Clone, Default)]
    struct Fake(Rc<RefCell<Fixture>>);

    impl Registry for Fake {
        type Owner = u8;
        type Chord = String;
        fn parse(value: &str) -> Result<String> {
            match value {
                "Ctrl+F2" | "Alt+F3" | "Shift+F4" => Ok(value.into()),
                _ => Err("invalid chord".into()),
            }
        }
        fn register(&mut self, owner: u8, id: i32, chord: String) -> bool {
            let f = &mut *self.0.borrow_mut();
            f.calls.push(("register", owner, id));
            if f.keys.values().any(|key| key == &chord) {
                false
            } else {
                assert!(f.keys.insert((owner, id), chord).is_none());
                true
            }
        }
        fn unregister(&mut self, owner: u8, id: i32) -> Result<()> {
            let f = &mut *self.0.borrow_mut();
            f.calls.push(("unregister", owner, id));
            if f.release_error == Some((owner, id)) {
                return Err("injected release error".into());
            }
            if f.keys.remove(&(owner, id)).is_none() {
                return Err("unknown registration".into());
            }
            Ok(())
        }
    }

    #[test]
    fn invalid_and_contended_keys_do_not_replace_the_current_binding() -> Result<()> {
        let mut registry = Fake::default();
        assert!(registry.register(2, 123, "Alt+F3".into()));
        let mut binding = Binding::new(registry.clone());
        binding.bind(1, "Ctrl+F2")?;
        let calls = registry.0.borrow().calls.len();
        binding.bind(1, "Ctrl+F2")?;
        assert!(binding.bind(1, "Invalid").is_err());
        assert_eq!(
            registry.0.borrow().calls.len(),
            calls,
            "no calls on no-op or parse failure"
        );
        assert!(binding.bind(1, "Alt+F3").is_err());
        assert!(!binding.error.is_empty());
        assert_eq!(binding.current, "Ctrl+F2");
        assert_eq!(
            registry
                .0
                .borrow()
                .keys
                .get(&(1, KEY_A))
                .map(String::as_str),
            Some("Ctrl+F2")
        );
        binding.bind(1, "")?;
        assert_eq!(registry.0.borrow().keys.len(), 1);
        assert!(binding.current.is_empty() && binding.error.is_empty());
        drop(binding);
        assert_eq!(
            registry.0.borrow().keys.get(&(2, 123)).map(String::as_str),
            Some("Alt+F3")
        );
        Ok(())
    }

    #[test]
    fn failed_old_release_undoes_the_new_registration_then_drop_releases_the_owned_key()
    -> Result<()> {
        let registry = Fake::default();
        let mut binding = Binding::new(registry.clone());
        binding.bind(1, "Ctrl+F2")?;
        registry.0.borrow_mut().release_error = Some((1, KEY_A));
        assert!(binding.bind(1, "Shift+F4").is_err());
        assert_eq!(binding.current, "Ctrl+F2");
        assert_eq!(registry.0.borrow().keys.len(), 1);
        assert_eq!(
            &registry.0.borrow().calls[1..],
            &[
                ("register", 1, KEY_B),
                ("unregister", 1, KEY_A),
                ("unregister", 1, KEY_B)
            ]
        );
        registry.0.borrow_mut().release_error = None;
        binding.bind(1, "Shift+F4")?;
        assert_eq!(
            registry
                .0
                .borrow()
                .keys
                .get(&(1, KEY_B))
                .map(String::as_str),
            Some("Shift+F4")
        );
        drop(binding);
        assert!(registry.0.borrow().keys.is_empty());
        Ok(())
    }
}
