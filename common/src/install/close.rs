//! Closes the programs that may hold unsaved work before their files are replaced or removed: every window is asked, as with
//! its own X button, and a program that stays open is an error for the caller, never ended.
use crate::tf;
use std::{collections::{HashMap, HashSet}, path::Path, time::Duration};
use windows_sys::{Win32::{Foundation::{HWND, LPARAM}, System::{RemoteDesktop::ProcessIdToSessionId, Threading::GetCurrentProcessId}, UI::{Input::KeyboardAndMouse::IsWindowEnabled, WindowsAndMessaging::{EnumWindows, GW_OWNER, GetClassNameW, GetWindow, GetWindowThreadProcessId, IsHungAppWindow, IsWindowVisible, PostMessageW, WM_CLOSE}}}, core::BOOL};

const TICK: Duration = Duration::from_millis(200);
/// 30 s: the person may have to answer "Save changes?" in more than one window.
const LIMIT: u32 = 150;
/// 1 s, for a program that shows no window (it may only be starting) and for a question that was answered with Cancel.
const SETTLED: u32 = 5;
/// The copy and move progress of WinRust Explorer (`plugins/rust-explorer/src/progress`): closing that window cancels the job.
const JOB_CLASS: &str = "RxProgress";

/// Programs with something to lose: Notepad's text (wintools) and a copy or move in progress (WinRust Explorer).
pub fn may_hold_work(exe: &str) -> bool {
    ["wintools.exe", "rs-files.exe"].iter().any(|e| e.eq_ignore_ascii_case(exe))
}

#[derive(Clone, Debug, Default)]
pub(super) struct Win {
    id: isize,
    pid: u32,
    visible: bool,
    owned: bool,
    enabled: bool,
    hung: bool,
    job: bool,
}

/// Why a program is still open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Left {
    Open,
    Hung,
    Job,
}

/// What `close_all` needs from Windows; the tests simulate it.
trait Desk {
    /// The processes that must end.
    fn running(&self) -> Vec<u32>;
    /// Their top-level windows, hidden ones too.
    fn windows(&self, pids: &[u32]) -> Vec<Win>;
    /// The process is in our session, so `windows` can see what it shows.
    fn in_sight(&self, pid: u32) -> bool;
    fn ask(&self, window: isize);
    fn end(&self, pid: u32);
    fn pause(&self);
}

fn why(windows: &[Win]) -> Option<Left> {
    let shown = |f: fn(&Win) -> bool| windows.iter().any(|w| w.visible && f(w));
    if shown(|w| w.job) { Some(Left::Job) } else if shown(|w| w.hung) { Some(Left::Hung) } else { None }
}

/// Asks each main window once and waits for the processes to end. A copy in progress or a hung window stops it before
/// anything is asked. Only a process that never had a window (it waits for another program) is ended: it has nothing to save.
fn close_all(d: &impl Desk) -> Result<(), Left> {
    let (mut asked, mut questioned) = (HashSet::new(), HashMap::<isize, u32>::new());
    let (mut seen, mut bare) = (HashSet::new(), HashMap::<u32, u32>::new());
    for tick in 0..LIMIT {
        let pids = d.running();
        if pids.is_empty() {
            return Ok(());
        }
        let windows = d.windows(&pids);
        if let Some(left) = why(&windows).filter(|_| tick == 0) {
            return Err(left);
        }
        seen.extend(windows.iter().map(|w| w.pid));
        for w in windows.iter().filter(|w| w.visible && !w.owned && !w.job) {
            if !w.enabled {
                questioned.insert(w.id, 0); // a dialog is open over it
            } else if asked.insert(w.id) {
                questioned.remove(&w.id);
                d.ask(w.id);
            } else if let Some(n) = questioned.get_mut(&w.id) {
                *n += 1;
                if *n >= SETTLED {
                    return Err(Left::Open); // the question is gone and the window stayed: cancelled
                }
            }
        }
        for &pid in pids.iter().filter(|p| !seen.contains(*p) && d.in_sight(**p)) {
            let n = bare.entry(pid).or_default();
            *n += 1;
            if *n == SETTLED {
                d.end(pid);
            }
        }
        d.pause();
    }
    let pids = d.running();
    if pids.is_empty() { Ok(()) } else { Err(why(&d.windows(&pids)).unwrap_or(Left::Open)) }
}

