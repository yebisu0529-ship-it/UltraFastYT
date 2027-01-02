//! Windows DPAPI and non-Windows sealed file storage for login sessions and secrets.
//!
//! Login tokens and cookies are secrets: they must never rest in plaintext
//! on disk. On Windows this module wraps the session JSON in a DPAPI blob
//! (`CryptProtectData`, bound to the current Windows user) plus
//! app-specific entropy ([`SESSION_ENTROPY`]), and parks it in
//! `<data_dir>/session.dpapi` through a `.part` file + rename, so a reader
//! never observes a half-written secret.
//!
//! The Windows bindings are declared directly against `crypt32`/`kernel32` (zero
//! Cargo.toml changes), and every DPAPI-allocated output buffer is released
//! with `LocalFree` via the RAII `LocalMem` guard, so no path can leak or
//! double-free a returned `pbData`.
//!
//! On non-Windows targets (Unix/Linux/macOS), where Win32 DPAPI is unavailable,
//! new blobs are sealed with a random per-user master key. The key lives in the
//! OS keyring or in an owner-only file, and legacy blobs remain readable.

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use crate::error::{WinError, WinResult};

/// Maximum encrypted credential/session blob size accepted on read (1 MiB).
const MAX_DPAPI_BLOB_BYTES: usize = 1024 * 1024;

/// App-specific entropy mixed into every session blob.
///
/// DPAPI already binds ciphertext to the current Windows user; this extra
/// byte string additionally binds it to KODAMA's session format, so foreign
/// DPAPI blobs (browser cookies, other apps) are refused here — and our
/// blobs are refused by code that uses different entropy. Changing this
/// value invalidates every stored session.
const SESSION_ENTROPY: &[u8] = b"rytm-ytm-session-v1";

/// `CRYPTPROTECT_UI_FORBIDDEN`: DPAPI must never open a prompt. The player
/// is a single-threaded GUI app; a hidden modal dialog is worse than a
/// clean login failure.
#[cfg(windows)]
const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x01;

#[cfg(windows)]
mod ffi {
    use std::ffi::c_void;

    use crate::error::{WinError, WinResult};

    /// Mirror of `CRYPTOAPI_BLOB` (a.k.a. `CRYPT_INTEGER_BLOB` /
    /// `DATA_BLOB`): a plain length + pointer pair.
    #[repr(C)]
    pub(super) struct CryptoBlob {
        pub cb_data: u32,
        pub pb_data: *mut u8,
    }

    impl CryptoBlob {
        /// Input blob over `bytes`; DPAPI treats `pbData` as read-only even
        /// though the C header declares it mutable.
        pub(super) fn try_from_slice(bytes: &[u8]) -> WinResult<Self> {
            let cb_data = u32::try_from(bytes.len()).map_err(|_| {
                WinError::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "DPAPI blob exceeds u32::MAX bytes",
                ))
            })?;
            Ok(Self {
                cb_data,
                pb_data: bytes.as_ptr().cast_mut(),
            })
        }
    }

    #[link(name = "crypt32")]
    unsafe extern "system" {
        pub(super) fn CryptProtectData(
            data_in: *const CryptoBlob,
            data_descr: *const u16,
            optional_entropy: *const CryptoBlob,
            pv_reserved: *mut c_void,
            prompt_struct: *const c_void, // `CRYPTPROTECT_PROMPTSTRUCT*`, always NULL here
            flags: u32,
            data_out: *mut CryptoBlob,
        ) -> i32;

        pub(super) fn CryptUnprotectData(
            data_in: *const CryptoBlob,
            data_descr_out: *mut *mut u16,
            optional_entropy: *const CryptoBlob,
            pv_reserved: *mut c_void,
            prompt_struct: *const c_void, // `CRYPTPROTECT_PROMPTSTRUCT*`, always NULL here
            flags: u32,
            data_out: *mut CryptoBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub(super) fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
        pub(super) fn GetLastError() -> u32;
    }

    /// RAII owner of a buffer that DPAPI allocated for an output blob.
    ///
    /// `CryptProtectData`/`CryptUnprotectData` document that the caller must
    /// release `pDataOut.pbData` with `LocalFree`; this guard does exactly
    /// that on drop (and only that), on every return path.
    pub(super) struct LocalMem {
        ptr: *mut u8,
        len: u32,
    }

    impl LocalMem {
        /// Takes ownership of a successful DPAPI output buffer.
        ///
        /// # Safety
        /// `ptr` must be the `pbData` of a blob that a successful
        /// `CryptProtectData`/`CryptUnprotectData` call just produced, with
        /// `len` = its `cbData`, and nothing else may free it.
        pub(super) unsafe fn take(ptr: *mut u8, len: u32) -> Self {
            Self { ptr, len }
        }

        /// Copies the blob into an owned `Vec<u8>`; the DPAPI buffer itself
        /// stays alive (and is freed by `Drop`) until the guard ends.
        pub(super) fn to_vec(&self) -> Vec<u8> {
            if self.ptr.is_null() || self.len == 0 {
                return Vec::new();
            }
            // SAFETY: `ptr`/`len` describe the DPAPI-allocated blob, which
            // stays valid for the guard's lifetime.
            unsafe { std::slice::from_raw_parts(self.ptr, self.len as usize) }.to_vec()
        }
    }

    impl Drop for LocalMem {
        fn drop(&mut self) {
            if !self.ptr.is_null() {
                // SAFETY: the pointer was produced by DPAPI's LocalAlloc'd
                // output blob; `LocalFree` is the documented release path.
                unsafe {
                    let _ = LocalFree(self.ptr.cast::<c_void>());
                }
                self.ptr = std::ptr::null_mut();
            }
        }
    }
}

const SESSION_FILE_NAME: &str = "session.dpapi";
const SESSION_LOCK_FILE_NAME: &str = "session.dpapi.lock";

fn lock_session_file(data_dir: &Path, create_dir: bool) -> WinResult<Option<std::fs::File>> {
    if create_dir {
        std::fs::create_dir_all(data_dir)?;
    } else if !data_dir.is_dir() {
        return Ok(None);
    }

    let lock_path = data_dir.join(SESSION_LOCK_FILE_NAME);
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let file = opts.open(&lock_path)?;
    file.lock()?;
    Ok(Some(file))
}

/// Path of the encrypted session blob inside `data_dir`.
pub fn session_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join(SESSION_FILE_NAME)
}

fn validate_blob_file_name(file_name: &str) -> WinResult<&Path> {
    if file_name.is_empty()
        || file_name == "."
        || file_name.contains("..")
        || file_name.contains('/')
        || file_name.contains('\\')
        || file_name.contains('\0')
    {
        return Err(WinError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("invalid DPAPI blob file name: {file_name:?}"),
        )));
    }

    let path = Path::new(file_name);
    let mut components = path.components();
    match (components.next(), components.next()) {
        (Some(std::path::Component::Normal(_)), None) => Ok(path),
        _ => Err(WinError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("invalid DPAPI blob file name: {file_name:?}"),
        ))),
    }
}

/// Encrypts `plaintext` with DPAPI (current Windows user + `entropy`) and
/// writes the blob to `<data_dir>/<file_name>`, creating `data_dir` when missing.
pub fn save_encrypted_blob(
    data_dir: &Path,
    file_name: &str,
    entropy: &[u8],
    plaintext: &[u8],
) -> WinResult<()> {
    let valid_name = validate_blob_file_name(file_name)?;
    let cipher = protect_bytes_with_entropy(plaintext, entropy)?;
    if cipher.len() > MAX_DPAPI_BLOB_BYTES {
        return Err(WinError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "encrypted DPAPI blob {} exceeds maximum size of {MAX_DPAPI_BLOB_BYTES} bytes",
                data_dir.join(valid_name).display()
            ),
        )));
    }

    std::fs::create_dir_all(data_dir)?;
    let path = data_dir.join(valid_name);
    let part = part_path(&path);
    if let Err(e) = write_part_file(&part, &cipher) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    if let Err(e) = rename_with_av_retry(&part, &path) {
        let _ = std::fs::remove_file(&part);
        return Err(WinError::Io(e));
    }
    tracing::debug!(
        path = %path.display(),
        bytes = cipher.len(),
        "DPAPI blob written"
    );
    Ok(())
}

