//! 只读读取 Chromium 的 Cookies SQLite 文件。
//!
//! 为什么不引 `rusqlite`：这里只需要一条 `SELECT`，而 Windows 10/11 自带
//! `winsqlite3.dll`（系统组件），动态加载它不会给安装包增加体积，也不影响 CI
//! （CI 是 windows-latest）。加载失败时返回可行动的错误，不猜。
//!
//! 只读取，不写、不加锁、不改客户端文件。

#![cfg(windows)]

use ph_core::{Error, Result};
use std::ffi::{c_char, c_void, CString};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::OnceLock;

type Handle = *mut c_void;

const SQLITE_OK: i32 = 0;
const SQLITE_ROW: i32 = 100;
const SQLITE_DONE: i32 = 101;
const SQLITE_OPEN_READONLY: i32 = 1;

type OpenV2 = unsafe extern "system" fn(*const c_char, *mut Handle, i32, *const c_char) -> i32;
type PrepareV2 =
    unsafe extern "system" fn(Handle, *const c_char, i32, *mut Handle, *mut *const c_char) -> i32;
type Step = unsafe extern "system" fn(Handle) -> i32;
type ColumnText = unsafe extern "system" fn(Handle, i32) -> *const c_char;
type ColumnBlob = unsafe extern "system" fn(Handle, i32) -> *const c_void;
type ColumnBytes = unsafe extern "system" fn(Handle, i32) -> i32;
type Finalize = unsafe extern "system" fn(Handle) -> i32;
type Close = unsafe extern "system" fn(Handle) -> i32;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> Handle;
    fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
}

struct Api {
    open_v2: OpenV2,
    prepare_v2: PrepareV2,
    step: Step,
    column_text: ColumnText,
    column_blob: ColumnBlob,
    column_bytes: ColumnBytes,
    finalize: Finalize,
    close: Close,
}

/// 一条 Cookie 记录。`encrypted` 是原样的 `encrypted_value`；`plain` 是明文列。
pub struct RawCookie {
    pub host: String,
    pub name: String,
    pub plain: String,
    pub encrypted: Vec<u8>,
}

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn load_api() -> Result<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    let api = API.get_or_init(|| unsafe {
        let module = LoadLibraryW(wide("winsqlite3.dll").as_ptr());
        if module.is_null() {
            return None;
        }
        let sym = |name: &str| -> *mut c_void {
            let mut buf = Vec::with_capacity(name.len() + 1);
            buf.extend_from_slice(name.as_bytes());
            buf.push(0);
            GetProcAddress(module, buf.as_ptr())
        };
        macro_rules! get {
            ($name:literal, $ty:ty) => {{
                let p = sym($name);
                if p.is_null() {
                    return None;
                }
                std::mem::transmute::<*mut c_void, $ty>(p)
            }};
        }
        Some(Api {
            open_v2: get!("sqlite3_open_v2", OpenV2),
            prepare_v2: get!("sqlite3_prepare_v2", PrepareV2),
            step: get!("sqlite3_step", Step),
            column_text: get!("sqlite3_column_text", ColumnText),
            column_blob: get!("sqlite3_column_blob", ColumnBlob),
            column_bytes: get!("sqlite3_column_bytes", ColumnBytes),
            finalize: get!("sqlite3_finalize", Finalize),
            close: get!("sqlite3_close", Close),
        })
    });
    api.as_ref().ok_or_else(|| {
        Error::Unsupported(
            "系统缺少 winsqlite3.dll，无法读取豆包工作的 Cookie 数据库；请改用「网页登录」".into(),
        )
    })
}

/// 读取整张 cookies 表。调用方自己按域名与名字过滤。
pub fn read_cookies(path: &Path) -> Result<Vec<RawCookie>> {
    let api = load_api()?;
    let path_c = CString::new(path.to_string_lossy().as_bytes())
        .map_err(|_| Error::Invalid("Cookie 数据库路径含非法字符".into()))?;
    let sql = CString::new("SELECT host_key, name, value, encrypted_value FROM cookies")
        .expect("静态 SQL 不会含 NUL");

    let mut db: Handle = std::ptr::null_mut();
    let rc = unsafe {
        (api.open_v2)(
            path_c.as_ptr(),
            &mut db,
            SQLITE_OPEN_READONLY,
            std::ptr::null(),
        )
    };
    if rc != SQLITE_OK || db.is_null() {
        if !db.is_null() {
            unsafe { (api.close)(db) };
        }
        return Err(Error::Io(format!(
            "打不开豆包工作的 Cookie 数据库（sqlite 错误码 {rc}）。客户端运行时该文件被独占，请先退出客户端"
        )));
    }

    let mut out = Vec::new();
    let mut stmt: Handle = std::ptr::null_mut();
    let rc = unsafe { (api.prepare_v2)(db, sql.as_ptr(), -1, &mut stmt, std::ptr::null_mut()) };
    if rc != SQLITE_OK || stmt.is_null() {
        unsafe { (api.close)(db) };
        return Err(Error::Format(format!(
            "Cookie 表结构不可读（sqlite 错误码 {rc}）"
        )));
    }

    loop {
        let rc = unsafe { (api.step)(stmt) };
        if rc == SQLITE_ROW {
            let host = unsafe { text_at(api, stmt, 0) };
            let name = unsafe { text_at(api, stmt, 1) };
            let plain = unsafe { text_at(api, stmt, 2) };
            let encrypted = unsafe {
                let len = (api.column_bytes)(stmt, 3).max(0) as usize;
                let ptr = (api.column_blob)(stmt, 3) as *const u8;
                if len == 0 || ptr.is_null() {
                    Vec::new()
                } else {
                    std::slice::from_raw_parts(ptr, len).to_vec()
                }
            };
            out.push(RawCookie {
                host,
                name,
                plain,
                encrypted,
            });
        } else if rc == SQLITE_DONE {
            break;
        } else {
            unsafe {
                (api.finalize)(stmt);
                (api.close)(db);
            }
            return Err(Error::Io(format!(
                "遍历 Cookie 表失败（sqlite 错误码 {rc}）"
            )));
        }
    }

    unsafe {
        (api.finalize)(stmt);
        (api.close)(db);
    }
    Ok(out)
}

unsafe fn text_at(api: &Api, stmt: Handle, idx: i32) -> String {
    let ptr = (api.column_text)(stmt, idx);
    if ptr.is_null() {
        return String::new();
    }
    std::ffi::CStr::from_ptr(ptr).to_string_lossy().into_owned()
}