/// The running copies of one exe, the ones an update renamed to `.old*` too; only the listed processes, if there is a list.
struct Real<'a>(String, Option<&'a [u32]>);

impl Desk for Real<'_> {
    fn running(&self) -> Vec<u32> {
        let me = unsafe { GetCurrentProcessId() };
        crate::proc::list().into_iter().map(|(pid, _)| pid)
            .filter(|&pid| pid != me && self.1.is_none_or(|only| only.contains(&pid)) && crate::proc::exe_path(pid).is_some_and(|p| super::matches_exe_or_old(&p.to_lowercase(), &self.0)))
            .collect()
    }
    fn windows(&self, pids: &[u32]) -> Vec<Win> { windows_of(pids) }
    fn in_sight(&self, pid: u32) -> bool {
        let session = |pid| { let mut s = 0; (unsafe { ProcessIdToSessionId(pid, &mut s) } != 0).then_some(s) };
        session(pid).is_some_and(|s| session(unsafe { GetCurrentProcessId() }) == Some(s))
    }
    fn ask(&self, window: isize) { unsafe { PostMessageW(window as HWND, WM_CLOSE, 0, 0) }; }
    fn end(&self, pid: u32) { crate::proc::kill(pid); }
    fn pause(&self) { std::thread::sleep(TICK); }
}

/// The top windows of these processes.
fn windows_of(pids: &[u32]) -> Vec<Win> {
    unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
        unsafe { (*(lp as *mut Vec<isize>)).push(h as isize) };
        1
    }
    let mut all: Vec<isize> = vec![];
    unsafe { EnumWindows(Some(collect), &mut all as *mut _ as LPARAM) };
    all.into_iter().filter_map(|id| unsafe {
        let (h, mut pid, mut class) = (id as HWND, 0, [0u16; 64]);
        GetWindowThreadProcessId(h, &mut pid);
        pids.contains(&pid).then(|| Win {
            id, pid,
            visible: IsWindowVisible(h) != 0,
            owned: !GetWindow(h, GW_OWNER).is_null(),
            enabled: IsWindowEnabled(h) != 0,
            hung: IsHungAppWindow(h) != 0,
            job: { let n = GetClassNameW(h, class.as_mut_ptr(), 64); String::from_utf16_lossy(&class[..n.max(0) as usize]) == JOB_CLASS },
        })
    }).collect()
}

/// A process of these has a window on the screen.
pub(super) fn any_visible(pids: &[u32]) -> bool {
    windows_of(pids).iter().any(|w| w.visible)
}

/// Closes every running copy of `exe` the normal way, up to 30 s. `Err`: something is still open (the person cancelled, a
/// window hangs, files are being copied) and the caller must not touch the files. `what` is the name shown in the message.
pub fn close_exe(exe: &Path, what: &str) -> Result<(), String> {
    close_all(&Real(exe.to_string_lossy().to_lowercase(), None)).map_err(|left| message(left, what))
}

/// `close_exe` for some of the running copies: a restart leaves the ones that are up to date alone.
pub(super) fn close_pids(exe: &Path, what: &str, pids: &[u32]) -> Result<(), String> {
    close_all(&Real(exe.to_string_lossy().to_lowercase(), Some(pids))).map_err(|left| message(left, what))
}

