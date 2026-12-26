//! The signed-in user's profile folder. Also a test target (std and winrust-common only).
use std::path::{Path, PathBuf};
use winrust_common::{launch, tf};

/// The profile folder of `sid`, which must exist: an elevated install that creates what is missing would otherwise make a
/// false one. `read` is a native registry read (reg.exe prints in the OEM code page: "José" came back as "Jos\u{FFFD}").
pub(crate) fn profile_dir(
    sid: &str,
    read: impl Fn(&str, &str) -> Option<String>,
    var: impl Fn(&str) -> Option<String>,
    exists: impl Fn(&Path) -> bool,
) -> Result<PathBuf, String> {
    let key = format!(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\{sid}");
    let raw = read(&key, "ProfileImagePath").filter(|p| !p.trim().is_empty()).ok_or_else(|| tf!(r"не удалось прочитать папку профиля пользователя: {key}\ProfileImagePath", r"could not read the user's profile folder: {key}\ProfileImagePath", ja: r"ユーザーのプロファイル フォルダーを読み取れませんでした: {key}\ProfileImagePath", pt: r"não foi possível ler a pasta de perfil do usuário: {key}\ProfileImagePath", zh: r"无法读取用户的配置文件夹：{key}\ProfileImagePath", cs: r"nepodařilo se přečíst složku profilu uživatele: {key}\ProfileImagePath", es: r"no se pudo leer la carpeta de perfil del usuario: {key}\ProfileImagePath", de: r"Der Profilordner des Benutzers konnte nicht gelesen werden: {key}\ProfileImagePath", fr: r"impossible de lire le dossier de profil de l’utilisateur : {key}\ProfileImagePath", tr: r"kullanıcının profil klasörü okunamadı: {key}\ProfileImagePath", tw: r"無法讀取使用者的設定檔資料夾：{key}\ProfileImagePath", ko: r"사용자의 프로필 폴더를 읽을 수 없습니다: {key}\ProfileImagePath", uk: r"не вдалося прочитати теку профілю користувача: {key}\ProfileImagePath"))?;
    let dir = PathBuf::from(expand(&raw, var));
    if dir.is_absolute() && exists(&dir) {
        return Ok(dir);
    }
    Err(tf!("папка профиля пользователя не найдена: {}", "the user's profile folder was not found: {}", ja: "ユーザーのプロファイル フォルダーが見つかりません: {}", pt: "a pasta de perfil do usuário não foi encontrada: {}", zh: "找不到用户的配置文件夹：{}", cs: "složka profilu uživatele nebyla nalezena: {}", es: "no se encontró la carpeta de perfil del usuario: {}", de: "Der Profilordner des Benutzers wurde nicht gefunden: {}", fr: "le dossier de profil de l’utilisateur est introuvable : {}", tr: "kullanıcının profil klasörü bulunamadı: {}", tw: "找不到使用者的設定檔資料夾：{}", ko: "사용자의 프로필 폴더를 찾을 수 없습니다: {}", uk: "теку профілю користувача не знайдено: {}", dir.display()))
}

/// `%NAME%` replaced where `var` knows the name; the rest stays as written (a folder name may hold a `%`).
fn expand(s: &str, var: impl Fn(&str) -> Option<String>) -> String {
    let (mut out, mut rest) = (String::new(), s);
    while let Some((before, after)) = rest.split_once('%') {
        out.push_str(before);
        match after.split_once('%').and_then(|(name, tail)| Some((var(name)?, tail))) {
            Some((value, tail)) => {
                out.push_str(&value);
                rest = tail;
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out + rest
}

/// The variables that are the same for every account. Not the process environment: with UAC answered by another
/// administrator its %USERPROFILE% and %USERNAME% are that administrator's.
pub(crate) fn machine_var(name: &str) -> Option<String> {
    match name.to_ascii_lowercase().as_str() {
        "systemroot" | "windir" => Some(launch::windows_dir()),
        "systemdrive" => launch::windows_dir().get(..2).map(str::to_string),
        "programdata" | "allusersprofile" => Some(launch::program_data_dir()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winrust_common::reg;

    const USER: &str = "S-1-5-21-1-2-3-1001";
    const ADMIN: &str = "S-1-5-21-1-2-3-500";

    /// Name, and its bytes in the OEM code page of a system in that language (850, 850, 866).
    const NAMES: [(&str, &[u8]); 3] = [("José", b"Jos\x82"), ("Muñoz", b"Mu\xa4oz"), ("Иван", b"\x88\xa2\xa0\xad")];

    /// `ProfileImagePath` as the registry stores it (REG_EXPAND_SZ, UTF-16), decoded by the function behind `reg::get_text`.
    fn native(path: &str) -> Option<String> {
        let bytes: Vec<u8> = path.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        reg::text(2, &bytes)
    }

    /// The same value as reg.exe prints it: `name` in the OEM code page, taken for UTF-8.
    fn reg_exe(name: &[u8]) -> Option<String> {
        let out = [&b"\r\nHKEY_LOCAL_MACHINE\\X\r\n    ProfileImagePath    REG_EXPAND_SZ    C:\\Users\\"[..], name, b"\r\n\r\n"].concat();
        reg::value(&String::from_utf8_lossy(&out)).map(|(_, d)| d.to_string())
    }

    /// `profile_dir` on a made-up ProfileList and a made-up disk: no test reads the real registry or a real profile.
    fn find(sid: &str, list: &[(&str, &str)], folders: &[&str]) -> Result<PathBuf, String> {
        let read = |key: &str, name: &str| {
            let sid = key.strip_prefix(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\")?;
            let (_, path) = list.iter().find(|(s, _)| *s == sid && name == "ProfileImagePath")?;
            native(path)
        };
        let var = |name: &str| name.eq_ignore_ascii_case("SystemDrive").then(|| "D:".to_string());
        profile_dir(sid, read, var, |p| folders.iter().any(|f| Path::new(f) == p))
    }

    #[test]
    fn keeps_accents_and_cyrillic() {
        for (name, _) in NAMES {
            let path = format!(r"C:\Users\{name}");
            assert_eq!(find(USER, &[(USER, &path)], &[&path]), Ok(PathBuf::from(&path)), "{name}");
        }
    }

    #[test]
    fn a_garbled_path_is_an_error_not_a_new_folder() {
        for (name, oem) in NAMES {
            let real = PathBuf::from(format!(r"C:\Users\{name}"));
            let e = profile_dir(USER, |_, _| reg_exe(oem), |_| None, |p| p == real).unwrap_err();
            assert!(e.contains('\u{FFFD}') && e.contains("не найдена"), "{e}");
        }
    }

    #[test]
    fn takes_the_signed_in_user_not_the_administrator_who_answered_uac() {
        let list = [(ADMIN, r"C:\Users\Admin"), (USER, r"C:\Users\Muñoz")];
        let folders = [r"C:\Users\Admin", r"C:\Users\Muñoz"];
        assert_eq!(find(USER, &list, &folders), Ok(r"C:\Users\Muñoz".into()));
        assert_eq!(find(ADMIN, &list, &folders), Ok(r"C:\Users\Admin".into()));
    }

    #[test]
    fn expands_machine_variables_only() {
        assert_eq!(find(USER, &[(USER, r"%systemdrive%\Users\José")], &[r"D:\Users\José"]), Ok(r"D:\Users\José".into()));
        assert_eq!(find(USER, &[(USER, r"C:\Users\100% %a%")], &[r"C:\Users\100% %a%"]), Ok(r"C:\Users\100% %a%".into()));
        for name in ["USERPROFILE", "USERNAME", "LOCALAPPDATA", "APPDATA", "HOMEPATH"] {
            assert_eq!(machine_var(name), None, "{name} is the installer account's");
        }
        assert_eq!(machine_var("SystemRoot"), Some(launch::windows_dir()));
        assert_eq!(machine_var("SystemDrive").unwrap().len(), 2);
        assert!(find(USER, &[(USER, "%USERPROFILE%")], &[r"C:\Users\Admin"]).is_err());
    }

    #[test]
    fn an_unreadable_empty_or_relative_path_is_an_error() {
        let e = find(USER, &[(ADMIN, r"C:\Users\Admin")], &[r"C:\Users\Admin"]).unwrap_err();
        assert!(e.contains(USER) && e.contains("не удалось прочитать"), "{e}");
        assert!(find("", &[(USER, r"C:\Users\José")], &[r"C:\Users\José"]).is_err());
        assert!(find(USER, &[(USER, " ")], &[" "]).is_err());
        assert!(find(USER, &[(USER, r"Users\José")], &[r"Users\José"]).is_err());
    }
}
