//! `close_all` against simulated processes and windows; nothing real is closed.
use super::*;
use std::cell::{Cell, RefCell};

/// What a simulated window does when it is asked to close.
#[derive(Clone, Copy, PartialEq)]
enum Does {
    Close,
    /// Shows "Save changes?" for so many ticks, then closes.
    Save(u32),
    /// Shows it for so many ticks, then stays: Cancel.
    Cancel(u32),
    Nothing,
    /// Hides and works on for so many ticks (WinRust Explorer with a small copy).
    Hide(u32),
}

#[derive(Default)]
struct Fake {
    windows: RefCell<Vec<(Win, Does, Option<u32>)>>,
    pids: RefCell<Vec<u32>>,
    elsewhere: Vec<u32>,
    asked: RefCell<Vec<isize>>,
    ended: RefCell<Vec<u32>>,
    ticks: Cell<u32>,
}

impl Fake {
    fn window(self, id: isize, pid: u32, does: Does) -> Self {
        self.with(Win { id, pid, visible: true, enabled: true, ..Default::default() }, does)
    }
    fn with(self, w: Win, does: Does) -> Self {
        let pid = w.pid;
        self.windows.borrow_mut().push((w, does, None));
        self.process(pid)
    }
    fn process(self, pid: u32) -> Self {
        if !self.pids.borrow().contains(&pid) { self.pids.borrow_mut().push(pid); }
        self
    }
    /// The window goes, and its process with the last one.
    fn gone(&self, id: isize) {
        let mut v = self.windows.borrow_mut();
        let pid = v.iter().find(|w| w.0.id == id).unwrap().0.pid;
        v.retain(|w| w.0.id != id);
        if !v.iter().any(|w| w.0.pid == pid) { self.pids.borrow_mut().retain(|p| *p != pid); }
    }
}

impl Desk for Fake {
    fn running(&self) -> Vec<u32> { self.pids.borrow().clone() }
    fn windows(&self, pids: &[u32]) -> Vec<Win> {
        self.windows.borrow().iter().filter(|w| pids.contains(&w.0.pid) && !self.elsewhere.contains(&w.0.pid)).map(|w| w.0.clone()).collect()
    }
    fn in_sight(&self, pid: u32) -> bool { !self.elsewhere.contains(&pid) }
    fn ask(&self, id: isize) {
        self.asked.borrow_mut().push(id);
        let does = {
            let mut v = self.windows.borrow_mut();
            let w = v.iter_mut().find(|w| w.0.id == id).unwrap();
            match w.1 {
                Does::Save(n) | Does::Cancel(n) => { w.0.enabled = false; w.2 = Some(n); }
                Does::Hide(n) => { w.0.visible = false; w.2 = Some(n); }
                _ => {}
            }
            w.1
        };
        if does == Does::Close { self.gone(id); }
    }
    fn end(&self, pid: u32) {
        self.ended.borrow_mut().push(pid);
        self.pids.borrow_mut().retain(|p| *p != pid);
    }
    fn pause(&self) {
        self.ticks.set(self.ticks.get() + 1);
        let mut close = vec![];
        for (w, does, left) in self.windows.borrow_mut().iter_mut() {
            match left {
                Some(0) => {
                    *left = None;
                    w.enabled = true;
                    if !matches!(does, Does::Cancel(_)) { close.push(w.id); }
                }
                Some(n) => *n -= 1,
                None => {}
            }
        }
        close.into_iter().for_each(|id| self.gone(id));
    }
}

fn check(d: &Fake, want: Result<(), Left>, asked: &[isize]) {
    assert_eq!(close_all(d), want);
    assert_eq!(*d.asked.borrow(), asked);
    assert!(d.ended.borrow().is_empty(), "a program with a window was ended by force");
}

#[test]
fn nothing_open_is_done_at_once() {
    let d = Fake::default();
    check(&d, Ok(()), &[]);
    assert_eq!(d.ticks.get(), 0);
}

#[test]
fn closes_normally() {
    check(&Fake::default().window(1, 10, Does::Close), Ok(()), &[1]);
}

#[test]
fn waits_for_the_answer_to_save() {
    check(&Fake::default().window(1, 10, Does::Save(60)), Ok(()), &[1]);
}

#[test]
fn cancel_stops_soon_and_is_asked_once() {
    let d = Fake::default().window(1, 10, Does::Cancel(20));
    check(&d, Err(Left::Open), &[1]);
    assert!(d.ticks.get() < 40, "waited {} ticks after Cancel", d.ticks.get());
}

