//! Keep the computer awake while transfers run.
//!
//! One process-wide reference count: the first running transfer takes the
//! OS "don't idle-sleep" hold, the last one to end releases it.
//! - macOS: an IOKit `PreventUserIdleSystemSleep` assertion, plus a
//!   user-initiated `NSProcessInfo` activity so App Nap doesn't slow the
//!   app while its window is hidden. The display may still sleep.
//! - Windows: `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)`
//!   on a small thread of its own (the state belongs to the calling thread).
//! - Linux: a `systemd-inhibit` child process, if available.
//!
//! Closing a laptop lid still sleeps it; no app can stop that.

use std::sync::Mutex;

/// Something that can hold and release the OS sleep hold.
pub trait Backend: Send {
    fn begin(&mut self);
    fn end(&mut self);
}

/// Reference count over a [`Backend`]: `begin` on the first acquire, `end`
/// when the last is released.
pub struct Refcount<B> {
    count: usize,
    backend: B,
}

impl<B: Backend> Refcount<B> {
    pub const fn new(backend: B) -> Self {
        Self { count: 0, backend }
    }

    pub fn acquire(&mut self) {
        if self.count == 0 {
            self.backend.begin();
        }
        self.count += 1;
    }

    pub fn release(&mut self) {
        match self.count {
            0 => {}
            1 => {
                self.count = 0;
                self.backend.end();
            }
            _ => self.count -= 1,
        }
    }

    pub fn count(&self) -> usize {
        self.count
    }
}

static GLOBAL: Mutex<Refcount<os::OsBackend>> = Mutex::new(Refcount::new(os::OsBackend::new()));

fn global() -> std::sync::MutexGuard<'static, Refcount<os::OsBackend>> {
    GLOBAL.lock().unwrap_or_else(|p| p.into_inner())
}

/// Held while one transfer runs; dropping it releases its share.
pub struct AwakeGuard(());

impl AwakeGuard {
    pub fn acquire() -> Self {
        global().acquire();
        AwakeGuard(())
    }
}

impl Drop for AwakeGuard {
    fn drop(&mut self) {
        global().release();
    }
}

/// How many transfers currently hold the computer awake.
pub fn holders() -> usize {
    global().count()
}

/// Whether this platform can keep the computer awake.
pub fn supported() -> bool {
    os::supported()
}

#[cfg(target_os = "macos")]
mod os {
    use std::ffi::{c_char, c_void, CString};

    use objc2::rc::Retained;
    use objc2::runtime::{NSObjectProtocol, ProtocolObject};
    use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

    type CFStringRef = *const c_void;
    const UTF8: u32 = 0x0800_0100;
    const LEVEL_ON: u32 = 255;

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            s: *const c_char,
            encoding: u32,
        ) -> CFStringRef;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOPMAssertionCreateWithName(
            kind: CFStringRef,
            level: u32,
            name: CFStringRef,
            id: *mut u32,
        ) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }

    struct Activity(Retained<ProtocolObject<dyn NSObjectProtocol>>);
    // SAFETY: the activity token is an immutable object only passed back to
    // NSProcessInfo, which is thread-safe.
    unsafe impl Send for Activity {}

    pub struct OsBackend {
        assertion: Option<u32>,
        activity: Option<Activity>,
    }

    impl OsBackend {
        pub const fn new() -> Self {
            Self {
                assertion: None,
                activity: None,
            }
        }
    }

    fn cfstr(s: &str) -> CFStringRef {
        let c = CString::new(s).unwrap_or_default();
        // SAFETY: valid NUL-terminated UTF-8; the result is released by the caller.
        unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), UTF8) }
    }

    impl super::Backend for OsBackend {
        fn begin(&mut self) {
            let kind = cfstr("PreventUserIdleSystemSleep");
            let name = cfstr("FilePorter is transferring files");
            let mut id = 0u32;
            if !kind.is_null() && !name.is_null() {
                // SAFETY: both strings are valid CFStrings; `id` is writable.
                let r = unsafe { IOPMAssertionCreateWithName(kind, LEVEL_ON, name, &mut id) };
                if r == 0 {
                    self.assertion = Some(id);
                } else {
                    tracing::warn!(code = r, "couldn't prevent idle sleep");
                }
            }
            for s in [kind, name] {
                if !s.is_null() {
                    // SAFETY: created above, released once.
                    unsafe { CFRelease(s) };
                }
            }
            let activity = objc2::rc::autoreleasepool(|_| {
                NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                    NSActivityOptions::UserInitiated,
                    &NSString::from_str("Transferring files"),
                )
            });
            self.activity = Some(Activity(activity));
            tracing::info!("keeping the computer awake during transfers");
        }

        fn end(&mut self) {
            if let Some(id) = self.assertion.take() {
                // SAFETY: `id` came from IOPMAssertionCreateWithName.
                unsafe { IOPMAssertionRelease(id) };
            }
            if let Some(a) = self.activity.take() {
                objc2::rc::autoreleasepool(|_| {
                    // SAFETY: `a` is the token beginActivity returned.
                    unsafe { NSProcessInfo::processInfo().endActivity(&a.0) };
                });
            }
            tracing::info!("computer may sleep again");
        }
    }

    pub fn supported() -> bool {
        true
    }
}