/// Reads and decrypts `<data_dir>/<file_name>` using `entropy`.
///
/// Returns `Ok(None)` when the file does not exist; a present but
/// undecryptable blob returns [`WinError::Ipc`].
pub fn load_encrypted_blob(
    data_dir: &Path,
    file_name: &str,
    entropy: &[u8],
) -> WinResult<Option<Vec<u8>>> {
    let valid_name = validate_blob_file_name(file_name)?;
    let path = data_dir.join(valid_name);
    let file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(WinError::Io(e)),
    };
    let mut cipher = Vec::new();
    file.take((MAX_DPAPI_BLOB_BYTES + 1) as u64)
        .read_to_end(&mut cipher)?;
    if cipher.len() > MAX_DPAPI_BLOB_BYTES {
        return Err(WinError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "DPAPI blob {} exceeds maximum size of {MAX_DPAPI_BLOB_BYTES} bytes",
                path.display()
            ),
        )));
    }
    Ok(Some(unprotect_bytes_with_entropy(&cipher, entropy)?))
}

/// Removes `<data_dir>/<file_name>` idempotently.
pub fn delete_encrypted_blob(data_dir: &Path, file_name: &str) -> WinResult<()> {
    let valid_name = validate_blob_file_name(file_name)?;
    let path = data_dir.join(valid_name);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(WinError::Io(e)),
    }
}

/// Ensures `path` exists as a directory restricted to the current user (and
/// LocalSystem on Windows). On Unix sets `0o700`; on Windows applies a protected
/// DACL granting full access only to `SY` and the current process user SID.
pub fn ensure_private_dir(path: &Path) -> WinResult<()> {
    if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(WinError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("refusing symlinked private directory {}", path.display()),
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
        if !path.exists() {
            std::fs::DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(path)?;
        }
        let meta = std::fs::symlink_metadata(path)?;
        if !is_regular_non_reparse_dir(&meta) {
            return Err(WinError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("private path is not a regular directory {}", path.display()),
            )));
        }
        let mode = meta.permissions().mode();
        if mode & 0o777 != 0o700 {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(path)?;
        let meta = std::fs::symlink_metadata(path)?;
        if !is_regular_non_reparse_dir(&meta) {
            return Err(WinError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("private path is not a regular directory {}", path.display()),
            )));
        }
        #[cfg(windows)]
        apply_windows_private_dir_dacl(path)?;
        Ok(())
    }
}

#[cfg(windows)]
fn is_safe_windows_dir_attrs(attrs: u32, is_symlink: bool, is_dir: bool) -> bool {
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
    !is_symlink && is_dir && (attrs & FILE_ATTRIBUTE_REPARSE_POINT) == 0
}

fn is_regular_non_reparse_dir(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        is_safe_windows_dir_attrs(
            meta.file_attributes(),
            meta.file_type().is_symlink(),
            meta.is_dir(),
        )
    }
    #[cfg(not(windows))]
    {
        !meta.file_type().is_symlink() && meta.is_dir()
    }
}

/// Removes stale regular files matching `<prefix><pid>-*<suffix>` whose owning
/// `<pid>` is no longer alive (preserving files created by the current or any
/// live sibling instance such as `--web`).
pub fn sweep_stale_pid_files(dir: &Path, prefix: &str, suffix: &str) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let own_pid = std::process::id();
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let Some(rest) = name
            .strip_prefix(prefix)
            .and_then(|s| s.strip_suffix(suffix))
        else {
            continue;
        };
        let Some(pid_token) = rest.split('-').next() else {
            continue;
        };
        let Ok(pid) = pid_token.parse::<u32>() else {
            continue;
        };
        if pid == own_pid || crate::ipc::is_process_alive(pid) {
            continue;
        }
        if std::fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Removes stale regular files ending with `suffix` from `dir`, returning the
/// count deleted. Missing directories or per-file removal errors are skipped.
pub fn sweep_stale_files(dir: &Path, suffix: &str) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let matches = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.ends_with(suffix));
        if matches && std::fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

#[cfg(windows)]
struct AlignedTokenUserBuf(Vec<usize>);

#[cfg(windows)]
impl AlignedTokenUserBuf {
    fn as_token_user(&self) -> &windows::Win32::Security::TOKEN_USER {
        use windows::Win32::Security::TOKEN_USER;
        const {
            assert!(std::mem::align_of::<usize>() >= std::mem::align_of::<TOKEN_USER>());
        }
        assert!(
            self.0.len() * std::mem::size_of::<usize>() >= std::mem::size_of::<TOKEN_USER>(),
            "TokenUser buffer shorter than TOKEN_USER header"
        );
        unsafe { &*(self.0.as_ptr().cast::<TOKEN_USER>()) }
    }
}

#[cfg(windows)]
fn current_process_token_user_buf() -> WinResult<AlignedTokenUserBuf> {
    use std::ffi::c_void;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    let mut raw_token = HANDLE::default();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw_token) }
        .map_err(|e| WinError::Io(std::io::Error::other(format!("OpenProcessToken: {e}"))))?;
    let token = HandleGuard(raw_token);

    let mut needed = 0u32;
    let _ = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut needed) };
    if (needed as usize) < std::mem::size_of::<TOKEN_USER>() {
        return Err(WinError::Io(std::io::Error::other(
            "GetTokenInformation returned invalid length for TokenUser",
        )));
    }
    let words = (needed as usize).div_ceil(std::mem::size_of::<usize>());
    let mut token_buf = vec![0usize; words];
    unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(token_buf.as_mut_ptr().cast::<c_void>()),
            needed,
            &mut needed,
        )
    }
    .map_err(|e| WinError::Io(std::io::Error::other(format!("GetTokenInformation: {e}"))))?;
    Ok(AlignedTokenUserBuf(token_buf))
}

