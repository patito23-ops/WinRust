//! The user's Winlogon\Shell is put back before rs-shell.exe goes. Also a test target (std and winrust-common only).
use std::path::Path;
use winrust_common::{launch, reg, tf};

/// `restore` first; `remove` deletes files, so it runs only when the shell no longer needs them.
pub(crate) fn restore_then(restore: impl FnOnce() -> Result<(), String>, remove: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    restore().map_err(|e| tf!("не удалось вернуть прежнюю оболочку Windows, поэтому Rust Explorer не удалён: {e}", "the previous Windows shell could not be restored, so Rust Explorer was not removed: {e}", ja: "以前の Windows シェルを復元できなかったため、Rust Explorer は削除されませんでした: {e}", pt: "não foi possível restaurar o shell anterior do Windows, por isso o Rust Explorer não foi removido: {e}", zh: "无法恢复之前的 Windows 外壳，因此未移除 Rust Explorer：{e}", cs: "předchozí prostředí Windows se nepodařilo obnovit, proto Rust Explorer nebyl odebrán: {e}", es: "no se pudo restaurar el shell anterior de Windows, así que no se ha quitado Rust Explorer: {e}", de: "Die vorherige Windows-Shell konnte nicht wiederhergestellt werden, daher wurde Rust Explorer nicht entfernt: {e}", fr: "impossible de rétablir l’interface Windows précédente, Rust Explorer n’a donc pas été supprimé : {e}", tr: "önceki Windows kabuğu geri yüklenemedi, bu yüzden Rust Explorer kaldırılmadı: {e}", tw: "無法還原先前的 Windows 殼層，因此未移除 Rust Explorer：{e}", ko: "이전 Windows 셸을 복원할 수 없어 Rust Explorer를 제거하지 않았습니다: {e}", uk: "не вдалося повернути попередню оболонку Windows, тому Rust Explorer не видалено: {e}"))?;
    remove()
}

/// Whose shell: the signed-in user's; when that cannot be told, the user it was installed for. Never the elevated account's.
pub(crate) fn whose(session: Result<&str, String>, saved: Option<&str>) -> Result<String, String> {
    session.map(str::to_string).or_else(|e| saved.filter(|s| reg::valid_sid(s)).map(str::to_string).ok_or(e))
}

/// The variables `machine_var` leaves out. `profile`: the user's profile folder, not the elevated account's.
pub(crate) fn user_var(name: &str, profile: Option<&Path>) -> Option<String> {
    let under = |sub: &str| profile.map(|p| p.join(sub).display().to_string());
    match name.to_ascii_lowercase().as_str() {
        "programfiles" | "programw6432" => Some(launch::program_files_dir()),
        "userprofile" => profile.map(|p| p.display().to_string()),
        "localappdata" => under(r"AppData\Local"),
        "appdata" => under(r"AppData\Roaming"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn files_go_only_after_the_shell_is_back() {
        let step = Cell::new(0);
        restore_then(|| { assert_eq!(step.replace(1), 0); Ok(()) }, || { assert_eq!(step.replace(2), 1); Ok(()) }).unwrap();
        assert_eq!(step.get(), 2);
        let e = restore_then(|| Err("Shell: 5".into()), || panic!("rs-shell.exe was deleted although it is still the shell")).unwrap_err();
        assert!(e.contains("Shell: 5") && e.contains("Rust Explorer"), "{e}");
    }

    #[test]
    fn the_session_user_comes_first() {
        assert_eq!(whose(Ok("S-1-5-21-1"), Some("S-1-5-21-2")).unwrap(), "S-1-5-21-1");
        assert_eq!(whose(Err("no user".into()), Some("S-1-5-21-2")).unwrap(), "S-1-5-21-2");
        assert_eq!(whose(Err("no user".into()), Some("bad")).unwrap_err(), "no user");
        assert_eq!(whose(Err("no user".into()), None).unwrap_err(), "no user");
    }

    #[test]
    fn user_variables_come_from_the_profile() {
        let p = Path::new(r"C:\Users\José");
        assert_eq!(user_var("LocalAppData", Some(p)).as_deref(), Some(r"C:\Users\José\AppData\Local"));
        assert_eq!(user_var("USERPROFILE", None), None);
        assert_eq!(user_var("USERNAME", Some(p)), None);
    }
}
