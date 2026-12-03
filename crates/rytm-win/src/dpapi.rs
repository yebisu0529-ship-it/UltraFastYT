//! Windows DPAPI storage for the Official YouTube Music login session.
//!
//! Login tokens and cookies are secrets: they must never rest in plaintext
//! on disk. This module wraps the session JSON in a DPAPI blob
//! (`CryptProtectData`, bound to the current Windows user) plus
//! app-specific entropy ([`SESSION_ENTROPY`]), and parks it in
//! `<data_dir>/session.dpapi` through a `.part` file + rename, so a reader
//! never observes a half-written secret.
//!
//! The bindings are declared directly against `crypt32`/`kernel32` (zero
//! Cargo.toml changes), and every DPAPI-allocated output buffer is released
//! with `LocalFree` via the RAII `LocalMem` guard, so no path can leak or
//! double-free a returned `pbData`.
//!
//! On non-Windows targets [`protect_bytes`] and [`unprotect_bytes`] — and
//! therefore every save/load that reaches them — fail cleanly with
//! [`WinError::Ipc`]; `save_encrypted_session` touches nothing on disk in
//! that case and `delete_encrypted_session` stays an idempotent no-op.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::error::{WinError, WinResult};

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
const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x01;

#[cfg(windows)]
mod ffi {
    use std::ffi::c_void;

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
        pub(super) fn from_slice(bytes: &[u8]) -> Self {
            Self {
                cb_data: u32::try_from(bytes.len())
                    .expect("session blob exceeds the u32 length DPAPI accepts"),
                pb_data: bytes.as_ptr().cast_mut(),
            }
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

/// Path of the encrypted session blob inside `data_dir`.
pub fn session_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join("session.dpapi")
}

/// Encrypts `plain_json` with DPAPI (current Windows user +
/// [`SESSION_ENTROPY`]) and writes the blob to `<data_dir>/session.dpapi`,
/// creating `data_dir` when missing.
///
/// The write is atomic enough for a login race: the ciphertext lands in a
/// `session.dpapi.part` staging file, is flushed, and is then renamed over
/// the previous blob (a failed staging write is cleaned up).
pub fn save_encrypted_session(data_dir: &Path, plain_json: &[u8]) -> WinResult<()> {
    // Failing DPAPI (e.g. off-Windows) must not create a stray directory.
    let cipher = protect_bytes(plain_json)?;

    std::fs::create_dir_all(data_dir)?;
    let path = session_file_path(data_dir);
    let part = part_path(&path);
    if let Err(e) = write_part_file(&part, &cipher) {
        let _ = std::fs::remove_file(&part); // leave no half-written secret
        return Err(e);
    }
    std::fs::rename(&part, &path)?;
    tracing::debug!(
        path = %path.display(),
        bytes = cipher.len(),
        "DPAPI session blob written"
    );
    Ok(())
}

/// Reads and decrypts `<data_dir>/session.dpapi`.
///
/// Returns `Ok(None)` when no session was saved yet; a present but
/// undecryptable blob (corrupt file, different user, changed entropy) is a
/// hard [`WinError::Ipc`], not a silent "logged out".
pub fn load_encrypted_session(data_dir: &Path) -> WinResult<Option<Vec<u8>>> {
    let path = session_file_path(data_dir);
    let cipher = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(WinError::Io(e)),
    };
    Ok(Some(unprotect_bytes(&cipher)?))
}

/// Removes `<data_dir>/session.dpapi` (logout / token revocation).
///
/// Idempotent: deleting when nothing is stored is success, so callers can
/// clean up unconditionally.
pub fn delete_encrypted_session(data_dir: &Path) -> WinResult<()> {
    let path = session_file_path(data_dir);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(WinError::Io(e)),
    }
}

/// `path` + ".part" — the staging file for the atomic rename.
fn part_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".part");
    PathBuf::from(name)
}

/// Writes `cipher` to `part` and flushes it to disk; the file is closed on
/// return, so the caller may rename it.
fn write_part_file(part: &Path, cipher: &[u8]) -> WinResult<()> {
    let mut file = std::fs::File::create(part)?;
    file.write_all(cipher)?;
    file.sync_all()?;
    Ok(())
}