#[cfg(windows)]
fn has_expected_private_dir_dacl_for_sid(
    wide_path: &[u16],
    user_sid: windows::Win32::Security::PSID,
) -> bool {
    use std::ffi::c_void;
    use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::{
        ConvertStringSidToSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT,
    };
    use windows::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACL, ACL_SIZE_INFORMATION, AclSizeInformation, CONTAINER_INHERIT_ACE,
        DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetAclInformation,
        GetSecurityDescriptorControl, OBJECT_INHERIT_ACE, PSECURITY_DESCRIPTOR, PSID,
        SE_DACL_PROTECTED,
    };
    use windows::core::PCWSTR;

    const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
    const FILE_ALL_ACCESS_MASK: u32 = 0x001F_01FF;
    const GENERIC_ALL_MASK: u32 = 0x1000_0000;

    struct LocalAllocGuard(HLOCAL);
    impl Drop for LocalAllocGuard {
        fn drop(&mut self) {
            if !self.0.0.is_null() {
                unsafe {
                    let _ = LocalFree(Some(self.0));
                }
            }
        }
    }

    let mut existing_dacl: *mut ACL = std::ptr::null_mut();
    let mut existing_sd = PSECURITY_DESCRIPTOR::default();
    let status = unsafe {
        GetNamedSecurityInfoW(
            PCWSTR(wide_path.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(&mut existing_dacl),
            None,
            &mut existing_sd,
        )
    };
    if status != ERROR_SUCCESS || existing_sd.0.is_null() {
        return false;
    }
    let _sd_guard = LocalAllocGuard(HLOCAL(existing_sd.0));
    if existing_dacl.is_null() {
        return false;
    }

    let mut control = 0u16;
    let mut revision = 0u32;
    if unsafe { GetSecurityDescriptorControl(existing_sd, &mut control, &mut revision) }.is_err() {
        return false;
    }
    if (control & SE_DACL_PROTECTED.0) == 0 {
        return false;
    }

    let mut acl_size = ACL_SIZE_INFORMATION {
        AceCount: 0,
        AclBytesInUse: 0,
        AclBytesFree: 0,
    };
    if unsafe {
        GetAclInformation(
            existing_dacl.cast_const(),
            (&raw mut acl_size).cast::<c_void>(),
            std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
    }
    .is_err()
        || acl_size.AceCount == 0
    {
        return false;
    }

    let wide_system_sid: [u16; 9] = [
        b'S' as u16,
        b'-' as u16,
        b'1' as u16,
        b'-' as u16,
        b'5' as u16,
        b'-' as u16,
        b'1' as u16,
        b'8' as u16,
        0,
    ];
    let mut system_sid = PSID::default();
    if unsafe { ConvertStringSidToSidW(PCWSTR(wide_system_sid.as_ptr()), &mut system_sid) }.is_err()
        || system_sid.0.is_null()
    {
        return false;
    }
    let _system_sid_guard = LocalAllocGuard(HLOCAL(system_sid.0));

    let expected_flags = CONTAINER_INHERIT_ACE.0 | OBJECT_INHERIT_ACE.0;
    let mut saw_system = false;
    let mut saw_user = false;

    for idx in 0..acl_size.AceCount {
        let mut ace_ptr: *mut c_void = std::ptr::null_mut();
        if unsafe { GetAce(existing_dacl.cast_const(), idx, &mut ace_ptr) }.is_err()
            || ace_ptr.is_null()
        {
            return false;
        }
        let ace = ace_ptr.cast::<ACCESS_ALLOWED_ACE>();
        let header = unsafe { (*ace).Header };
        if header.AceType != ACCESS_ALLOWED_ACE_TYPE
            || usize::from(header.AceSize) < std::mem::size_of::<ACCESS_ALLOWED_ACE>()
            || u32::from(header.AceFlags) != expected_flags
        {
            return false;
        }
        let mask = unsafe { (*ace).Mask };
        if mask != FILE_ALL_ACCESS_MASK && mask != GENERIC_ALL_MASK {
            return false;
        }
        let ace_sid = PSID(unsafe { (&raw mut (*ace).SidStart).cast::<c_void>() });
        let is_system = unsafe { EqualSid(ace_sid, system_sid) }.is_ok();
        let is_user = unsafe { EqualSid(ace_sid, user_sid) }.is_ok();
        if !is_system && !is_user {
            return false;
        }
        saw_system |= is_system;
        saw_user |= is_user;
    }

    saw_system && saw_user
}

#[cfg(all(test, windows))]
fn has_expected_private_dir_dacl(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt as _;

    let Ok(token_buf) = current_process_token_user_buf() else {
        return false;
    };
    let token_user = token_buf.as_token_user();
    let wide_path: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    has_expected_private_dir_dacl_for_sid(&wide_path, token_user.User.Sid)
}

#[cfg(windows)]
fn apply_windows_private_dir_dacl(path: &Path) -> WinResult<()> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt as _;
    use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::{
        ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
    };
    use windows::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    };
    use windows::core::PCWSTR;

    struct LocalAllocGuard(HLOCAL);
    impl Drop for LocalAllocGuard {
        fn drop(&mut self) {
            if !self.0.0.is_null() {
                unsafe {
                    let _ = LocalFree(Some(self.0));
                }
            }
        }
    }

    let token_buf = current_process_token_user_buf()?;
    let token_user = token_buf.as_token_user();
    let wide_path: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    if has_expected_private_dir_dacl_for_sid(&wide_path, token_user.User.Sid) {
        return Ok(());
    }

    let mut sid_pwstr = windows::core::PWSTR::null();
    unsafe { ConvertSidToStringSidW(token_user.User.Sid, &mut sid_pwstr) }.map_err(|e| {
        WinError::Io(std::io::Error::other(format!(
            "ConvertSidToStringSidW: {e}"
        )))
    })?;
    let _sid_guard = LocalAllocGuard(HLOCAL(sid_pwstr.0.cast::<c_void>()));
    let sid_str = unsafe { sid_pwstr.to_string() }.map_err(|e| {
        WinError::Io(std::io::Error::other(format!(
            "ConvertSidToStringSidW UTF-16 decode failed: {e}"
        )))
    })?;

    let sddl = format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{sid_str})");
    let wide_sddl: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(wide_sddl.as_ptr()),
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
    }
    .map_err(|e| {
        WinError::Io(std::io::Error::other(format!(
            "ConvertStringSecurityDescriptorToSecurityDescriptorW: {e}"
        )))
    })?;
    let _sd_guard = LocalAllocGuard(HLOCAL(sd.0));

    let mut dacl_present = windows::core::BOOL(0);
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut dacl_defaulted = windows::core::BOOL(0);
    unsafe { GetSecurityDescriptorDacl(sd, &mut dacl_present, &mut dacl, &mut dacl_defaulted) }
        .map_err(|e| {
            WinError::Io(std::io::Error::other(format!(
                "GetSecurityDescriptorDacl: {e}"
            )))
        })?;
    if !dacl_present.as_bool() || dacl.is_null() {
        return Err(WinError::Io(std::io::Error::other(
            "Security descriptor contained no DACL",
        )));
    }

    let status = unsafe {
        SetNamedSecurityInfoW(
            PCWSTR(wide_path.as_ptr()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(dacl.cast_const()),
            None,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(WinError::Io(std::io::Error::other(format!(
            "SetNamedSecurityInfoW failed with code {}",
            status.0
        ))));
    }
    Ok(())
}

/// Encrypts `plain_json` with DPAPI (current Windows user +
/// [`SESSION_ENTROPY`]) and writes the blob to `<data_dir>/session.dpapi`,
/// creating `data_dir` when missing.
///
/// Acquires an exclusive advisory OS lock on `<data_dir>/session.dpapi.lock`
/// across concurrent parent / subprocess processes before staging `.part` and
/// renaming into place.
pub fn save_encrypted_session(data_dir: &Path, plain_json: &[u8]) -> WinResult<()> {
    let _lock = lock_session_file(data_dir, true)?;
    save_encrypted_blob(data_dir, SESSION_FILE_NAME, SESSION_ENTROPY, plain_json)
}

/// Reads and decrypts `<data_dir>/session.dpapi`.
///
/// Returns `Ok(None)` when no session was saved yet; a present but
/// undecryptable blob (corrupt file, different user, changed entropy) is a
/// hard [`WinError::Ipc`], not a silent "logged out".
pub fn load_encrypted_session(data_dir: &Path) -> WinResult<Option<Vec<u8>>> {
    let Some(_lock) = lock_session_file(data_dir, false)? else {
        return Ok(None);
    };
    load_encrypted_blob(data_dir, SESSION_FILE_NAME, SESSION_ENTROPY)
}

/// Removes `<data_dir>/session.dpapi` (logout / token revocation).
///
/// Idempotent: deleting when nothing is stored is success, so callers can
/// clean up unconditionally.
pub fn delete_encrypted_session(data_dir: &Path) -> WinResult<()> {
    let Some(_lock) = lock_session_file(data_dir, false)? else {
        return Ok(());
    };
    delete_encrypted_blob(data_dir, SESSION_FILE_NAME)
}

/// Atomically inspects `<data_dir>/session.dpapi` under `<data_dir>/session.dpapi.lock`
/// and deletes it only if `should_delete(plaintext)` returns `true`.
///
/// Returns `Ok(true)` if a matching session blob was removed, or `Ok(false)`
/// when the blob was absent or preserved because the predicate returned `false`.
pub fn delete_encrypted_session_if<F>(data_dir: &Path, should_delete: F) -> WinResult<bool>
where
    F: FnOnce(&[u8]) -> bool,
{
    let Some(_lock) = lock_session_file(data_dir, false)? else {
        return Ok(false);
    };
    let Some(plaintext) = load_encrypted_blob(data_dir, SESSION_FILE_NAME, SESSION_ENTROPY)? else {
        return Ok(false);
    };
    if should_delete(&plaintext) {
        delete_encrypted_blob(data_dir, SESSION_FILE_NAME)?;
        return Ok(true);
    }
    Ok(false)
}

/// Unique per-write staging path beside `path` for atomic replacement.
fn part_path(path: &Path) -> PathBuf {
    static PART_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = PART_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".{}.{}.part", std::process::id(), seq));
    PathBuf::from(name)
}

