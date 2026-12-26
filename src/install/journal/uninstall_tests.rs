//! Uninstalling and trying again, on a simulated Windows and temporary folders; no service or registry value is touched.
use super::*;
use std::{cell::{Cell, RefCell}, collections::BTreeMap, path::PathBuf, sync::atomic::{AtomicU32, Ordering}};

const SEARCH: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Search";
const BOX: &str = "SearchboxTaskbarMode";

/// A user who had Windows Search disabled and the search box hidden before the install.
struct Pc {
    root: PathBuf,
    now: RefCell<BTreeMap<String, String>>,
    changes: Cell<u32>,
    deny: Cell<&'static str>,
    started: Cell<u32>,
}

fn svc(mode: &str) -> Entry { Entry::Svc { name: "WSearch".into(), mode: mode.into() } }
fn sbox(v: &str) -> Entry { Entry::Reg { key: SEARCH.into(), name: BOX.into(), old: Some(("REG_DWORD".into(), v.into())) } }
fn defaults() -> Vec<Entry> { vec![svc("delayed-auto"), sbox("2")] }

impl Pc {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!("winrust-uninstall-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir_all(root.join("rs-search")).unwrap();
        for f in ["rs.exe", "rs-launcher.exe"] { fs::write(root.join("rs-search").join(f), f).unwrap(); }
        let pc = Pc { root, now: RefCell::default(), changes: Cell::new(0), deny: Cell::new(""), started: Cell::new(0) };
        pc.set("WSearch", "disabled");
        pc.set(BOX, "0");
        pc
    }
    fn installed_with_journal() -> Self {
        let pc = Self::new();
        open_at(&pc.journal(), || vec![svc("disabled"), sbox("1")]).unwrap();
        pc
    }
    fn dir(&self) -> PathBuf { self.root.join("rs-search") }
    fn journal(&self) -> PathBuf { self.root.join("journal").join("rust-search.txt") }
    fn set(&self, name: &str, v: &str) { self.now.borrow_mut().insert(name.into(), v.into()); }
    fn state(&self) -> (String, String) { (self.now.borrow()["WSearch"].clone(), self.now.borrow()[BOX].clone()) }
    fn installed(&self) -> bool { self.dir().join("rs.exe").is_file() || half_removed(&self.journal(), &self.dir()) }
    fn restore(&self, e: &Entry) -> Result<(), String> {
        let (name, v) = match e {
            Entry::Svc { name, mode } => (name, mode.clone()),
            Entry::Reg { name, old, .. } => (name, old.clone().unwrap().1),
        };
        if self.deny.get() == name { return Err(format!("{name}: denied")); }
        self.changes.set(self.changes.get() + 1);
        self.set(name, &v);
        Ok(())
    }
    /// The whole uninstall as search.rs runs it; `locked` files cannot be deleted.
    fn uninstall(&self, locked: &[&str]) -> Result<(), String> {
        open_at(&self.journal(), || if self.dir().join("rs.exe").is_file() { defaults() } else { vec![] })?;
        uninstall_with(&self.journal(), &self.dir(), |e| self.restore(e), |gave_back| {
            self.started.set(self.started.get() + u32::from(gave_back));
            Ok(())
        }, |d| {
            for f in fs::read_dir(d).into_iter().flatten().flatten().filter(|f| !locked.contains(&f.file_name().to_str().unwrap())) { fs::remove_file(f.path()).unwrap(); }
            if locked.is_empty() { fs::remove_dir(d).or_else(|e| if d.exists() { Err(e.to_string()) } else { Ok(()) }) } else { Err("os error 32".into()) }
        })
    }
}

impl Drop for Pc {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.root); }
}

fn is(a: &str, b: &str) -> (String, String) { (a.into(), b.into()) }