#[cfg(windows)]
mod os {
    use std::sync::mpsc;

    const ES_CONTINUOUS: u32 = 0x8000_0000;
    const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;

    #[link(name = "kernel32")]
    extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }

    /// The execution state belongs to a thread, so a dedicated thread holds
    /// it until told to stop.
    pub struct OsBackend {
        stop: Option<mpsc::Sender<()>>,
    }

    impl OsBackend {
        pub const fn new() -> Self {
            Self { stop: None }
        }
    }

    impl super::Backend for OsBackend {
        fn begin(&mut self) {
            let (tx, rx) = mpsc::channel::<()>();
            let spawned = std::thread::Builder::new()
                .name("fp-keep-awake".into())
                .spawn(move || {
                    // SAFETY: plain Win32 call with constant flags.
                    if unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) } == 0 {
                        tracing::warn!("couldn't prevent idle sleep");
                    }
                    let _ = rx.recv(); // until released (or the sender is dropped)
                                       // SAFETY: as above.
                    unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
                });
            match spawned {
                Ok(_) => self.stop = Some(tx),
                Err(e) => tracing::warn!(error = %e, "couldn't prevent idle sleep"),
            }
        }

        fn end(&mut self) {
            if let Some(tx) = self.stop.take() {
                let _ = tx.send(());
            }
        }
    }

    pub fn supported() -> bool {
        true
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod os {
    use std::process::{Child, Command, Stdio};

    /// `systemd-inhibit ... cat`: the inhibitor lasts while `cat` runs, and
    /// `cat` ends when its stdin closes (on release, or if FilePorter dies).
    pub struct OsBackend {
        child: Option<Child>,
    }

    impl OsBackend {
        pub const fn new() -> Self {
            Self { child: None }
        }
    }

    impl super::Backend for OsBackend {
        fn begin(&mut self) {
            let spawned = Command::new("systemd-inhibit")
                .args([
                    "--what=idle:sleep",
                    "--who=FilePorter",
                    "--why=Transferring files",
                    "--mode=block",
                    "cat",
                ])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            match spawned {
                Ok(c) => self.child = Some(c),
                Err(e) => {
                    tracing::info!(error = %e, "systemd-inhibit not available; the computer may sleep during transfers")
                }
            }
        }

        fn end(&mut self) {
            if let Some(mut c) = self.child.take() {
                drop(c.stdin.take());
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    pub fn supported() -> bool {
        std::env::var_os("PATH")
            .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("systemd-inhibit").is_file()))
    }
}

#[cfg(not(any(unix, windows)))]
mod os {
    pub struct OsBackend;

    impl OsBackend {
        pub const fn new() -> Self {
            OsBackend
        }
    }

    impl super::Backend for OsBackend {
        fn begin(&mut self) {}
        fn end(&mut self) {}
    }

    pub fn supported() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<&'static str>>>);

    impl Backend for Log {
        fn begin(&mut self) {
            self.0.lock().unwrap().push("begin");
        }
        fn end(&mut self) {
            self.0.lock().unwrap().push("end");
        }
    }

    #[test]
    fn first_acquire_begins_last_release_ends() {
        let log = Log::default();
        let mut rc = Refcount::new(log.clone());
        rc.acquire();
        rc.acquire();
        rc.acquire();
        assert_eq!(rc.count(), 3);
        rc.release();
        rc.release();
        assert_eq!(*log.0.lock().unwrap(), ["begin"]);
        rc.release();
        assert_eq!(rc.count(), 0);
        assert_eq!(*log.0.lock().unwrap(), ["begin", "end"]);
        // Extra releases are harmless; a new acquire begins again.
        rc.release();
        rc.acquire();
        assert_eq!(*log.0.lock().unwrap(), ["begin", "end", "begin"]);
    }

    #[test]
    fn guards_share_the_global_hold() {
        let before = holders();
        let a = AwakeGuard::acquire();
        let b = AwakeGuard::acquire();
        assert!(holders() >= before + 2);
        drop(a);
        drop(b);
        assert!(holders() <= before + 2);
    }
}