/// Encrypts `plain` with DPAPI, bound to the current Windows user and
/// [`SESSION_ENTROPY`]. The result is an opaque blob that only
/// [`unprotect_bytes`] (same user, same entropy) can read back.
#[cfg(windows)]
pub fn protect_bytes(plain: &[u8]) -> WinResult<Vec<u8>> {
    let mut out = ffi::CryptoBlob {
        cb_data: 0,
        pb_data: std::ptr::null_mut(),
    };

    // SAFETY: both input blobs point at slices that outlive the call, `out`
    // is a valid writable blob, and reserved/prompt are NULL with UI
    // forbidden, so nothing can re-enter onto our memory.
    let ok = unsafe {
        ffi::CryptProtectData(
            &ffi::CryptoBlob::from_slice(plain),
            std::ptr::null(), // no blob description string
            &ffi::CryptoBlob::from_slice(SESSION_ENTROPY),
            std::ptr::null_mut(), // pvReserved
            std::ptr::null(),     // prompt struct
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

/// Non-Windows: DPAPI does not exist here; see the Windows twin.
#[cfg(not(windows))]
pub fn protect_bytes(_plain: &[u8]) -> WinResult<Vec<u8>> {
    Err(WinError::Ipc("DPAPI is only available on Windows".into()))
}

/// Decrypts a blob produced by [`protect_bytes`] on the same Windows user
/// with the same entropy. Any mismatch (corrupt blob, foreign blob,
/// different user) is a clean [`WinError::Ipc`], never a panic or a prompt.
#[cfg(windows)]
pub fn unprotect_bytes(cipher: &[u8]) -> WinResult<Vec<u8>> {
    let mut out = ffi::CryptoBlob {
        cb_data: 0,
        pb_data: std::ptr::null_mut(),
    };

    // SAFETY: as in `protect_bytes`; the optional description out-pointer is
    // NULL, so DPAPI allocates nothing else we would have to free.
    let ok = unsafe {
        ffi::CryptUnprotectData(
            &ffi::CryptoBlob::from_slice(cipher),
            std::ptr::null_mut(), // no description out
            &ffi::CryptoBlob::from_slice(SESSION_ENTROPY),
            std::ptr::null_mut(), // pvReserved
            std::ptr::null(),     // prompt struct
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

/// Non-Windows: DPAPI does not exist here; see the Windows twin.
#[cfg(not(windows))]
pub fn unprotect_bytes(_cipher: &[u8]) -> WinResult<Vec<u8>> {
    Err(WinError::Ipc("DPAPI is only available on Windows".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_file_path_is_namespaced() {
        let dir = PathBuf::from("base").join("sub");
        let path = session_file_path(&dir);
        assert_eq!(path, PathBuf::from("base").join("sub").join("session.dpapi"));
        assert_eq!(path.file_name(), Some("session.dpapi".as_ref()));
    }

    #[test]
    #[cfg(windows)]
    fn dpapi_round_trip_and_ciphertext_differs() {
        let plain = b"{\"access_token\":\"ya29.tok\",\"refresh_token\":\"1//ref\"}".to_vec();

        let cipher = protect_bytes(&plain).expect("CryptProtectData must succeed");
        assert!(!cipher.is_empty());
        assert_ne!(cipher, plain, "stored bytes must be ciphertext, not plaintext");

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
        assert!(!on_disk.starts_with(&first), "no plaintext may leak at the front");
        assert!(!part_path(&path).exists(), ".part file must be renamed away");

        let back = load_encrypted_session(&dir).expect("load").expect("session present");
        assert_eq!(back, first);

        // A second save replaces the blob in place (rename over existing).
        let second = b"{\"access_token\":\"tok-2\",\"refresh\":\"r\"}".to_vec();
        save_encrypted_session(&dir, &second).expect("save again");
        assert_eq!(
            load_encrypted_session(&dir).expect("load").expect("present"),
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
    fn dpapi_off_windows_returns_clean_error() {
        let err = protect_bytes(b"secret").expect_err("must fail off Windows");
        assert!(err.to_string().contains("DPAPI is only available on Windows"));
        assert!(unprotect_bytes(b"cipher").is_err());
        // Save must fail before touching the filesystem.
        assert!(save_encrypted_session(Path::new("unused-dir"), b"x").is_err());
    }
}
