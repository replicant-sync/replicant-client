//! What SQLite built with `SQLITE_OS_OTHER` needs from its application: a default VFS, which here
//! has no files and only gives memdb randomness, sleep and the time; and mutexes, because such a
//! build's own are no-ops and the store's connections run on several threads.

use libsqlite3_sys::*;
use std::ffi::{c_char, c_int, c_void};
use std::sync::{Condvar, Mutex, Once};
use std::thread::{self, ThreadId};

unsafe extern "C" fn open(
    _: *mut sqlite3_vfs,
    _: sqlite3_filename,
    _: *mut sqlite3_file,
    _: c_int,
    _: *mut c_int,
) -> c_int {
    SQLITE_CANTOPEN
}
unsafe extern "C" fn delete(_: *mut sqlite3_vfs, _: *const c_char, _: c_int) -> c_int {
    SQLITE_IOERR_DELETE
}
unsafe extern "C" fn access(
    _: *mut sqlite3_vfs,
    _: *const c_char,
    _: c_int,
    out: *mut c_int,
) -> c_int {
    *out = 0;
    SQLITE_OK
}
unsafe extern "C" fn full_pathname(
    _: *mut sqlite3_vfs,
    name: *const c_char,
    n: c_int,
    out: *mut c_char,
) -> c_int {
    let len = std::ffi::CStr::from_ptr(name).to_bytes_with_nul().len();
    if len > n as usize {
        return SQLITE_CANTOPEN;
    }
    std::ptr::copy_nonoverlapping(name, out, len);
    SQLITE_OK
}
unsafe extern "C" fn randomness(_: *mut sqlite3_vfs, n: c_int, out: *mut c_char) -> c_int {
    let mut done = 0;
    while done < n as usize {
        let id = uuid::Uuid::new_v4();
        let take = (n as usize - done).min(16);
        std::ptr::copy_nonoverlapping(id.as_bytes().as_ptr().cast::<c_char>(), out.add(done), take);
        done += take;
    }
    n
}
unsafe extern "C" fn sleep(_: *mut sqlite3_vfs, us: c_int) -> c_int {
    std::thread::sleep(std::time::Duration::from_micros(us as u64));
    us
}
unsafe extern "C" fn time64(_: *mut sqlite3_vfs, out: *mut sqlite3_int64) -> c_int {
    *out = 210_866_760_000_000 + chrono::Utc::now().timestamp_millis();
    SQLITE_OK
}
unsafe extern "C" fn time(_: *mut sqlite3_vfs, out: *mut f64) -> c_int {
    *out = (210_866_760_000_000i64 + chrono::Utc::now().timestamp_millis()) as f64 / 86_400_000.0;
    SQLITE_OK
}
unsafe extern "C" fn last_error(_: *mut sqlite3_vfs, _: c_int, _: *mut c_char) -> c_int {
    0
}

#[no_mangle]
pub unsafe extern "C" fn sqlite3_os_init() -> c_int {
    let vfs = Box::leak(Box::new(std::mem::zeroed::<sqlite3_vfs>()));
    vfs.iVersion = 2;
    vfs.szOsFile = std::mem::size_of::<*mut c_void>() as c_int * 2;
    vfs.mxPathname = 512;
    vfs.zName = b"none\0".as_ptr().cast();
    vfs.xOpen = Some(open);
    vfs.xDelete = Some(delete);
    vfs.xAccess = Some(access);
    vfs.xFullPathname = Some(full_pathname);
    vfs.xRandomness = Some(randomness);
    vfs.xSleep = Some(sleep);
    vfs.xCurrentTime = Some(time);
    vfs.xCurrentTimeInt64 = Some(time64);
    vfs.xGetLastError = Some(last_error);
    sqlite3_vfs_register(vfs, 1)
}
#[no_mangle]
pub extern "C" fn sqlite3_os_end() -> c_int {
    SQLITE_OK
}

// SQLite omits load_extension on WASI but sqlx-sqlite references it unconditionally.
#[no_mangle]
pub extern "C" fn sqlite3_load_extension(
    _: *mut c_void,
    _: *const c_char,
    _: *const c_char,
    _: *mut *mut c_char,
) -> c_int {
    1
}

struct SqliteMutex {
    state: Mutex<(Option<ThreadId>, u32)>,
    free: Condvar,
}

impl SqliteMutex {
    const fn new() -> Self {
        SqliteMutex {
            state: Mutex::new((None, 0)),
            free: Condvar::new(),
        }
    }
    fn enter(&self, wait: bool) -> bool {
        let me = thread::current().id();
        let mut s = self.state.lock().unwrap();
        while s.0.is_some_and(|owner| owner != me) {
            if !wait {
                return false;
            }
            s = self.free.wait(s).unwrap();
        }
        *s = (Some(me), s.1 + 1);
        true
    }
    fn leave(&self) {
        let mut s = self.state.lock().unwrap();
        s.1 -= 1;
        if s.1 == 0 {
            s.0 = None;
            self.free.notify_one();
        }
    }
}

#[allow(clippy::declare_interior_mutable_const)]
const EMPTY_MUTEX: SqliteMutex = SqliteMutex::new();
static STATIC_MUTEXES: [SqliteMutex; 16] = [EMPTY_MUTEX; 16];
unsafe fn get<'a>(m: *mut sqlite3_mutex) -> &'a SqliteMutex {
    &*m.cast::<SqliteMutex>()
}
unsafe extern "C" fn m_ok() -> c_int {
    SQLITE_OK
}
unsafe extern "C" fn m_alloc(kind: c_int) -> *mut sqlite3_mutex {
    if kind >= 2 {
        return (&STATIC_MUTEXES[kind as usize] as *const SqliteMutex)
            .cast_mut()
            .cast();
    }
    Box::into_raw(Box::new(SqliteMutex::new())).cast()
}
unsafe extern "C" fn m_free(m: *mut sqlite3_mutex) {
    drop(Box::from_raw(m.cast::<SqliteMutex>()))
}
unsafe extern "C" fn m_enter(m: *mut sqlite3_mutex) {
    get(m).enter(true);
}
unsafe extern "C" fn m_try(m: *mut sqlite3_mutex) -> c_int {
    if get(m).enter(false) {
        SQLITE_OK
    } else {
        SQLITE_BUSY
    }
}
unsafe extern "C" fn m_leave(m: *mut sqlite3_mutex) {
    get(m).leave()
}

/// Call before anything else in SQLite.
pub fn install_mutexes() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let methods = sqlite3_mutex_methods {
            xMutexInit: Some(m_ok),
            xMutexEnd: Some(m_ok),
            xMutexAlloc: Some(m_alloc),
            xMutexFree: Some(m_free),
            xMutexEnter: Some(m_enter),
            xMutexTry: Some(m_try),
            xMutexLeave: Some(m_leave),
            xMutexHeld: None,
            xMutexNotheld: None,
        };
        let result = sqlite3_config(
            SQLITE_CONFIG_MUTEX,
            &methods as *const sqlite3_mutex_methods,
        );
        assert_eq!(
            result, SQLITE_OK,
            "SQLite was used before its mutexes were installed"
        );
    });
}