/// Writes `cipher` to `part` (restricting mode to `0o600` on Unix) and
/// flushes it to disk; the file is closed on return, so the caller may rename it.
fn write_part_file(part: &Path, cipher: &[u8]) -> WinResult<()> {
    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        let f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(part)?;
        std::fs::set_permissions(part, std::fs::Permissions::from_mode(0o600))?;
        f
    };
    #[cfg(not(unix))]
    let mut file = std::fs::File::create(part)?;
    file.write_all(cipher)?;
    file.sync_all()?;
    Ok(())
}

/// Renames `from` onto `to`, retrying once after a short pause on
/// `PermissionDenied` to tolerate transient AV locks on Windows.
fn rename_with_av_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            std::thread::sleep(std::time::Duration::from_millis(50));
            std::fs::rename(from, to)
        }
        result => result,
    }
}

#[cfg(windows)]
fn protect_bytes_with_entropy(plain: &[u8], entropy: &[u8]) -> WinResult<Vec<u8>> {
    let mut out = ffi::CryptoBlob {
        cb_data: 0,
        pb_data: std::ptr::null_mut(),
    };
    let plain_blob = ffi::CryptoBlob::try_from_slice(plain)?;
    let entropy_blob = ffi::CryptoBlob::try_from_slice(entropy)?;
    let entropy_ptr = if entropy.is_empty() {
        std::ptr::null()
    } else {
        &entropy_blob as *const ffi::CryptoBlob
    };

    // SAFETY: both input blobs point at slices that outlive the call, `out`
    // is a valid writable blob, and reserved/prompt are NULL with UI
    // forbidden, so nothing can re-enter onto our memory.
    let ok = unsafe {
        ffi::CryptProtectData(
            &plain_blob,
            std::ptr::null(),
            entropy_ptr,
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
    };
    if ok == 0 {
        let code = unsafe { ffi::GetLastError() };
        return Err(WinError::Ipc(format!(
            "CryptProtectData failed (GetLastError=0x{code:08X})"
        )));
    }
    debug_assert!(!out.pb_data.is_null());
    // SAFETY: on success DPAPI filled `out` with a LocalAlloc'd blob whose
    // lifetime is ours until `LocalMem` frees it.
    let mem = unsafe { ffi::LocalMem::take(out.pb_data, out.cb_data) };
    Ok(mem.to_vec())
}

#[cfg(not(windows))]
fn protect_bytes_with_entropy(plain: &[u8], entropy: &[u8]) -> WinResult<Vec<u8>> {
    sealed_fallback::seal_v2(plain, entropy, &master_key::load_or_create()?)
}

/// Encrypts `plain` with DPAPI, bound to the current Windows user and
/// [`SESSION_ENTROPY`]. The result is an opaque blob that only
/// [`unprotect_bytes`] (same user, same entropy) can read back.
pub fn protect_bytes(plain: &[u8]) -> WinResult<Vec<u8>> {
    protect_bytes_with_entropy(plain, SESSION_ENTROPY)
}

#[cfg(windows)]
fn unprotect_bytes_with_entropy(cipher: &[u8], entropy: &[u8]) -> WinResult<Vec<u8>> {
    let mut out = ffi::CryptoBlob {
        cb_data: 0,
        pb_data: std::ptr::null_mut(),
    };
    let cipher_blob = ffi::CryptoBlob::try_from_slice(cipher)?;
    let entropy_blob = ffi::CryptoBlob::try_from_slice(entropy)?;
    let entropy_ptr = if entropy.is_empty() {
        std::ptr::null()
    } else {
        &entropy_blob as *const ffi::CryptoBlob
    };

    // SAFETY: as in `protect_bytes_with_entropy`; the optional description
    // out-pointer is NULL, so DPAPI allocates nothing else we would have to free.
    let ok = unsafe {
        ffi::CryptUnprotectData(
            &cipher_blob,
            std::ptr::null_mut(),
            entropy_ptr,
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
    };
    if ok == 0 {
        let code = unsafe { ffi::GetLastError() };
        return Err(WinError::Ipc(format!(
            "CryptUnprotectData failed (GetLastError=0x{code:08X}); \
             blob may be corrupt, from another Windows user, or use different entropy"
        )));
    }
    debug_assert!(!out.pb_data.is_null());
    // SAFETY: on success DPAPI filled `out` with a LocalAlloc'd blob whose
    // lifetime is ours until `LocalMem` frees it.
    let mem = unsafe { ffi::LocalMem::take(out.pb_data, out.cb_data) };
    Ok(mem.to_vec())
}

#[cfg(not(windows))]
fn unprotect_bytes_with_entropy(cipher: &[u8], entropy: &[u8]) -> WinResult<Vec<u8>> {
    if !cipher.starts_with(sealed_fallback::V2_MAGIC) {
        return sealed_fallback::unseal(cipher, entropy);
    }
    let keyring = master_key::load_keyring()?;
    if let Some(key) = keyring {
        if let Ok(plain) = sealed_fallback::unseal_v2(cipher, entropy, &key) {
            return Ok(plain);
        }
    }
    if let Some(key) = master_key::load_file(&master_key::path()?)? {
        return sealed_fallback::unseal_v2(cipher, entropy, &key);
    }
    Err(WinError::Ipc(
        "no available master key could unseal the secret blob".into(),
    ))
}

#[cfg(not(windows))]
mod master_key {
    use std::fs::{self, File};
    use std::io::Read as _;
    use std::path::{Path, PathBuf};
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    use std::process::{Command, Stdio};

    use super::{WinError, WinResult, part_path, write_part_file};

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    const SERVICE: &str = "com.yebisu.ultrafastyt";
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    const ACCOUNT: &str = "master-key";
    pub(super) type Key = [u8; 32];

    pub(super) fn random<const N: usize>() -> WinResult<[u8; N]> {
        let mut bytes = [0; N];
        File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    pub(super) fn path() -> WinResult<PathBuf> {
        dirs::data_dir()
            .map(|dir| dir.join("rytm/master.key"))
            .ok_or_else(|| {
                WinError::Ipc("user data directory is unavailable for the master key".into())
            })
    }

    fn decode(hex: &[u8]) -> WinResult<Key> {
        let invalid = || WinError::Ipc("invalid master key encoding".into());
        let hex = std::str::from_utf8(hex).map_err(|_| invalid())?.trim();
        let mut key = [0; 32];
        if hex.len() != 2 * key.len() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid());
        }
        for (byte, pair) in key.iter_mut().zip(hex.as_bytes().chunks_exact(2)) {
            let pair = std::str::from_utf8(pair).map_err(|_| invalid())?;
            *byte = u8::from_str_radix(pair, 16).map_err(|_| invalid())?;
        }
        Ok(key)
    }

    pub(super) fn load_keyring() -> WinResult<Option<Key>> {
        #[cfg(target_os = "macos")]
        let output = Command::new("/usr/bin/security")
            .args(["find-generic-password", "-s", SERVICE, "-a", ACCOUNT, "-w"])
            .stdin(Stdio::null())
            .output();
        #[cfg(target_os = "linux")]
        let output = Command::new("secret-tool")
            .args(["lookup", "service", SERVICE, "account", ACCOUNT])
            .stdin(Stdio::null())
            .output();
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if let Ok(output) = output {
            if output.status.success() {
                return decode(&output.stdout).map(Some);
            }
        }
        Ok(None)
    }

    fn store_keyring(hex: &str) -> bool {
        #[cfg(target_os = "macos")]
        {
            use std::io::Write as _;
            if hex.len() != 64 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
                return false;
            }
            let Ok(mut child) = Command::new("/usr/bin/security")
                .arg("-i")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            else {
                return false;
            };
            let written = child.stdin.take().is_some_and(|mut input| {
                writeln!(
                    input,
                    "add-generic-password -U -s {SERVICE} -a {ACCOUNT} -w {hex}"
                )
                .is_ok()
            });
            return child.wait().is_ok_and(|status| status.success()) && written;
        }

        #[cfg(target_os = "linux")]
        {
            use std::io::Write as _;
            let Ok(mut child) = Command::new("secret-tool")
                .args([
                    "store",
                    "--label=UltraFastYT",
                    "service",
                    SERVICE,
                    "account",
                    ACCOUNT,
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            else {
                return false;
            };
            let written = child
                .stdin
                .take()
                .is_some_and(|mut input| input.write_all(hex.as_bytes()).is_ok());
            return child.wait().is_ok_and(|status| status.success()) && written;
        }

        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = hex;
            false
        }
    }

    pub(super) fn load_file(path: &Path) -> WinResult<Option<Key>> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            if file.metadata()?.permissions().mode() & 0o777 != 0o600 {
                return Err(WinError::Ipc("master key file must have mode 0600".into()));
            }
        }
        let mut hex = Vec::new();
        file.take(66).read_to_end(&mut hex)?;
        if hex.len() == 66 {
            return Err(WinError::Ipc("invalid master key file length".into()));
        }
        decode(&hex).map(Some)
    }

    pub(super) fn load_or_create() -> WinResult<Key> {
        if let Some(key) = load_keyring()? {
            return Ok(key);
        }
        let path = path()?;
        if let Some(key) = load_file(&path)? {
            return Ok(key);
        }
        let dir = path.parent().expect("master key path has a parent");
        let mut dir_builder = fs::DirBuilder::new();
        let mut lock_options = fs::OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
            dir_builder.mode(0o700).recursive(true).create(dir)?;
            if fs::metadata(dir)?.permissions().mode() & 0o777 != 0o700 {
                fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
            }
            lock_options.mode(0o600);
        }
        #[cfg(not(unix))]
        dir_builder.recursive(true).create(dir)?;

        // Serialize first use so two launches cannot replace each other's key.
        let lock = lock_options
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("master.key.lock"))?;
        lock.lock()?;
        if let Some(key) = load_keyring()? {
            return Ok(key);
        }
        if let Some(key) = load_file(&path)? {
            return Ok(key);
        }
        let key: Key = random()?;
        let hex: String = key.iter().map(|byte| format!("{byte:02x}")).collect();
        if !store_keyring(&hex) {
            let part = part_path(&path);
            if let Err(err) = write_part_file(&part, hex.as_bytes())
                .and_then(|()| fs::rename(&part, &path).map_err(Into::into))
            {
                let _ = fs::remove_file(part);
                return Err(err);
            }
        }
        Ok(key)
    }
}

