//! Small Win32 boundary: protected ACLs, reparse checks, and atomic replacement.
use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::c_void,
    fs,
    mem::{align_of, size_of},
    os::windows::ffi::OsStrExt,
    path::{Component, Path},
    ptr::null_mut,
    sync::OnceLock,
};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE_FLAG_INHERIT, LocalFree,
        SetHandleInformation,
    },
    Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
    },
    Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, GetAce,
        GetSecurityDescriptorDacl, GetTokenInformation, OWNER_SECURITY_INFORMATION,
        PROTECTED_DACL_SECURITY_INFORMATION, SECURITY_ATTRIBUTES, TOKEN_INFORMATION_CLASS,
        TOKEN_OWNER, TOKEN_QUERY, TOKEN_USER, TokenOwner, TokenUser,
    },
    Storage::FileSystem::{
        CreateDirectoryW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};
fn wide(path: &Path) -> Result<Vec<u16>> {
    let mut v: Vec<u16> = path.as_os_str().encode_wide().collect();
    ensure!(!v.contains(&0), "NUL in path");
    v.push(0);
    Ok(v)
}
struct Local(*mut c_void);
impl Drop for Local {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}
fn sid_text(sid: *mut c_void) -> Result<String> {
    ensure!(!sid.is_null(), "Missing Windows SID");
    let mut p = null_mut();
    // SAFETY: callers supply a valid SID owned by a live token/security descriptor.
    ensure!(
        unsafe { ConvertSidToStringSidW(sid, &mut p) } != 0,
        "ConvertSidToStringSidW: {}",
        std::io::Error::last_os_error()
    );
    let allocation = Local(p.cast());
    let mut n = 0;
    // SAFETY: API returned a NUL-terminated UTF-16 string allocated by LocalAlloc.
    unsafe {
        while *p.add(n) != 0 {
            n += 1;
        }
    }
    let text = String::from_utf16(unsafe { std::slice::from_raw_parts(p, n) })?;
    drop(allocation);
    Ok(text)
}
fn token_sid(class: TOKEN_INFORMATION_CLASS) -> Result<String> {
    let mut token = null_mut();
    ensure!(
        unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } != 0,
        "OpenProcessToken failed"
    );
    let result = (|| -> Result<String> {
        let mut length = 0;
        unsafe {
            GetTokenInformation(token, class, null_mut(), 0, &mut length);
        }
        ensure!(
            length as usize >= size_of::<TOKEN_USER>().min(size_of::<TOKEN_OWNER>()),
            "Missing token information"
        );
        // usize backing keeps the token structure and its SID correctly aligned.
        let mut data =
            vec![0usize; (length as usize + align_of::<usize>() - 1) / size_of::<usize>()];
        ensure!(
            unsafe {
                GetTokenInformation(token, class, data.as_mut_ptr().cast(), length, &mut length)
            } != 0,
            "GetTokenInformation failed"
        );
        // SAFETY: the API filled the buffer with the structure selected by `class`.
        let sid = if class == TokenOwner {
            unsafe { &*data.as_ptr().cast::<TOKEN_OWNER>() }.Owner
        } else {
            unsafe { &*data.as_ptr().cast::<TOKEN_USER>() }.User.Sid
        };
        sid_text(sid)
    })();
    unsafe {
        CloseHandle(token);
    }
    result
}
fn user_sid() -> Result<String> {
    static SID: OnceLock<String> = OnceLock::new();
    if let Some(s) = SID.get() {
        return Ok(s.clone());
    }
    let text = token_sid(TokenUser)?;
    let _ = SID.set(text.clone());
    Ok(text)
}
/// Objects this process creates are owned by the token's default owner. That is the
/// user, except for an elevated administrator, whose files belong to the
/// Administrators group. Such a process is already inside that trust boundary.
fn owned_by_this_process(owner: &str) -> Result<bool> {
    static SID: OnceLock<String> = OnceLock::new();
    if owner == user_sid()? {
        return Ok(true);
    }
    let default = match SID.get() {
        Some(s) => s.clone(),
        None => {
            let s = token_sid(TokenOwner)?;
            let _ = SID.set(s.clone());
            s
        }
    };
    Ok(owner == default)
}
/// The MCP client's pipes must not leak into the detached companion, which would
/// keep them open after this process exits. Child stdio is passed explicitly.
pub fn stop_inheriting_stdio() {
    use std::os::windows::io::AsRawHandle;
    for handle in [
        std::io::stdin().as_raw_handle(),
        std::io::stdout().as_raw_handle(),
        std::io::stderr().as_raw_handle(),
    ] {
        // SAFETY: a failure on a missing or closed standard handle is harmless.
        if !handle.is_null() {
            unsafe {
                SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}
fn descriptor() -> Result<Local> {
    let sddl = format!(
        "O:{}D:P(A;OICI;FA;;;{})(A;OICI;FA;;;SY)",
        user_sid()?,
        user_sid()?
    );
    let v: Vec<u16> = sddl.encode_utf16().chain(Some(0)).collect();
    let mut p = null_mut();
    ensure!(
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                v.as_ptr(),
                SDDL_REVISION_1,
                &mut p,
                null_mut(),
            )
        } != 0,
        "Cannot create private security descriptor"
    );
    Ok(Local(p))
}
/// A null/public DACL or a foreign owner is never accepted as private state.
pub fn check_private(path: &Path, directory: bool) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    ensure!(
        !crate::config::is_link(&m),
        "Reparse point in private state"
    );
    ensure!(
        if directory { m.is_dir() } else { m.is_file() },
        "Unexpected private-state file type"
    );
    let mut name = wide(path)?;
    let mut owner = null_mut();
    let mut acl: *mut ACL = null_mut();
    let mut sd = null_mut();
    let status = unsafe {
        GetNamedSecurityInfoW(
            name.as_mut_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut acl,
            null_mut(),
            &mut sd,
        )
    };
    ensure!(
        status == ERROR_SUCCESS,
        "Cannot inspect Windows state ACL: {status}"
    );
    let _allocation = Local(sd);
    let sid = user_sid()?;
    ensure!(
        owned_by_this_process(&sid_text(owner)?)?,
        "Private state is owned by a different user"
    );
    ensure!(!acl.is_null(), "Private state has a null DACL");
    let count = unsafe { (*acl).AceCount };
    let mut user_allowed = false;
    for index in 0..count {
        let mut ace = null_mut();
        ensure!(
            unsafe { GetAce(acl, index as u32, &mut ace) } != 0,
            "Cannot inspect ACL entry"
        );
        let header = unsafe { &*ace.cast::<ACE_HEADER>() };
        match header.AceType {
            0 => {
                ensure!(
                    header.AceSize as usize >= size_of::<ACCESS_ALLOWED_ACE>(),
                    "Invalid ACL entry"
                );
                let allowed = unsafe { &*ace.cast::<ACCESS_ALLOWED_ACE>() };
                let entry_sid = sid_text((&allowed.SidStart as *const u32).cast_mut().cast())?;
                ensure!(
                    entry_sid == sid || entry_sid == "S-1-5-18",
                    "Private state grants access to another principal"
                );
                if entry_sid == sid && allowed.Mask & 0x001f01ff == 0x001f01ff {
                    user_allowed = true;
                }
            }
            1 => {} // Deny entries cannot broaden access.
            _ => bail!("Unsupported ACL entry; rerun the installer to restore a private ACL"),
        }
    }
    ensure!(
        user_allowed,
        "Private state must grant full control to its user"
    );
    Ok(())
}
pub fn private_dir(path: &Path) -> Result<()> {
    if let Ok(m) = fs::symlink_metadata(path) {
        ensure!(
            m.is_dir() && !crate::config::is_link(&m),
            "Refusing non-directory/reparse point state"
        );
        // Rewriting a DACL propagates through every file below; skip it when nothing needs repair.
        if check_private(path, true).is_ok() {
            return Ok(());
        }
    } else {
        let parent = path.parent().context("No state parent")?;
        if !parent.exists() {
            private_dir(parent)?;
        }
        let sd = descriptor()?;
        let attr = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: 0,
        };
        let w = wide(path)?;
        let ok = unsafe { CreateDirectoryW(w.as_ptr(), &attr) };
        if ok == 0 {
            let e = std::io::Error::last_os_error();
            ensure!(
                e.raw_os_error() == Some(ERROR_ALREADY_EXISTS as i32),
                "Cannot create private directory: {e}"
            );
        }
    }
    // Never take ownership of another user's directory while repairing permissions.
    let mut name = wide(path)?;
    let mut owner = null_mut();
    let mut old = null_mut();
    let status = unsafe {
        GetNamedSecurityInfoW(
            name.as_mut_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            null_mut(),
            null_mut(),
            &mut old,
        )
    };
    ensure!(
        status == ERROR_SUCCESS,
        "Cannot inspect state owner: {status}"
    );
    let old_sd = Local(old);
    ensure!(
        owned_by_this_process(&sid_text(owner)?)?,
        "State belongs to another Windows user"
    );
    drop(old_sd);
    let sd = descriptor()?;
    let mut present = 0;
    let mut defaulted = 0;
    let mut acl = null_mut();
    ensure!(
        unsafe { GetSecurityDescriptorDacl(sd.0, &mut present, &mut acl, &mut defaulted) } != 0
            && present != 0,
        "Cannot read private DACL"
    );
    let status = unsafe {
        SetNamedSecurityInfoW(
            name.as_mut_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            acl,
            null_mut(),
        )
    };
    ensure!(
        status == ERROR_SUCCESS,
        "Cannot protect state ACL: {status}"
    );
    check_private(path, true)
}
pub fn atomic_replace(from: &Path, to: &Path) -> Result<()> {
    replace(from, to, true)
}
/// `durable` adds MOVEFILE_WRITE_THROUGH; the rename is atomic either way.
pub fn replace(from: &Path, to: &Path, durable: bool) -> Result<()> {
    if let Ok(m) = fs::symlink_metadata(to) {
        ensure!(
            !crate::config::is_link(&m),
            "Refusing a reparse-point destination"
        );
    }
    let from = wide(from)?;
    let to = wide(to)?;
    for attempt in 0..5 {
        if unsafe {
            MoveFileExW(
                from.as_ptr(),
                to.as_ptr(),
                if durable {
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH
                } else {
                    MOVEFILE_REPLACE_EXISTING
                },
            )
        } != 0
        {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        if !matches!(e.raw_os_error(), Some(5) | Some(32) | Some(33)) || attempt == 4 {
            return Err(e.into());
        }
        std::thread::sleep(std::time::Duration::from_millis(10 << attempt));
    }
    unreachable!()
}
pub fn validate_external_path(path: &Path) -> Result<()> {
    for component in path.components() {
        match component {
            Component::Prefix(p) => {
                use std::path::Prefix;
                ensure!(
                    matches!(p.kind(), Prefix::Disk(_) | Prefix::UNC(_, _)),
                    "Use a normal drive or UNC path, not a device path"
                );
            }
            Component::Normal(name) => {
                let s = name.to_str().context("Path is not Unicode")?;
                let base = s.split('.').next().unwrap_or("").to_ascii_uppercase();
                ensure!(
                    !s.contains([':', '<', '>', '"', '|', '?', '*']) && !s.ends_with(['.', ' ']),
                    "Invalid Windows filename or alternate data stream"
                );
                ensure!(
                    !["CON", "PRN", "AUX", "NUL"].contains(&base.as_str())
                        && !(base.len() == 4
                            && (base.starts_with("COM") || base.starts_with("LPT"))
                            && matches!(base.as_bytes()[3], b'1'..=b'9')),
                    "Reserved Windows device name"
                );
            }
            _ => {}
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_acl_round_trip() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("private");
        private_dir(&p).unwrap();
        check_private(&p, true).unwrap();
        crate::config::atomic_write(&p.join("one.json"), b"{}").unwrap();
        check_private(&p.join("one.json"), false).unwrap();
    }
    #[test]
    fn replacement_keeps_new_contents() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("private");
        private_dir(&p).unwrap();
        let f = p.join("x");
        crate::config::atomic_write(&f, b"old").unwrap();
        crate::config::atomic_write(&f, b"new").unwrap();
        assert_eq!(fs::read(f).unwrap(), b"new");
    }
    #[test]
    fn windows_path_device_checks() {
        for p in [
            r"C:\photos\a.jpg:secret",
            r"C:\photos\NUL.jpg",
            r"\\.\C:\photos\a.jpg",
        ] {
            assert!(validate_external_path(Path::new(p)).is_err());
        }
        assert!(validate_external_path(Path::new(r"C:\Photos\Autumn.jpg")).is_ok());
    }
}