#[test]
fn removes_everything_and_the_journal_last() {
    let pc = Pc::installed_with_journal();
    pc.uninstall(&[]).unwrap();
    assert_eq!(pc.state(), is("disabled", "1"));
    assert!(!pc.installed() && !pc.dir().exists() && !pc.journal().exists());
    assert_eq!(pc.started.get(), 1);
}

#[test]
fn a_locked_exe_keeps_the_component_and_the_retry_changes_nothing_in_windows() {
    let pc = Pc::installed_with_journal();
    let e = pc.uninstall(&["rs.exe"]).unwrap_err();
    assert!(e.contains("rs.exe") && e.contains("os error 32") && !e.contains("rs-launcher.exe"), "{e}");
    assert!(pc.installed() && pc.journal().is_file());
    assert_eq!((pc.state(), pc.changes.get()), (is("disabled", "1"), 2), "the user's values, not Windows' defaults");
    // the user changes both in between, and it fails once more
    pc.set("WSearch", "demand");
    pc.set(BOX, "3");
    assert!(pc.uninstall(&["rs.exe"]).is_err());
    pc.uninstall(&[]).unwrap();
    assert_eq!((pc.state(), pc.changes.get(), pc.started.get()), (is("demand", "3"), 2, 1));
    assert!(!pc.installed() && !pc.journal().exists());
}

#[test]
fn another_locked_file_keeps_it_installed_without_rs_exe() {
    let pc = Pc::installed_with_journal();
    let e = pc.uninstall(&["rs-launcher.exe"]).unwrap_err();
    assert!(e.contains("rs-launcher.exe"), "{e}");
    assert!(!pc.dir().join("rs.exe").exists() && pc.installed() && pc.journal().is_file());
    pc.uninstall(&[]).unwrap();
    assert_eq!((pc.changes.get(), pc.installed()), (2, false));
}

#[test]
fn an_old_install_without_a_journal_can_be_removed_also_on_the_second_try() {
    let pc = Pc::new();
    pc.uninstall(&[]).unwrap();
    assert_eq!((pc.state(), pc.installed()), (is("delayed-auto", "2"), false));
    let pc = Pc::new();
    assert!(pc.uninstall(&["rs.exe"]).is_err());
    pc.set("WSearch", "disabled");
    pc.uninstall(&[]).unwrap();
    assert_eq!((pc.state(), pc.changes.get()), (is("disabled", "2"), 2), "the defaults were applied twice");
}

#[test]
fn a_setting_that_cannot_be_restored_stops_before_the_files_and_only_it_is_tried_again() {
    let pc = Pc::installed_with_journal();
    pc.deny.set("WSearch");
    assert!(pc.uninstall(&[]).unwrap_err().contains("WSearch"));
    assert!(pc.dir().join("rs.exe").is_file() && pc.dir().join("rs-launcher.exe").is_file() && pc.started.get() == 0);
    assert_eq!(entries_at(&pc.journal()).unwrap(), [svc("disabled")]);
    pc.set(BOX, "3");
    pc.deny.set("");
    pc.uninstall(&[]).unwrap();
    assert_eq!((pc.state(), pc.changes.get()), (is("disabled", "3"), 2));
}

#[test]
fn a_failed_stop_is_reported_and_a_damaged_journal_changes_nothing() {
    let pc = Pc::installed_with_journal();
    let e = uninstall_with(&pc.journal(), &pc.dir(), |e| pc.restore(e), |_| Err("task".into()), |_| Err("busy".into())).unwrap_err();
    assert!(e.contains("task") && e.contains("busy"), "{e}");
    fs::write(pc.journal(), "garbage\n").unwrap();
    assert!(pc.uninstall(&[]).is_err());
    assert!(pc.installed() && pc.dir().join("rs-launcher.exe").is_file());
}

#[test]
fn an_exe_an_antivirus_took_is_not_a_half_done_uninstall() {
    let pc = Pc::installed_with_journal();
    fs::remove_file(pc.dir().join("rs.exe")).unwrap();
    assert!(!pc.installed(), "the journal still has entries: a failed install must be rolled back");
}