#[cfg(any(not(windows), test))]
mod sealed_fallback {
    #[cfg(test)]
    use std::sync::atomic::{AtomicU64, Ordering};
    #[cfg(test)]
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::error::{WinError, WinResult};

    const MAGIC: &[u8; 8] = b"RYTMSEC1";
    #[cfg(any(not(windows), test))]
    pub(super) const V2_MAGIC: &[u8; 8] = b"RYTMFB02";
    const NONCE_LEN: usize = 16;
    const TAG_LEN: usize = 32;
    type Keys = ([u8; 32], [u8; 32]);
    const SHA256_K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    const SHA256_H0: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    #[cfg(test)]
    static NONCE_SEQ: AtomicU64 = AtomicU64::new(0);

    #[cfg(test)]
    pub(super) fn seal(plain: &[u8], entropy: &[u8]) -> WinResult<Vec<u8>> {
        Ok(seal_envelope(
            MAGIC,
            plain,
            derive_keys(entropy),
            random_nonce(),
        ))
    }

    #[cfg(not(windows))]
    pub(super) fn seal_v2(plain: &[u8], entropy: &[u8], master: &[u8; 32]) -> WinResult<Vec<u8>> {
        Ok(seal_envelope(
            V2_MAGIC,
            plain,
            derive_v2_keys(master, entropy),
            super::master_key::random()?,
        ))
    }

    fn seal_envelope(
        magic: &[u8; 8],
        plain: &[u8],
        (enc_key, mac_key): Keys,
        nonce: [u8; NONCE_LEN],
    ) -> Vec<u8> {
        let header_len = magic.len() + NONCE_LEN;

        let mut out = Vec::with_capacity(header_len + plain.len() + TAG_LEN);
        out.extend_from_slice(magic);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(plain);
        apply_keystream(&enc_key, &nonce, &mut out[header_len..]);

        let tag = hmac_sha256(&mac_key, &out);
        out.extend_from_slice(&tag);
        out
    }

    pub(super) fn unseal(blob: &[u8], entropy: &[u8]) -> WinResult<Vec<u8>> {
        unseal_envelope(MAGIC, blob, derive_keys(entropy))
    }

    #[cfg(any(not(windows), test))]
    pub(super) fn unseal_v2(blob: &[u8], entropy: &[u8], master: &[u8; 32]) -> WinResult<Vec<u8>> {
        unseal_envelope(V2_MAGIC, blob, derive_v2_keys(master, entropy))
    }

    fn unseal_envelope(
        magic: &[u8; 8],
        blob: &[u8],
        (enc_key, mac_key): Keys,
    ) -> WinResult<Vec<u8>> {
        let header_len = magic.len() + NONCE_LEN;
        if blob.len() < header_len + TAG_LEN || !blob.starts_with(magic) {
            return Err(WinError::Ipc(
                "unsealing non-Windows secret blob failed: invalid or truncated blob".into(),
            ));
        }
        let (body, tag) = blob.split_at(blob.len() - TAG_LEN);
        let expected_tag = hmac_sha256(&mac_key, body);
        if !ct_eq(tag, &expected_tag) {
            return Err(WinError::Ipc(
                "unsealing non-Windows secret blob failed: blob may be corrupt, from another user/host, or use different entropy".into(),
            ));
        }

        let mut nonce = [0u8; NONCE_LEN];
        nonce.copy_from_slice(&body[magic.len()..header_len]);
        let mut plain = body[header_len..].to_vec();
        apply_keystream(&enc_key, &nonce, &mut plain);
        Ok(plain)
    }

    #[cfg(any(not(windows), test))]
    fn derive_v2_keys(master: &[u8; 32], entropy: &[u8]) -> Keys {
        let context_key = hmac_sha256(master, entropy);
        (
            hmac_sha256(&context_key, b"enc-v2"),
            hmac_sha256(&context_key, b"mac-v2"),
        )
    }

    #[test]
    fn v2_envelope_round_trips_and_rejects_tampering() {
        let plain = b"secret payload";
        let key = [0x42; 32];
        let entropy = b"test namespace";
        let mut cipher = seal_envelope(
            V2_MAGIC,
            plain,
            derive_v2_keys(&key, entropy),
            [0x77; NONCE_LEN],
        );
        assert_eq!(unseal_v2(&cipher, entropy, &key).unwrap(), plain);
        assert!(unseal_v2(&cipher, entropy, &[0x24; 32]).is_err());
        assert!(unseal_v2(&cipher, b"another namespace", &key).is_err());
        cipher[V2_MAGIC.len() + NONCE_LEN] ^= 1;
        assert!(unseal_v2(&cipher, entropy, &key).is_err());
    }

    fn derive_keys(entropy: &[u8]) -> Keys {
        let mut context = Vec::new();
        context.extend_from_slice(b"rytm-unix-seal-v1\0");
        for var in ["USER", "LOGNAME", "USERNAME"] {
            if let Ok(val) = std::env::var(var) {
                if !val.is_empty() {
                    context.extend_from_slice(var.as_bytes());
                    context.push(b'=');
                    context.extend_from_slice(val.as_bytes());
                    context.push(0);
                }
            }
        }
        if let Some(home) = dirs::home_dir() {
            context.extend_from_slice(home.to_string_lossy().as_bytes());
            context.push(0);
        }
        if let Ok(machine_id) = std::fs::read("/etc/machine-id") {
            let slice = &machine_id[..machine_id.len().min(64)];
            context.extend_from_slice(slice);
            context.push(0);
        }
        context.extend_from_slice(&(entropy.len() as u64).to_le_bytes());
        context.extend_from_slice(entropy);

        let master = sha256(&context);
        let enc_key = hmac_sha256(&master, b"enc-v1");
        let mac_key = hmac_sha256(&master, b"mac-v1");
        (enc_key, mac_key)
    }

