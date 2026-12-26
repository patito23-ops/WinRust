//! `enable` and `restore` against a simulated registry; the real one is not touched.
use super::*;
use std::{cell::{Cell, RefCell}, collections::HashMap};

const SID: &str = "S-1-5-21-1-2-3-1001";
const ADMIN: &str = "S-1-5-21-1-2-3-500";
const OURS: &str = r"C:\Program Files\rust-explorer\rs-shell.exe";
const OTHER: &str = r"D:\Apps\Cairo Shell\cairo.exe";

/// `user` is whose HKCU it is, as for a process of that account.
struct Fake {
    user: &'static str,
    values: RefCell<HashMap<String, Raw>>,
    /// Reading, writing or deleting a value with this name fails with "access denied".
    deny: Cell<(&'static str, &'static str)>,
    /// Changes of `Shell` answer "done" and do nothing.
    ignores: bool,
}

fn sz(s: &str) -> Raw { (1, s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()) }
fn no_var(_: &str) -> Option<String> { None }
fn present(p: &Path) -> bool { [OURS, OTHER, r"C:\Windows\explorer.exe"].iter().any(|e| p.to_string_lossy().eq_ignore_ascii_case(e)) || p.ends_with("explorer.exe") }

impl Fake {
    fn new(user: &'static str) -> Self { Fake { user, values: RefCell::default(), deny: Cell::new(("", "")), ignores: false } }
    fn with_shell(self, v: Raw) -> Self { self.put(SID, WINLOGON, SHELL, v); self }
    fn at(&self, key: &str, name: &str) -> String { format!(r"{}\{name}", reg::for_user(key, self.user)) }
    fn put(&self, sid: &str, key: &str, name: &str, v: Raw) { self.values.borrow_mut().insert(format!(r"{}\{name}", reg::for_user(key, sid)), v); }
    fn get(&self, sid: &str, key: &str, name: &str) -> Option<Raw> { self.values.borrow().get(&format!(r"{}\{name}", reg::for_user(key, sid))).cloned() }
    fn shell(&self) -> Option<Raw> { self.get(SID, WINLOGON, SHELL) }
    fn copy(&self) -> Option<Raw> { self.get(SID, COPY_KEY, COPY) }
    fn check(&self, op: &str, name: &str) -> Result<(), u32> { if self.deny.get() == (op, name) { Err(5) } else { Ok(()) } }
    fn enable(&self) { enable(self, OURS, no_var).unwrap(); }
    fn disable(&self) -> Result<bool, String> { disable(self, Path::new(OURS), no_var, present) }
    fn set_shell(&self, v: Option<Raw>) {
        match v {
            Some(v) => self.put(SID, WINLOGON, SHELL, v),
            None => drop(self.values.borrow_mut().remove(&format!(r"{}\{SHELL}", reg::for_user(WINLOGON, SID)))),
        }
    }
    fn restore(&self) -> Result<(), String> { restore(self, SID, Path::new(OURS), no_var, present) }
}

impl Registry for Fake {
    fn read(&self, key: &str, name: &str) -> Result<Option<Raw>, u32> {
        self.check("read", name)?;
        Ok(self.values.borrow().get(&self.at(key, name)).cloned())
    }
    fn write(&self, key: &str, name: &str, value: &Raw) -> Result<(), u32> {
        self.check("write", name)?;
        if !(self.ignores && name == SHELL) { self.values.borrow_mut().insert(self.at(key, name), value.clone()); }
        Ok(())
    }
    fn delete(&self, key: &str, name: &str) -> Result<(), u32> {
        self.check("delete", name)?;
        if !(self.ignores && name == SHELL) { self.values.borrow_mut().remove(&self.at(key, name)); }
        Ok(())
    }
}

#[test]
fn the_old_shell_is_kept_once_and_comes_back() {
    let old = (2, sz(&format!("\"{OTHER}\" /start")).1); // REG_EXPAND_SZ stays one
    let f = Fake::new(SID).with_shell(old.clone());
    for _ in 0..3 {
        f.enable();
        assert_eq!((f.shell(), f.copy()), (Some(sz(OURS)), Some(old.clone())));
    }
    f.restore().unwrap();
    assert_eq!((f.shell(), f.copy()), (Some(old), None));
}

#[test]
fn without_a_value_before_it_is_deleted() {
    let f = Fake::new(SID);
    f.enable();
    f.enable();
    assert_eq!(f.copy(), None);
    f.restore().unwrap();
    assert_eq!(f.shell(), None);
}

#[test]
fn enabled_by_a_version_that_kept_nothing() {
    let f = Fake::new(SID).with_shell(sz(OURS));
    f.enable();
    assert_eq!(f.copy(), None, "our own path is not an original");
    f.restore().unwrap();
    assert_eq!(f.shell(), None);
}

#[test]
fn another_copy_of_rs_shell_is_not_an_original() {
    let f = Fake::new(SID).with_shell(sz(OTHER));
    enable(&f, r"C:\Users\José\bin\rs-shell.exe", no_var).unwrap();
    f.enable();
    assert_eq!(f.copy(), Some(sz(OTHER)));
}

#[test]
fn a_copy_from_an_earlier_time_is_replaced() {
    let f = Fake::new(SID);
    f.put(SID, COPY_KEY, COPY, sz(OTHER)); // enabled, then --disable
    f.enable();
    assert_eq!(f.copy(), None);
}

#[test]
fn a_program_that_is_gone_is_not_restored() {
    for gone in [r"C:\gone\shell.exe", r#""C:\gone\my shell.exe" /x"#, "nothing.exe", r"%NOPE%\shell.exe", r"\\server\share\shell.exe", "", OURS] {
        let f = Fake::new(SID).with_shell(sz(OURS));
        f.put(SID, COPY_KEY, COPY, sz(gone));
        f.restore().unwrap();
        assert_eq!((f.shell(), f.copy()), (None, None), "{gone}");
    }
}

#[test]
fn programs_that_are_there() {
    for line in ["explorer.exe", "explorer", "explorer.exe,helper.exe", OTHER, r"D:\Apps\Cairo Shell\cairo.exe /a b", r#""D:\Apps\Cairo Shell\cairo.exe" /a"#, r"D:/Apps/Cairo Shell/cairo"] {
        let line = line.replace('/', "\\");
        assert!(is_there(&line, present), "{line}");
    }
}

#[test]
fn variables_are_those_of_the_user() {
    let f = Fake::new(SID).with_shell(sz(r"%pf%\rust-explorer\RS-SHELL.EXE"));
    f.put(SID, COPY_KEY, COPY, (2, sz(r"%home%\cairo.exe").1));
    let var = |n: &str| match n { "pf" => Some(r"C:\Program Files".into()), "home" => Some(r"D:\Apps\Cairo Shell".into()), _ => None };
    restore(&f, SID, Path::new(OURS), var, present).unwrap();
    assert_eq!(f.shell(), Some((2, sz(r"%home%\cairo.exe").1)));
}

#[test]
fn a_shell_that_is_not_ours_stays() {
    for shell in [None, Some(sz(OTHER)), Some(sz("explorer.exe")), Some(sz(r"C:\Users\u\bin\rs-shell.exe")), Some((4, vec![1, 0, 0, 0]))] {
        let f = Fake::new(SID);
        if let Some(v) = &shell { f.put(SID, WINLOGON, SHELL, v.clone()); }
        f.put(SID, COPY_KEY, COPY, sz(OTHER));
        f.restore().unwrap();
        assert_eq!(f.shell(), shell);
    }
}

#[test]
fn elevated_as_another_administrator_only_the_users_hive_changes() {
    let f = Fake::new(ADMIN).with_shell(sz(OURS));
    f.put(SID, COPY_KEY, COPY, sz(OTHER));
    f.put(ADMIN, WINLOGON, SHELL, sz(OURS));
    f.put(ADMIN, COPY_KEY, COPY, sz("explorer.exe"));
    f.restore().unwrap();
    assert_eq!(f.shell(), Some(sz(OTHER)));
    assert_eq!((f.get(ADMIN, WINLOGON, SHELL), f.get(ADMIN, COPY_KEY, COPY)), (Some(sz(OURS)), Some(sz("explorer.exe"))));
}

#[test]
fn what_cannot_be_restored_is_an_error() {
    for (deny, copy) in [(("read", SHELL), true), (("read", COPY), true), (("write", SHELL), true), (("delete", SHELL), false)] {
        let f = Fake::new(SID).with_shell(sz(OURS));
        if copy { f.put(SID, COPY_KEY, COPY, sz(OTHER)); }
        f.deny.set(deny);
        let e = f.restore().unwrap_err();
        assert!(e.contains(deny.1) && e.contains(SID), "{e}");
        assert_eq!((f.shell(), f.copy().is_some()), (Some(sz(OURS)), copy), "nothing changed, it can be tried again");
    }
    let f = Fake { ignores: true, ..Fake::new(SID) }.with_shell(sz(OURS));
    assert!(f.restore().is_err(), "a change that did not happen was taken for done");
}

#[test]
fn enable_changes_nothing_when_the_old_value_cannot_be_kept() {
    for deny in [("read", SHELL), ("write", COPY)] {
        let f = Fake::new(SID).with_shell(sz(OTHER));
        f.deny.set(deny);
        assert!(enable(&f, OURS, no_var).is_err());
        assert_eq!(f.shell(), Some(sz(OTHER)));
    }
}

#[test]
fn disable_restores_like_the_uninstall() {
    for (copy, want) in [(Some(sz(OTHER)), Some(sz(OTHER))), (Some(sz(r"C:\gone\shell.exe")), None), (None, None)] {
        let f = Fake::new(SID).with_shell(sz(OURS));
        if let Some(v) = copy { f.put(SID, COPY_KEY, COPY, v); }
        assert_eq!(f.disable(), Ok(true));
        assert_eq!((f.shell(), f.copy()), (want.clone(), None));
        assert_eq!(f.disable(), Ok(false), "a second run finds nothing of ours");
        assert_eq!(f.shell(), want);
    }
}

#[test]
fn disable_leaves_another_shell_alone() {
    let f = Fake::new(SID).with_shell(sz("explorer.exe"));
    f.put(SID, COPY_KEY, COPY, sz(OTHER));
    assert_eq!(f.disable(), Ok(false));
    assert_eq!((f.shell(), f.copy()), (Some(sz("explorer.exe")), None), "the copy is out of date");
    let elsewhere = sz(r"C:\Users\u\bin\rs-shell.exe");
    let f = Fake::new(SID).with_shell(elsewhere.clone());
    f.put(SID, COPY_KEY, COPY, sz(OTHER));
    assert_eq!(f.disable(), Ok(false));
    assert_eq!((f.shell(), f.copy()), (Some(elsewhere), Some(sz(OTHER))), "that copy of rs-shell still needs it");
}

#[test]
fn disable_that_fails_keeps_the_copy() {
    let f = Fake::new(SID).with_shell(sz(OURS));
    f.put(SID, COPY_KEY, COPY, sz(OTHER));
    f.deny.set(("write", SHELL));
    assert!(f.disable().is_err());
    assert_eq!((f.shell(), f.copy()), (Some(sz(OURS)), Some(sz(OTHER))));
}

/// --enable, --disable, `Shell` changes or goes, --enable: what comes back is the last state, by --disable and by the uninstall,
/// also when the old copy could not be deleted in between.
#[test]
fn the_copy_is_always_the_last_state() {
    let states = [None, Some(sz(OTHER)), Some(sz("explorer.exe")), Some((2, sz("explorer.exe").1))];
    for first in &states {
        for last in &states {
            for (uninstall, stuck) in [(false, false), (false, true), (true, false), (true, true)] {
                let f = Fake::new(SID);
                f.set_shell(first.clone());
                f.enable();
                if stuck { f.deny.set(("delete", COPY)); }
                assert_eq!(f.disable(), Ok(true));
                assert_eq!(f.shell(), *first);
                f.deny.set(("", ""));
                f.set_shell(last.clone());
                f.enable();
                f.enable();
                assert_eq!(f.copy(), *last);
                if uninstall { f.restore().unwrap(); } else { assert_eq!(f.disable(), Ok(true)); }
                assert_eq!((f.shell(), f.copy()), (last.clone(), None));
            }
        }
    }
}

#[test]
fn a_shell_changed_without_disable_is_the_last_state_too() {
    for last in [None, Some(sz("explorer.exe"))] {
        let f = Fake::new(SID).with_shell(sz(OTHER));
        f.enable();
        f.set_shell(last.clone());
        f.enable();
        assert_eq!(f.disable(), Ok(true));
        assert_eq!(f.shell(), last);
    }
}
