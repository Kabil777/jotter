//! kitty's shared-memory image transmission (`t=s`): the pixels go into a
//! POSIX shared memory object and the terminal is told its name, instead of
//! megabytes of base64 through the pty (48 of the 86 ms a 2496x690 frame of
//! an inline animation took). The terminal reads the object and unlinks it.
//!
//! Only for a terminal that passed the startup probe: it has to run on this
//! machine (not at the far end of ssh) and implement the medium. Everything
//! else keeps the base64 transmit, and so does tmux, which is not probed.

use std::sync::atomic::{AtomicBool, Ordering};

use base64::Engine;

static ENABLED: AtomicBool = AtomicBool::new(false);

/// Image id of the probe's query; ratatui-image's own queries use 31 and 32.
const PROBE_ID: u32 = 33;

/// The terminal passed the probe: images are sent through shared memory.
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// The object's name for image `id`. Ours alone (the pid), and within the
/// 31 bytes macOS allows.
pub fn name(id: u32) -> String {
    format!("/jotter-{}-{id}", std::process::id())
}

/// Create the object `name` holding `bytes`.
fn create(name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let err = std::io::Error::last_os_error;
    let name = std::ffi::CString::new(name)?;
    // SAFETY: `name` is a valid C string; the mapping is `bytes.len()` long,
    // written once within that length and unmapped before the fd is closed
    unsafe {
        // a c_uint: the mode is a variadic argument on macOS
        let (flags, mode): (_, libc::c_uint) = (libc::O_CREAT | libc::O_EXCL | libc::O_RDWR, 0o600);
        let fd = libc::shm_open(name.as_ptr(), flags, mode);
        if fd < 0 {
            return Err(err());
        }
        // mapped, not written: macOS has no write() on a shared memory object
        let filled = if libc::ftruncate(fd, bytes.len() as libc::off_t) != 0 {
            Err(err())
        } else {
            let map = libc::mmap(
                std::ptr::null_mut(),
                bytes.len(),
                libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            );
            if map == libc::MAP_FAILED {
                Err(err())
            } else {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), map.cast::<u8>(), bytes.len());
                libc::munmap(map, bytes.len());
                Ok(())
            }
        };
        libc::close(fd);
        if filled.is_err() {
            libc::shm_unlink(name.as_ptr());
        }
        filled
    }
}

/// Remove the object `name` if the terminal has not (it unlinks what it
/// reads): an image dropped before its transmit was sent or read.
pub fn unlink(name: &str) {
    if let Ok(name) = std::ffi::CString::new(name) {
        // SAFETY: a valid C string; a missing object is an error we ignore
        unsafe { libc::shm_unlink(name.as_ptr()) };
    }
}

/// A graphics command naming the object `name` as its data.
fn command(keys: &str, name: &str) -> String {
    let name = base64::engine::general_purpose::STANDARD.encode(name);
    format!("\x1b_G{keys},t=s;{name}\x1b\\")
}

/// Put the `w` x `h` RGBA image `id` into shared memory. Returns the
/// transmit to send (a virtual placement, for unicode placeholders, as
/// ratatui-image's own), or None if the object could not be created.
pub fn transmit(id: u32, (w, h): (u32, u32), rgba: &[u8]) -> Option<String> {
    let name = name(id);
    match create(&name, rgba) {
        Ok(()) => Some(command(&format!("q=2,i={id},a=T,U=1,f=32,s={w},v={h}"), &name)),
        Err(e) => {
            log::warn!("shared memory {name}: {e}; sending the image inline");
            None
        }
    }
}

/// The startup probe: a query for a one-pixel image in shared memory, to
/// send along with a question every terminal answers. None if the object
/// could not be created.
pub fn probe() -> Option<String> {
    let name = name(PROBE_ID);
    unlink(&name); // a crashed run's, under a recycled pid
    create(&name, &[0; 3]).ok()?;
    Some(command(&format!("i={PROBE_ID},a=q,f=24,s=1,v=1"), &name))
}

/// The terminal's replies to the round trip that carried `probe`: shared
/// memory is used from here on if it answered OK.
pub fn probe_done(reply: &[u8]) {
    unlink(&name(PROBE_ID));
    ENABLED.store(answered_ok(reply), Ordering::Relaxed);
}

fn answered_ok(reply: &[u8]) -> bool {
    let ok = format!("_Gi={PROBE_ID};OK");
    reply.windows(ok.len()).any(|w| w == ok.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a terminal does with a transmit: open the named object, read
    /// it, unlink it.
    fn read_and_unlink(name: &str, len: usize) -> Option<Vec<u8>> {
        let name = std::ffi::CString::new(name).unwrap();
        // SAFETY: as in `create`, read-only
        unsafe {
            let mode: libc::c_uint = 0;
            let fd = libc::shm_open(name.as_ptr(), libc::O_RDONLY, mode);
            if fd < 0 {
                return None;
            }
            let map =
                libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, fd, 0);
            assert_ne!(map, libc::MAP_FAILED);
            let bytes = std::slice::from_raw_parts(map.cast::<u8>(), len).to_vec();
            libc::munmap(map, len);
            libc::close(fd);
            libc::shm_unlink(name.as_ptr());
            Some(bytes)
        }
    }

    #[test]
    fn a_transmit_names_an_object_holding_the_pixels() {
        let rgba = [1, 2, 3, 255, 4, 5, 6, 255];
        let seq = transmit(4_000_001, (2, 1), &rgba).unwrap();
        let name = name(4_000_001);
        let b64 = base64::engine::general_purpose::STANDARD.encode(&name);
        assert_eq!(seq, format!("\x1b_Gq=2,i=4000001,a=T,U=1,f=32,s=2,v=1,t=s;{b64}\x1b\\"));
        assert_eq!(read_and_unlink(&name, rgba.len()).as_deref(), Some(&rgba[..]));
        // an object of that name is never overwritten: the terminal may
        // not have read it yet
        assert!(create(&name, &rgba).is_ok() && create(&name, &rgba).is_err());
        unlink(&name);
        assert!(read_and_unlink(&name, rgba.len()).is_none());
    }

    #[test]
    fn only_an_ok_to_the_probe_enables_it() {
        let query = probe().unwrap();
        assert!(query.starts_with("\x1b_Gi=33,a=q,f=24,s=1,v=1,t=s;"), "{query:?}");
        // a terminal elsewhere (ssh) cannot open the object
        let enoent = b"\x1b_Gi=33;ENOENT:Failed to open shared memory\x1b\\\x1b[?62;c";
        assert!(!answered_ok(enoent));
        assert!(answered_ok(b"\x1b]11;rgb:0000/0000/0000\x1b\\\x1b_Gi=33;OK\x1b\\\x1b[?62;c"));
        // silence, or another query's OK
        assert!(!answered_ok(b"\x1b_Gi=31;OK\x1b\\\x1b[?62;c"));
        probe_done(enoent);
        assert!(!enabled());
        assert!(read_and_unlink(&name(PROBE_ID), 3).is_none(), "the probe's object is gone");
    }
}