    #[cfg(test)]
    fn random_nonce() -> [u8; NONCE_LEN] {
        #[cfg(unix)]
        {
            use std::io::Read as _;
            if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
                let mut buf = [0u8; NONCE_LEN];
                if f.read_exact(&mut buf).is_ok() {
                    return buf;
                }
            }
        }
        let seq = NONCE_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let pid = std::process::id();
        let stack_addr = (&seq as *const u64) as usize as u64;
        let mut seed = Vec::with_capacity(40);
        seed.extend_from_slice(&nanos.to_le_bytes());
        seed.extend_from_slice(&pid.to_le_bytes());
        seed.extend_from_slice(&seq.to_le_bytes());
        seed.extend_from_slice(&stack_addr.to_le_bytes());
        let digest = sha256(&seed);
        let mut nonce = [0u8; NONCE_LEN];
        nonce.copy_from_slice(&digest[..NONCE_LEN]);
        nonce
    }

    fn apply_keystream(enc_key: &[u8; 32], nonce: &[u8; NONCE_LEN], buf: &mut [u8]) {
        let mut counter: u32 = 0;
        let mut input = [0u8; 32 + NONCE_LEN + 4];
        input[..32].copy_from_slice(enc_key);
        input[32..32 + NONCE_LEN].copy_from_slice(nonce);
        for chunk in buf.chunks_mut(32) {
            input[32 + NONCE_LEN..].copy_from_slice(&counter.to_le_bytes());
            let block = sha256(&input);
            for (b, k) in chunk.iter_mut().zip(block.iter()) {
                *b ^= *k;
            }
            counter = counter.wrapping_add(1);
        }
    }

    fn ct_eq(a: &[u8], b: &[u8]) -> bool {
        if a.len() != b.len() {
            return false;
        }
        let mut diff = 0u8;
        for (&x, &y) in a.iter().zip(b.iter()) {
            diff |= x ^ y;
        }
        diff == 0
    }

    fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
        let mut key_block = [0u8; 64];
        if key.len() > 64 {
            let hashed = sha256(key);
            key_block[..32].copy_from_slice(&hashed);
        } else {
            key_block[..key.len()].copy_from_slice(key);
        }

        let mut ipad = [0x36u8; 64];
        let mut opad = [0x5cu8; 64];
        for i in 0..64 {
            ipad[i] ^= key_block[i];
            opad[i] ^= key_block[i];
        }

        let mut inner = Vec::with_capacity(64 + data.len());
        inner.extend_from_slice(&ipad);
        inner.extend_from_slice(data);
        let inner_digest = sha256(&inner);

        let mut outer = [0u8; 64 + 32];
        outer[..64].copy_from_slice(&opad);
        outer[64..].copy_from_slice(&inner_digest);
        sha256(&outer)
    }

    fn sha256(data: &[u8]) -> [u8; 32] {
        let mut h = SHA256_H0;
        let bit_len = (data.len() as u64).wrapping_mul(8);

        let rem = data.len() % 64;
        let pad_len = if rem < 56 { 56 - rem } else { 120 - rem };
        let mut padded = Vec::with_capacity(data.len() + pad_len + 8);
        padded.extend_from_slice(data);
        padded.push(0x80);
        padded.resize(padded.len() + pad_len - 1, 0);
        padded.extend_from_slice(&bit_len.to_be_bytes());

        for block in padded.chunks_exact(64) {
            let mut w = [0u32; 64];
            for i in 0..16 {
                let off = i * 4;
                w[i] = u32::from_be_bytes([
                    block[off],
                    block[off + 1],
                    block[off + 2],
                    block[off + 3],
                ]);
            }
            for i in 16..64 {
                let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
                let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
                w[i] = w[i - 16]
                    .wrapping_add(s0)
                    .wrapping_add(w[i - 7])
                    .wrapping_add(s1);
            }

            let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
            for i in 0..64 {
                let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
                let ch = (e & f) ^ ((!e) & g);
                let temp1 = hh
                    .wrapping_add(s1)
                    .wrapping_add(ch)
                    .wrapping_add(SHA256_K[i])
                    .wrapping_add(w[i]);
                let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
                let maj = (a & b) ^ (a & c) ^ (b & c);
                let temp2 = s0.wrapping_add(maj);

                hh = g;
                g = f;
                f = e;
                e = d.wrapping_add(temp1);
                d = c;
                c = b;
                b = a;
                a = temp1.wrapping_add(temp2);
            }
            for (acc, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
                *acc = acc.wrapping_add(delta);
            }
        }

        let mut out = [0u8; 32];
        for (i, word) in h.iter().enumerate() {
            out[i * 4..(i + 1) * 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

/// Decrypts a blob produced by [`protect_bytes`] on the same Windows user
/// with the same entropy. Any mismatch (corrupt blob, foreign blob,
/// different user) is a clean [`WinError::Ipc`], never a panic or a prompt.
pub fn unprotect_bytes(cipher: &[u8]) -> WinResult<Vec<u8>> {
    unprotect_bytes_with_entropy(cipher, SESSION_ENTROPY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_file_path_is_namespaced() {
        let dir = PathBuf::from("base").join("sub");
        let path = session_file_path(&dir);
        assert_eq!(
            path,
            PathBuf::from("base").join("sub").join("session.dpapi")
        );
        assert_eq!(path.file_name(), Some("session.dpapi".as_ref()));
    }

    #[test]
    #[cfg(windows)]
    fn dpapi_round_trip_and_ciphertext_differs() {
        let plain = b"{\"access_token\":\"ya29.tok\",\"refresh_token\":\"1//ref\"}".to_vec();

        let cipher = protect_bytes(&plain).expect("CryptProtectData must succeed");
        assert!(!cipher.is_empty());
        assert_ne!(
            cipher, plain,
            "stored bytes must be ciphertext, not plaintext"
        );

        // DPAPI randomizes each blob, so two calls never agree byte-wise.
        let again = protect_bytes(&plain).expect("second protect");
        assert_ne!(cipher, again, "DPAPI output must be non-deterministic");

        let back = unprotect_bytes(&cipher).expect("CryptUnprotectData must succeed");
        assert_eq!(back, plain);
    }

    #[test]
    #[cfg(windows)]
    fn corrupt_blob_fails_cleanly() {
        let plain = b"corruption-probe".to_vec();
        let cipher = protect_bytes(&plain).expect("protect");

        // Flip a run of bytes in the middle of the blob.
        let mut flipped = cipher.clone();
        let mid = flipped.len() / 2;
        let run = 8.min(flipped.len() - mid);
        for byte in &mut flipped[mid..mid + run] {
            *byte = !*byte;
        }
        let err = unprotect_bytes(&flipped).expect_err("a bit-flipped blob must not decrypt");
        assert!(err.to_string().contains("CryptUnprotectData"));

        // A blob of zeros is not a DPAPI structure at all.
        let err = unprotect_bytes(&[0u8; 64]).expect_err("zeros must not decrypt");
        assert!(err.to_string().contains("CryptUnprotectData"));

        // And neither is an empty buffer.
        assert!(unprotect_bytes(&[]).is_err());
    }

    #[test]
    #[cfg(windows)]
    fn session_file_round_trip_save_load_delete() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-win-dpapi-test-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir); // clear leftovers from an earlier run

        // Nothing saved yet → clean `None`, and the dir need not exist.
        assert!(load_encrypted_session(&dir).expect("load").is_none());

        let first = b"{\"access_token\":\"tok-1\"}".to_vec();
        save_encrypted_session(&dir, &first).expect("save");
        assert!(dir.is_dir(), "save must create the data dir");

        let path = session_file_path(&dir);
        let on_disk = std::fs::read(&path).expect("session file exists");
        assert_ne!(on_disk, first, "file must hold ciphertext, not plaintext");
        assert!(
            !on_disk.starts_with(&first),
            "no plaintext may leak at the front"
        );
        assert!(
            !part_path(&path).exists(),
            ".part file must be renamed away"
        );

        let back = load_encrypted_session(&dir)
            .expect("load")
            .expect("session present");
        assert_eq!(back, first);

        // A second save replaces the blob in place (rename over existing).
        let second = b"{\"access_token\":\"tok-2\",\"refresh\":\"r\"}".to_vec();
        save_encrypted_session(&dir, &second).expect("save again");
        assert_eq!(
            load_encrypted_session(&dir)
                .expect("load")
                .expect("present"),
            second
        );

        // Delete is idempotent and leaves nothing behind.
        delete_encrypted_session(&dir).expect("delete");
        assert!(!path.exists());
        assert!(load_encrypted_session(&dir).expect("load").is_none());
        delete_encrypted_session(&dir).expect("delete twice is fine");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(not(windows))]
    fn non_windows_round_trip_and_entropy_isolation() {
        let plain = b"{\"access_token\":\"ya29.tok\",\"refresh_token\":\"1//ref\"}".to_vec();

        let cipher = protect_bytes(&plain).expect("non-Windows protect must succeed");
        assert!(cipher.starts_with(b"RYTMFB02"));
        assert_ne!(cipher, plain, "stored bytes must be sealed, not plaintext");
        assert!(
            !cipher.windows(b"ya29.tok".len()).any(|w| w == b"ya29.tok"),
            "plaintext secret must not appear verbatim in sealed blob"
        );

        let again = protect_bytes(&plain).expect("second protect");
        assert_ne!(cipher, again, "sealed output must use a fresh nonce");

        let back = unprotect_bytes(&cipher).expect("non-Windows unprotect must succeed");
        assert_eq!(back, plain);

        let mut tampered = cipher.clone();
        let mid = tampered.len() / 2;
        tampered[mid] ^= 0xFF;
        assert!(unprotect_bytes(&tampered).is_err());
        assert!(unprotect_bytes(&[]).is_err());
    }

    #[test]
    #[cfg(not(windows))]
    fn non_windows_session_and_blob_files_use_strict_permissions() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-win-unix-blob-test-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        assert!(load_encrypted_session(&dir).expect("load").is_none());

        let first = br#"{"access_token":"tok-unix-1"}"#;
        save_encrypted_session(&dir, first).expect("save session");
        let path = session_file_path(&dir);
        let on_disk = std::fs::read(&path).expect("session file exists");
        assert_ne!(on_disk, first);
        assert!(
            !on_disk
                .windows(b"tok-unix-1".len())
                .any(|w| w == b"tok-unix-1")
        );
        assert!(!part_path(&path).exists());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path)
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(
                mode, 0o600,
                "secret session file must be owner read/write only"
            );
        }

        assert_eq!(
            load_encrypted_session(&dir)
                .expect("load")
                .expect("present"),
            first
        );

        let custom_file = "ai-secrets.dpapi";
        let payload = br#"{"api_keys":{"openai_api":"sk-unix-test"}}"#;
        save_encrypted_blob(&dir, custom_file, b"ent-a", payload).expect("save custom blob");
        assert_eq!(
            load_encrypted_blob(&dir, custom_file, b"ent-a")
                .expect("load custom blob")
                .expect("present"),
            payload
        );
        assert!(
            load_encrypted_blob(&dir, custom_file, b"ent-b").is_err(),
            "wrong entropy must fail cleanly"
        );

        delete_encrypted_blob(&dir, custom_file).expect("delete custom");
        delete_encrypted_session(&dir).expect("delete session");
        assert!(
            load_encrypted_session(&dir)
                .expect("load after delete")
                .is_none()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sealed_fallback_round_trip_tamper_and_entropy_isolation() {
        let plain = br#"{"api_keys":{"openai_api":"sk-fallback-secret"}}"#;
        let c1 = sealed_fallback::seal(plain, b"ent-1").expect("seal");
        let c2 = sealed_fallback::seal(plain, b"ent-1").expect("seal again");
        assert_ne!(c1, c2);
        assert!(
            !c1.windows(b"sk-fallback-secret".len())
                .any(|w| w == b"sk-fallback-secret")
        );
        assert_eq!(
            sealed_fallback::unseal(&c1, b"ent-1").expect("unseal"),
            plain
        );
        #[cfg(not(windows))]
        assert_eq!(
            unprotect_bytes_with_entropy(&c1, b"ent-1").expect("read legacy blob"),
            plain
        );
        assert!(sealed_fallback::unseal(&c1, b"ent-2").is_err());

        let mut flipped = c1.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 0x01;
        assert!(sealed_fallback::unseal(&flipped, b"ent-1").is_err());
        assert!(sealed_fallback::unseal(b"too-short", b"ent-1").is_err());
    }

    #[test]
    fn generic_blob_rejects_path_traversal() {
        let dir = Path::new("unused-dir");
        for bad in [
            "",
            ".",
            "..",
            "../secret.dpapi",
            "..\\secret.dpapi",
            "sub/secret.dpapi",
            "sub\\secret.dpapi",
            "a..b.dpapi",
            "/abs.dpapi",
            "\\abs.dpapi",
            "foo\0bar",
        ] {
            assert!(
                save_encrypted_blob(dir, bad, b"ent", b"data").is_err(),
                "save must reject {bad:?}"
            );
            assert!(
                load_encrypted_blob(dir, bad, b"ent").is_err(),
                "load must reject {bad:?}"
            );
            assert!(
                delete_encrypted_blob(dir, bad).is_err(),
                "delete must reject {bad:?}"
            );
        }

        #[cfg(windows)]
        {
            assert!(save_encrypted_blob(dir, "C:secret.dpapi", b"ent", b"data").is_err());
            assert!(load_encrypted_blob(dir, "C:secret.dpapi", b"ent").is_err());
            assert!(delete_encrypted_blob(dir, "C:secret.dpapi").is_err());
        }
    }

    #[test]
    #[cfg(windows)]
    fn generic_blob_round_trip_and_entropy_isolation() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-win-dpapi-blob-test-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        let file_name = "ai-secrets.dpapi";
        let entropy = b"rytm-ai-secrets-v1";
        let payload = br#"{"api_keys":{"openai_api":"sk-test"}}"#;

        assert!(
            load_encrypted_blob(&dir, file_name, entropy)
                .expect("missing blob")
                .is_none()
        );

        save_encrypted_blob(&dir, file_name, entropy, payload).expect("save blob");
        let path = dir.join(file_name);
        let raw = std::fs::read(&path).expect("blob exists");
        assert_ne!(raw, payload);
        assert!(!part_path(&path).exists());

        let loaded = load_encrypted_blob(&dir, file_name, entropy)
            .expect("load blob")
            .expect("present");
        assert_eq!(loaded, payload);

        let wrong_entropy = load_encrypted_blob(&dir, file_name, b"wrong-entropy")
            .expect_err("wrong entropy must fail");
        assert!(wrong_entropy.to_string().contains("CryptUnprotectData"));

        delete_encrypted_blob(&dir, file_name).expect("delete blob");
        assert!(!path.exists());
        delete_encrypted_blob(&dir, file_name).expect("idempotent delete");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_encrypted_session_if_matches_only_expected_session() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-win-dpapi-cond-del-test-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        assert!(
            !delete_encrypted_session_if(&dir, |_| true).expect("missing dir returns false"),
            "missing directory must not error"
        );
        assert!(
            !dir.exists(),
            "conditional delete on missing directory must not create data_dir"
        );

        let expired = br#"{"access_token":"expired"}"#;
        let fresh = br#"{"access_token":"fresh"}"#;
        save_encrypted_session(&dir, fresh).expect("save fresh session");
        assert!(
            !delete_encrypted_session_if(&dir, |bytes| bytes == expired)
                .expect("non-matching predicate preserves blob")
        );
        assert_eq!(
            load_encrypted_session(&dir)
                .expect("load preserved session")
                .as_deref(),
            Some(fresh.as_slice())
        );

        save_encrypted_session(&dir, expired).expect("save expired session");
        assert!(
            delete_encrypted_session_if(&dir, |bytes| bytes == expired)
                .expect("matching predicate deletes blob")
        );
        assert!(
            load_encrypted_session(&dir)
                .expect("load deleted session")
                .is_none()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_file_lock_serializes_concurrent_save_and_conditional_delete() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };

        let dir = std::env::temp_dir().join(format!(
            "rytm-win-dpapi-lock-test-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        let expired = br#"{"access_token":"expired"}"#.to_vec();
        let fresh = br#"{"access_token":"fresh"}"#.to_vec();
        save_encrypted_session(&dir, &expired).expect("seed expired session");

        let lock_file = lock_session_file(&dir, false)
            .expect("acquire session lock")
            .expect("dir exists");
        let finished = Arc::new(AtomicBool::new(false));
        let finished_bg = Arc::clone(&finished);
        let dir_bg = dir.clone();
        let expired_bg = expired.clone();

        let deleter = std::thread::spawn(move || {
            let deleted =
                delete_encrypted_session_if(&dir_bg, |bytes| bytes == expired_bg.as_slice())
                    .expect("conditional delete under lock");
            finished_bg.store(true, Ordering::Release);
            deleted
        });

        // While the holder owns session.dpapi.lock (simulating --auth-window saving),
        // conditional delete must block before inspecting or removing the blob.
        std::thread::sleep(std::time::Duration::from_millis(80));
        assert!(
            !finished.load(Ordering::Acquire),
            "delete_encrypted_session_if must wait on session.dpapi.lock"
        );
        save_encrypted_blob(&dir, SESSION_FILE_NAME, SESSION_ENTROPY, &fresh)
            .expect("lock holder replaces blob before unlocking");
        drop(lock_file);

        let deleted = deleter.join().expect("deleter thread joined");
        assert!(
            !deleted,
            "once unblocked, conditional delete must see fresh session and preserve it"
        );
        assert_eq!(
            load_encrypted_session(&dir)
                .expect("load session after concurrent save")
                .as_deref(),
            Some(fresh.as_slice())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_encrypted_blob_rejects_oversized_file() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-win-dpapi-oversized-test-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let oversized = vec![0xAAu8; MAX_DPAPI_BLOB_BYTES + 1];
        std::fs::write(dir.join("oversized.dpapi"), &oversized).expect("write oversized blob");

        let err = load_encrypted_blob(&dir, "oversized.dpapi", SESSION_ENTROPY)
            .expect_err("oversized blob must fail");
        match err {
            WinError::Io(io_err) => {
                assert_eq!(io_err.kind(), std::io::ErrorKind::InvalidData);
                assert!(io_err.to_string().contains("exceeds maximum size"));
            }
            other => panic!("expected WinError::Io(InvalidData), got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_encrypted_blob_rejects_oversized_payload_without_clobbering_existing() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-win-dpapi-save-oversized-test-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        let initial = br#"{"access_token":"valid-existing"}"#;
        save_encrypted_blob(&dir, "session.dpapi", SESSION_ENTROPY, initial)
            .expect("save valid initial blob");
        let existing_raw =
            std::fs::read(dir.join("session.dpapi")).expect("read initial ciphertext");

        let oversized = vec![0x55u8; MAX_DPAPI_BLOB_BYTES + 1];
        let err = save_encrypted_blob(&dir, "session.dpapi", SESSION_ENTROPY, &oversized)
            .expect_err("oversized payload must fail");
        match err {
            WinError::Io(io_err) => {
                assert_eq!(io_err.kind(), std::io::ErrorKind::InvalidData);
                assert!(io_err.to_string().contains("exceeds maximum size"));
            }
            other => panic!("expected WinError::Io(InvalidData), got {other:?}"),
        }

        assert_eq!(
            std::fs::read(dir.join("session.dpapi")).expect("existing file must remain intact"),
            existing_raw
        );
        assert_eq!(
            load_encrypted_blob(&dir, "session.dpapi", SESSION_ENTROPY)
                .expect("load preserved blob")
                .as_deref(),
            Some(initial.as_slice())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ensure_private_dir_and_sweep_stale_files_work() {
        let dir = std::env::temp_dir().join(format!(
            "rytm-win-private-dir-test-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);

        ensure_private_dir(&dir).expect("create private dir");
        assert!(dir.is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700);
        }

        std::fs::write(dir.join("stale-a.txt"), "a").expect("write stale a");
        std::fs::write(dir.join("stale-b.txt"), "b").expect("write stale b");
        std::fs::write(dir.join("keep.dat"), "k").expect("write keep");
        std::fs::create_dir_all(dir.join("nested.txt")).expect("create dir named .txt");

        let removed = sweep_stale_files(&dir, ".txt");
        assert_eq!(removed, 2);
        assert!(!dir.join("stale-a.txt").exists());
        assert!(!dir.join("stale-b.txt").exists());
        assert!(dir.join("keep.dat").exists());
        assert!(dir.join("nested.txt").is_dir());

        let live_jar = dir.join(format!("rytm-cookies-{}-1-1.txt", std::process::id()));
        let dead_jar = dir.join("rytm-cookies-999999999-1-1.txt");
        std::fs::write(&live_jar, "live").expect("write live jar");
        std::fs::write(&dead_jar, "dead").expect("write dead jar");
        assert_eq!(sweep_stale_pid_files(&dir, "rytm-cookies-", ".txt"), 1);
        assert!(live_jar.exists(), "must preserve jar owned by live PID");
        assert!(!dead_jar.exists(), "must delete jar from dead PID");

        #[cfg(windows)]
        {
            const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
            assert!(is_safe_windows_dir_attrs(
                FILE_ATTRIBUTE_DIRECTORY,
                false,
                true
            ));
            assert!(!is_safe_windows_dir_attrs(
                FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT,
                false,
                true
            ));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(windows)]
    fn private_dir_dacl_fast_path_accepts_hardened_and_rejects_unhardened_or_permissive() {
        use std::os::windows::ffi::OsStrExt as _;
        use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree};
        use windows::Win32::Security::Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1, SE_FILE_OBJECT,
            SetNamedSecurityInfoW,
        };
        use windows::Win32::Security::{
            ACL, DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl,
            PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        };
        use windows::core::PCWSTR;

        let dir = std::env::temp_dir().join(format!(
            "rytm-win-dacl-fastpath-test-{}-{}",
            std::process::id(),
            line!()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create plain unhardened dir");

        assert!(
            !has_expected_private_dir_dacl(&dir),
            "unhardened directory inheriting from temp must not pass hardened DACL check"
        );

        ensure_private_dir(&dir).expect("apply private dir DACL");
        assert!(has_expected_private_dir_dacl(&dir));

        ensure_private_dir(&dir).expect("second ensure_private_dir succeeds via fast-path");
        assert!(has_expected_private_dir_dacl(&dir));

        let permissive_sddl: Vec<u16> = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;WD)"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(permissive_sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
        }
        .expect("parse permissive SDDL");
        let mut present = windows::core::BOOL(0);
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut defaulted = windows::core::BOOL(0);
        unsafe { GetSecurityDescriptorDacl(sd, &mut present, &mut dacl, &mut defaulted) }
            .expect("extract permissive DACL");
        assert!(present.as_bool() && !dacl.is_null());
        let wide_path: Vec<u16> = dir
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let status = unsafe {
            SetNamedSecurityInfoW(
                PCWSTR(wide_path.as_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(dacl.cast_const()),
                None,
            )
        };
        unsafe {
            let _ = LocalFree(Some(HLOCAL(sd.0)));
        }
        assert_eq!(status, ERROR_SUCCESS);

        assert!(
            !has_expected_private_dir_dacl(&dir),
            "permissive Everyone ACE must be rejected"
        );

        ensure_private_dir(&dir).expect("re-harden permissive dir");
        assert!(has_expected_private_dir_dacl(&dir));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
