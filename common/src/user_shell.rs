//! The user's own `Winlogon\Shell` (HKCU): `rs-shell --enable` keeps the old value here, `--disable` and the uninstall put it back. The copy
//! lives in that user's hive, not in the installer's journal: `--enable` runs without elevation.
use crate::reg;
use std::path::Path;

const WINLOGON: &str = r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\Winlogon";
const SHELL: &str = "Shell";
const COPY_KEY: &str = r"HKCU\Software\rs-shell";
const COPY: &str = "PreviousShell";
const EXE: &str = "rs-shell.exe";

/// A value as stored: type and bytes, so that REG_EXPAND_SZ comes back as it was.
pub type Raw = (u32, Vec<u8>);

/// What this module needs from the registry; the tests simulate it. An error is a Win32 code, a missing value is `Ok(None)`.
pub trait Registry {
    fn read(&self, key: &str, name: &str) -> Result<Option<Raw>, u32>;
    fn write(&self, key: &str, name: &str, value: &Raw) -> Result<(), u32>;
    /// A value that is already gone is fine.
    fn delete(&self, key: &str, name: &str) -> Result<(), u32>;
}

pub struct Native;

impl Registry for Native {
    fn read(&self, key: &str, name: &str) -> Result<Option<Raw>, u32> { reg::try_raw(key, Some(name)) }
    fn write(&self, key: &str, name: &str, value: &Raw) -> Result<(), u32> { reg::set_value(key, name, value.0, &value.1) }
    fn delete(&self, key: &str, name: &str) -> Result<(), u32> { reg::try_delete(key, name) }
}

fn failed(key: &str, name: &str) -> impl Fn(u32) -> String {
    move |code| format!(r"{key}\{name}: {}", std::io::Error::from_raw_os_error(code as i32))
}

/// The programs a command line may mean: the quoted part, or every piece that ends at a space or a comma, as Windows tries them.
fn programs(line: &str) -> Vec<&str> {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix('"') {
        return rest.split_once('"').map(|(exe, _)| exe.trim()).into_iter().collect();
    }
    line.match_indices([' ', ',']).map(|(i, _)| line[..i].trim()).chain([line]).filter(|p| !p.is_empty()).collect()
}

fn command(value: &Raw, var: impl Fn(&str) -> Option<String>) -> Option<String> {
    reg::text(value.0, &value.1).map(|t| reg::expand(&t, var).replace('/', "\\"))
}

/// The first program of `line` that is there. Only local paths and Windows' own folders: an elevated process must not go to a
/// server the user names.
fn is_there(line: &str, exists: impl Fn(&Path) -> bool) -> bool {
    let windows = crate::launch::windows_dir();
    programs(line).into_iter().flat_map(|p| [p.to_string(), format!("{p}.exe")]).any(|p| {
        if p.contains('\\') {
            p.get(1..3) == Some(":\\") && exists(Path::new(&p))
        } else {
            !p.contains(':') && [&windows, &format!(r"{windows}\System32")].iter().any(|d| exists(&Path::new(d).join(&p)))
        }
    })
}

/// Some copy of rs-shell is the shell, in whatever folder.
fn any_rs_shell(v: &Raw, var: impl Fn(&str) -> Option<String>) -> bool {
    command(v, var).is_some_and(|c| programs(&c).iter().any(|p| p.rsplit('\\').next().is_some_and(|n| n.eq_ignore_ascii_case(EXE))))
}

/// Makes `exe` this user's shell. The value from before is kept first; when a copy of rs-shell is the shell already, what is
/// kept stays as it is, so running it again never loses the original.
pub fn enable(r: &impl Registry, exe: &str, var: impl Fn(&str) -> Option<String>) -> Result<(), String> {
    let old = r.read(WINLOGON, SHELL).map_err(failed(WINLOGON, SHELL))?;
    if !old.as_ref().is_some_and(|v| any_rs_shell(v, var)) {
        match &old {
            Some(v) => r.write(COPY_KEY, COPY, v),
            None => r.delete(COPY_KEY, COPY), // no copy = there was no value; one from an earlier time must not come back
        }.map_err(failed(COPY_KEY, COPY))?;
    }
    let new = (1, exe.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect());
    r.write(WINLOGON, SHELL, &new).map_err(failed(WINLOGON, SHELL))
}

/// `rs-shell --disable`: `restore` for the account this process runs as. `false`: `ours` was not the shell, nothing changed.
pub fn disable(r: &impl Registry, ours: &Path, var: impl Fn(&str) -> Option<String>, exists: impl Fn(&Path) -> bool) -> Result<bool, String> {
    put_back(r, WINLOGON, COPY_KEY, ours, var, exists)
}

/// Before `ours` is deleted: when it is the shell of the user `sid`, the old value comes back.
/// `Err`: the value still names `ours` (or could not be read), so the file must stay.
pub fn restore(r: &impl Registry, sid: &str, ours: &Path, var: impl Fn(&str) -> Option<String>, exists: impl Fn(&Path) -> bool) -> Result<(), String> {
    put_back(r, &reg::for_user(WINLOGON, sid), &reg::for_user(COPY_KEY, sid), ours, var, exists).map(|_| ())
}

/// With no value kept, or one whose program is gone, `Shell` is deleted and Windows starts its normal desktop. Any other shell is
/// left alone, and the copy is then out of date: it goes, unless another copy of rs-shell is the shell and still needs it.
fn put_back(r: &impl Registry, key: &str, copy_key: &str, ours: &Path, var: impl Fn(&str) -> Option<String>, exists: impl Fn(&Path) -> bool) -> Result<bool, String> {
    let ours = ours.to_string_lossy();
    let is_ours = |v: &Raw| command(v, &var).is_some_and(|c| programs(&c).iter().any(|p| p.eq_ignore_ascii_case(&ours)));
    let read = || r.read(key, SHELL).map_err(failed(key, SHELL));
    let now = read()?;
    if !now.as_ref().is_some_and(is_ours) {
        if !now.is_some_and(|v| any_rs_shell(&v, &var)) {
            let _ = r.delete(copy_key, COPY);
        }
        return Ok(false);
    }
    let old = r.read(copy_key, COPY).map_err(failed(copy_key, COPY))?
        .filter(|v| !is_ours(v) && command(v, &var).is_some_and(|c| is_there(&c, &exists)));
    match &old {
        Some(v) => r.write(key, SHELL, v),
        None => r.delete(key, SHELL),
    }.map_err(failed(key, SHELL))?;
    if read()? != old {
        return Err(failed(key, SHELL)(windows_sys::Win32::Foundation::ERROR_WRITE_FAULT));
    }
    let _ = r.delete(copy_key, COPY); // a leftover does no harm: the next --enable replaces it
    Ok(true)
}

#[cfg(test)]
#[path = "user_shell_tests.rs"]
mod tests;