fn message(left: Left, what: &str) -> String {
    match left {
        Left::Open => tf!("«{what}» всё ещё открыто. Сохраните работу, закройте все его окна и повторите", "{what} is still open. Save your work, close all its windows and try again", ja: "{what} がまだ開いています。作業を保存し、すべてのウィンドウを閉じてからやり直してください", pt: "{what} ainda está aberto. Salve seu trabalho, feche todas as janelas dele e tente de novo", zh: "{what} 仍处于打开状态。请保存工作，关闭其所有窗口后重试", cs: "{what} je stále otevřeno. Uložte si práci, zavřete všechna jeho okna a zkuste to znovu", es: "{what} sigue abierto. Guarda tu trabajo, cierra todas sus ventanas y vuelve a intentarlo", de: "{what} ist noch geöffnet. Speichern Sie Ihre Arbeit, schließen Sie alle Fenster davon und versuchen Sie es erneut", fr: "{what} est encore ouvert. Enregistrez votre travail, fermez toutes ses fenêtres et réessayez", tr: "{what} hâlâ açık. Çalışmanızı kaydedin, tüm pencerelerini kapatın ve yeniden deneyin", tw: "{what} 仍在開啟中。請儲存工作，關閉其所有視窗後再試一次", ko: "{what}이(가) 아직 열려 있습니다. 작업을 저장하고 모든 창을 닫은 뒤 다시 시도하세요", uk: "«{what}» усе ще відкрито. Збережіть роботу, закрийте всі його вікна й повторіть"),
        Left::Hung => tf!("«{what}» не отвечает и не было закрыто. Дождитесь ответа или закройте его сами и повторите", "{what} is not responding and was not closed. Wait for it or close it yourself, then try again", ja: "{what} が応答しないため、閉じませんでした。応答を待つか自分で閉じてから、やり直してください", pt: "{what} não está respondendo e não foi fechado. Aguarde ou feche-o você mesmo e tente de novo", zh: "{what} 没有响应，未将其关闭。请等待其恢复或自行关闭后重试", cs: "{what} neodpovídá a nebylo zavřeno. Počkejte, nebo je zavřete sami a zkuste to znovu", es: "{what} no responde y no se ha cerrado. Espera a que responda o ciérralo tú y vuelve a intentarlo", de: "{what} reagiert nicht und wurde nicht geschlossen. Warten Sie oder schließen Sie es selbst und versuchen Sie es erneut", fr: "{what} ne répond pas et n’a pas été fermé. Attendez ou fermez-le vous-même, puis réessayez", tr: "{what} yanıt vermiyor ve kapatılmadı. Bekleyin veya kendiniz kapatıp yeniden deneyin", tw: "{what} 沒有回應，未將其關閉。請等待其恢復或自行關閉後再試一次", ko: "{what}이(가) 응답하지 않아 닫지 않았습니다. 기다리거나 직접 닫은 뒤 다시 시도하세요", uk: "«{what}» не відповідає, і його не закрито. Зачекайте або закрийте його самі й повторіть"),
        Left::Job => tf!("«{what}» копирует или перемещает файлы. Дождитесь окончания и повторите", "{what} is copying or moving files. Wait until it is done, then try again", ja: "{what} がファイルをコピーまたは移動しています。完了してからやり直してください", pt: "{what} está copiando ou movendo arquivos. Aguarde terminar e tente de novo", zh: "{what} 正在复制或移动文件。请等待完成后重试", cs: "{what} kopíruje nebo přesouvá soubory. Počkejte na dokončení a zkuste to znovu", es: "{what} está copiando o moviendo archivos. Espera a que termine y vuelve a intentarlo", de: "{what} kopiert oder verschiebt gerade Dateien. Warten Sie, bis es fertig ist, und versuchen Sie es erneut", fr: "{what} copie ou déplace des fichiers. Attendez la fin, puis réessayez", tr: "{what} dosya kopyalıyor veya taşıyor. Bitmesini bekleyip yeniden deneyin", tw: "{what} 正在複製或移動檔案。請等待完成後再試一次", ko: "{what}이(가) 파일을 복사하거나 이동하고 있습니다. 끝난 뒤 다시 시도하세요", uk: "«{what}» копіює або переміщує файли. Дочекайтеся завершення й повторіть"),
    }
}

#[cfg(test)]
#[path = "close_tests.rs"]
mod tests;
