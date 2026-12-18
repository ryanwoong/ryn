use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    path::Path,
    ptr,
};

type Handle = *mut c_void;
type Result<T> = std::result::Result<T, String>;

#[link(name = "libsqlite3.so.0", kind = "dylib", modifiers = "+verbatim")]
unsafe extern "C" {
    fn sqlite3_open_v2(
        path: *const c_char,
        out: *mut Handle,
        flags: c_int,
        vfs: *const c_char,
    ) -> c_int;
    fn sqlite3_close(db: Handle) -> c_int;
    fn sqlite3_busy_timeout(db: Handle, ms: c_int) -> c_int;
    fn sqlite3_errmsg(db: Handle) -> *const c_char;
    fn sqlite3_prepare_v2(
        db: Handle,
        sql: *const c_char,
        n: c_int,
        out: *mut Handle,
        tail: *mut *const c_char,
    ) -> c_int;
    fn sqlite3_finalize(stmt: Handle) -> c_int;
    fn sqlite3_bind_text(
        stmt: Handle,
        index: c_int,
        text: *const c_char,
        n: c_int,
        destroy: Option<unsafe extern "C" fn(Handle)>,
    ) -> c_int;
    fn sqlite3_step(stmt: Handle) -> c_int;
    fn sqlite3_column_count(stmt: Handle) -> c_int;
    fn sqlite3_column_text(stmt: Handle, index: c_int) -> *const u8;
    fn sqlite3_column_bytes(stmt: Handle, index: c_int) -> c_int;
}

pub struct Connection(Handle);
struct Statement(Handle);

impl Drop for Statement {
    fn drop(&mut self) {
        unsafe {
            sqlite3_finalize(self.0);
        }
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        unsafe {
            sqlite3_close(self.0);
        }
    }
}

impl Connection {
    pub fn open(path: &Path, read_only: bool) -> Result<Self> {
        const READ_ONLY: i32 = 1;
        const READ_WRITE: i32 = 2;
        const NOFOLLOW: i32 = 0x01000000;
        let flags = if read_only {
            READ_ONLY
        } else {
            READ_WRITE | NOFOLLOW
        };
        let path = CString::new(path.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())?;
        let mut handle = ptr::null_mut();
        let result = unsafe { sqlite3_open_v2(path.as_ptr(), &mut handle, flags, ptr::null()) };
        if handle.is_null() {
            return Err("SQLite could not allocate a connection".into());
        }
        let db = Self(handle);
        db.check(result)?;
        db.check(unsafe { sqlite3_busy_timeout(handle, 750) })?;
        Ok(db)
    }

    fn check(&self, code: i32) -> Result<()> {
        if code == 0 {
            return Ok(());
        }
        Err(self.error())
    }

    fn error(&self) -> String {
        unsafe { CStr::from_ptr(sqlite3_errmsg(self.0)) }
            .to_string_lossy()
            .into_owned()
    }

    pub fn query(&self, sql: &str, args: &[&str]) -> Result<Vec<Vec<String>>> {
        const ROW: i32 = 100;
        const DONE: i32 = 101;
        let sql = CString::new(sql).map_err(|e| e.to_string())?;
        let mut ptr = ptr::null_mut();
        self.check(unsafe {
            sqlite3_prepare_v2(self.0, sql.as_ptr(), -1, &mut ptr, ptr::null_mut())
        })?;
        if ptr.is_null() {
            return Err("Empty SQL statement".into());
        }
        let stmt = Statement(ptr);
        for (i, value) in args.iter().enumerate() {
            let len = value
                .len()
                .try_into()
                .map_err(|_| "Text is too large for SQLite")?;
            // SQLITE_STATIC borrows the arguments until this local statement is finalized.
            self.check(unsafe {
                sqlite3_bind_text(stmt.0, (i + 1) as i32, value.as_ptr().cast(), len, None)
            })?;
        }
        let mut rows = Vec::new();
        loop {
            match unsafe { sqlite3_step(stmt.0) } {
                DONE => return Ok(rows),
                ROW => {
                    let mut row = Vec::new();
                    for col in 0..unsafe { sqlite3_column_count(stmt.0) } {
                        let text = unsafe { sqlite3_column_text(stmt.0, col) };
                        if text.is_null() {
                            row.push(String::new());
                            continue;
                        }
                        let len = unsafe { sqlite3_column_bytes(stmt.0, col) };
                        let bytes = unsafe { std::slice::from_raw_parts(text, len as usize) };
                        row.push(String::from_utf8_lossy(bytes).into_owned());
                    }
                    rows.push(row);
                }
                _ => return Err(self.error()),
            }
        }
    }
}