#[test]
fn an_unanswered_question_or_a_deaf_window_ends_at_the_limit() {
    for does in [Does::Cancel(u32::MAX), Does::Nothing] {
        let d = Fake::default().window(1, 10, does);
        check(&d, Err(Left::Open), &[1]);
        assert_eq!(d.ticks.get(), LIMIT);
    }
}

#[test]
fn a_hung_window_stops_before_any_is_asked() {
    let hung = Win { id: 2, pid: 11, visible: true, enabled: true, hung: true, ..Default::default() };
    let d = Fake::default().window(1, 10, Does::Close).with(hung, Does::Nothing);
    check(&d, Err(Left::Hung), &[]);
    assert_eq!(d.ticks.get(), 0);
}

#[test]
fn several_windows_are_all_asked() {
    let d = Fake::default().window(1, 10, Does::Close).window(2, 10, Does::Save(3)).window(3, 11, Does::Close);
    check(&d, Ok(()), &[1, 2, 3]);
}

#[test]
fn one_of_several_cancels() {
    let d = Fake::default().window(1, 10, Does::Close).window(2, 11, Does::Cancel(2)).window(3, 12, Does::Save(1));
    check(&d, Err(Left::Open), &[1, 2, 3]);
    assert_eq!(d.running(), [11]);
}

#[test]
fn a_window_under_a_dialog_is_asked_when_the_dialog_is_gone() {
    let d = Fake::default().window(1, 10, Does::Close);
    d.windows.borrow_mut()[0].0.enabled = false;
    d.windows.borrow_mut()[0].2 = Some(3);
    d.windows.borrow_mut()[0].1 = Does::Cancel(0); // the dialog that was already open leaves the window there
    assert_eq!(close_all(&d), Err(Left::Open));
    assert_eq!(*d.asked.borrow(), [1]);
}

#[test]
fn a_copy_in_progress_is_not_cancelled() {
    let job = Win { id: 2, pid: 10, visible: true, enabled: true, job: true, ..Default::default() };
    check(&Fake::default().window(1, 10, Does::Close).with(job, Does::Close), Err(Left::Job), &[]);
}

#[test]
fn a_hidden_window_that_still_works_is_waited_for_not_ended() {
    check(&Fake::default().window(1, 10, Does::Hide(30)), Ok(()), &[1]);
    let hidden = Win { id: 1, pid: 10, enabled: true, ..Default::default() }; // the next attempt finds it hidden
    check(&Fake::default().with(hidden, Does::Nothing), Err(Left::Open), &[]);
}

#[test]
fn only_a_process_without_windows_in_this_session_is_ended() {
    let d = Fake::default().process(10);
    assert_eq!(close_all(&d), Ok(()));
    assert_eq!(*d.ended.borrow(), [10]);
    let other = Fake { elsewhere: vec![11], ..Default::default() }.window(1, 11, Does::Close); // another user's Notepad
    check(&other, Err(Left::Open), &[]);
}

#[test]
fn programs_with_work_to_lose() {
    assert!(may_hold_work("wintools.exe") && may_hold_work("RS-Files.exe"));
    assert!(!may_hold_work("wiztree.exe") && !may_hold_work("photoview.exe"));
}

/// The Win32 side, on a hidden window of this test: it is found with its state, and asking posts WM_CLOSE.
#[test]
fn a_real_window_is_found_and_asked() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, MSG, PM_REMOVE, PeekMessageW, WS_OVERLAPPEDWINDOW};
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    unsafe {
        let h = CreateWindowExW(0, class.as_ptr(), std::ptr::null(), WS_OVERLAPPEDWINDOW, 0, 0, 10, 10, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
        assert!(!h.is_null());
        let me = GetCurrentProcessId();
        let w = windows_of(&[me]).into_iter().find(|w| w.id == h as isize).expect("the window is not in the list");
        assert!(w.pid == me && !w.visible && !w.owned && w.enabled && !w.job);
        let real = Real(String::new(), None);
        assert!(real.in_sight(me));
        real.ask(h as isize);
        let mut m: MSG = std::mem::zeroed();
        assert_ne!(PeekMessageW(&mut m, h, WM_CLOSE, WM_CLOSE, PM_REMOVE), 0);
        DestroyWindow(h);
    }
}
