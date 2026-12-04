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
//! blobs are sealed with a user/host/entropy-bound SHA-256 stream + HMAC-SHA256
//! envelope and written atomically with strict `0o600` owner-only permissions on
//! Unix so secrets never sit in plaintext or world-readable files on disk.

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
#[cfg(windows)]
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

const SESSION_FILE_NAME: &str = "session.dpapi";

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
    let cipher = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(WinError::Io(e)),
    };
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

/// Encrypts `plain_json` with DPAPI (current Windows user +
/// [`SESSION_ENTROPY`]) and writes the blob to `<data_dir>/session.dpapi`,
/// creating `data_dir` when missing.
///
/// The write is atomic enough for a login race: the ciphertext lands in a
/// `session.dpapi.part` staging file, is flushed, and is then renamed over
/// the previous blob (a failed staging write is cleaned up).
pub fn save_encrypted_session(data_dir: &Path, plain_json: &[u8]) -> WinResult<()> {
    save_encrypted_blob(data_dir, SESSION_FILE_NAME, SESSION_ENTROPY, plain_json)
}

/// Reads and decrypts `<data_dir>/session.dpapi`.
///
/// Returns `Ok(None)` when no session was saved yet; a present but
/// undecryptable blob (corrupt file, different user, changed entropy) is a
/// hard [`WinError::Ipc`], not a silent "logged out".
pub fn load_encrypted_session(data_dir: &Path) -> WinResult<Option<Vec<u8>>> {
    load_encrypted_blob(data_dir, SESSION_FILE_NAME, SESSION_ENTROPY)
}

/// Removes `<data_dir>/session.dpapi` (logout / token revocation).
///
/// Idempotent: deleting when nothing is stored is success, so callers can
/// clean up unconditionally.
pub fn delete_encrypted_session(data_dir: &Path) -> WinResult<()> {
    delete_encrypted_blob(data_dir, SESSION_FILE_NAME)
}

/// `path` + ".part" — the staging file for the atomic rename.
fn part_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".part");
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
    let entropy_blob = ffi::CryptoBlob::from_slice(entropy);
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
            &ffi::CryptoBlob::from_slice(plain),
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
    sealed_fallback::seal(plain, entropy)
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
    let entropy_blob = ffi::CryptoBlob::from_slice(entropy);
    let entropy_ptr = if entropy.is_empty() {
        std::ptr::null()
    } else {
        &entropy_blob as *const ffi::CryptoBlob
    };

    // SAFETY: as in `protect_bytes_with_entropy`; the optional description
    // out-pointer is NULL, so DPAPI allocates nothing else we would have to free.
    let ok = unsafe {
        ffi::CryptUnprotectData(
            &ffi::CryptoBlob::from_slice(cipher),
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
    sealed_fallback::unseal(cipher, entropy)
}

#[cfg(any(not(windows), test))]
mod sealed_fallback {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use crate::error::{WinError, WinResult};

    const MAGIC: &[u8; 8] = b"RYTMSEC1";
    const NONCE_LEN: usize = 16;
    const TAG_LEN: usize = 32;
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

    static NONCE_SEQ: AtomicU64 = AtomicU64::new(0);

    pub(super) fn seal(plain: &[u8], entropy: &[u8]) -> WinResult<Vec<u8>> {
        let (enc_key, mac_key) = derive_keys(entropy);
        let nonce = random_nonce();

        let header_len = MAGIC.len() + NONCE_LEN;
        let mut out = Vec::with_capacity(header_len + plain.len() + TAG_LEN);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(plain);
        apply_keystream(&enc_key, &nonce, &mut out[header_len..]);

        let tag = hmac_sha256(&mac_key, &out);
        out.extend_from_slice(&tag);
        Ok(out)
    }

    pub(super) fn unseal(blob: &[u8], entropy: &[u8]) -> WinResult<Vec<u8>> {
        let header_len = MAGIC.len() + NONCE_LEN;
        if blob.len() < header_len + TAG_LEN || &blob[..MAGIC.len()] != MAGIC {
            return Err(WinError::Ipc(
                "unsealing non-Windows secret blob failed: invalid or truncated blob".into(),
            ));
        }
        let (body, tag) = blob.split_at(blob.len() - TAG_LEN);
        let (enc_key, mac_key) = derive_keys(entropy);
        let expected_tag = hmac_sha256(&mac_key, body);
        if !ct_eq(tag, &expected_tag) {
            return Err(WinError::Ipc(
                "unsealing non-Windows secret blob failed: blob may be corrupt, from another user/host, or use different entropy".into(),
            ));
        }

        let mut nonce = [0u8; NONCE_LEN];
        nonce.copy_from_slice(&body[MAGIC.len()..header_len]);
        let mut plain = body[header_len..].to_vec();
        apply_keystream(&enc_key, &nonce, &mut plain);
        Ok(plain)
    }

    fn derive_keys(entropy: &[u8]) -> ([u8; 32], [u8; 32]) {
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
    fn non_windows_round_trip_and_entropy_isolation() {
        let plain = b"{\"access_token\":\"ya29.tok\",\"refresh_token\":\"1//ref\"}".to_vec();

        let cipher = protect_bytes(&plain).expect("non-Windows protect must succeed");
        assert!(!cipher.is_empty());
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
        assert!(!on_disk.windows(b"tok-unix-1".len()).any(|w| w == b"tok-unix-1"));
        assert!(!part_path(&path).exists());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "secret session file must be owner read/write only");
        }

        assert_eq!(
            load_encrypted_session(&dir).expect("load").expect("present"),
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
        assert!(load_encrypted_session(&dir).expect("load after delete").is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sealed_fallback_round_trip_tamper_and_entropy_isolation() {
        let plain = br#"{"api_keys":{"openai_api":"sk-fallback-secret"}}"#;
        let c1 = sealed_fallback::seal(plain, b"ent-1").expect("seal");
        let c2 = sealed_fallback::seal(plain, b"ent-1").expect("seal again");
        assert_ne!(c1, c2);
        assert!(!c1.windows(b"sk-fallback-secret".len()).any(|w| w == b"sk-fallback-secret"));
        assert_eq!(sealed_fallback::unseal(&c1, b"ent-1").expect("unseal"), plain);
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
}
