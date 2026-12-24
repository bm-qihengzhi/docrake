//! 短命索引 helper：不继承标准流、不常驻、进程锁防堆积、低优先级让路给搜索。
//!
//! - 主进程 search/index 结束后派生本进程，立即退出（脚本零等待）
//! - helper 消费 pending 队列最多 HELPER_BUDGET_SECS 秒后自动退出
//! - 库同目录的 `<db>.helper.lock` 记录活跃 helper 的 PID，替代时间戳防堆积
//! - helper 降低自身优先级，并在每个批次提交后短暂让路，避免与前台搜索争抢

use crate::commands::index::process_pending;
use crate::config::{DEFAULT_BATCH, HELPER_BUDGET_SECS};
use crate::index;
use crate::output::ProgressReporter;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
#[cfg(not(windows))]
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// spawn 到 helper adopt 锁之间的宽限期：父进程可能已退出而 helper 尚未写入自己的 PID
const ADOPT_GRACE_MILLIS: u64 = 2000;

fn epoch_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn lock_path(db: &Path) -> PathBuf {
    PathBuf::from(format!("{}.helper.lock", db.display()))
}

fn write_lock(path: &Path, pid: u32) {
    if let Ok(mut f) = OpenOptions::new().write(true).create(true).truncate(true).open(path) {
        let _ = writeln!(f, "{}\n{}", pid, epoch_millis());
    }
}

#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    extern "system" {
        fn OpenProcess(
            dwDesiredAccess: u32,
            bInheritHandle: i32,
            dwProcessId: u32,
        ) -> *mut std::ffi::c_void;
        fn GetExitCodeProcess(hProcess: *mut std::ffi::c_void, lpExitCode: *mut u32) -> i32;
        fn CloseHandle(hObject: *mut std::ffi::c_void) -> i32;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code);
        CloseHandle(h);
        ok != 0 && code == STILL_ACTIVE
    }
}

#[cfg(not(windows))]
fn process_alive(pid: u32) -> bool {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    unsafe { kill(pid as i32, 0) == 0 }
}

fn lock_holder_alive(path: &Path) -> bool {
    let Ok(s) = std::fs::read_to_string(path) else {
        return false;
    };
    let mut lines = s.lines();
    let Some(pid) = lines.next().and_then(|x| x.trim().parse::<u32>().ok()) else {
        return false;
    };
    if process_alive(pid) {
        return true;
    }
    // 持有者已退出，但锁刚创建：helper 可能还在启动并 adopt 锁，给宽限期防误判
    if let Some(ts) = lines.next().and_then(|x| x.trim().parse::<u64>().ok()) {
        if epoch_millis().saturating_sub(ts) < ADOPT_GRACE_MILLIS {
            return true;
        }
    }
    false
}

/// 原子创建锁文件；已存在存活 helper 时返回 false，陈旧锁自动清理。
fn try_acquire_lock(db: &Path) -> bool {
    let path = lock_path(db);
    for _ in 0..2 {
        match OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)
        {
            Ok(mut f) => {
                let _ = writeln!(f, "{}\n{}", std::process::id(), epoch_millis());
                return true;
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                if !lock_holder_alive(&path) {
                    let _ = std::fs::remove_file(&path);
                    continue;
                }
                return false;
            }
            Err(_) => return false,
        }
    }
    false
}

/// 锁是否存在且由存活进程（或启动宽限期内）持有。
pub fn is_active(db: &Path) -> bool {
    lock_holder_alive(&lock_path(db))
}

/// 等待活跃 helper 结束，最多等待 timeout。返回是否空闲。
pub fn wait_until_idle(db: &Path, timeout: Duration) -> bool {
    let start = std::time::Instant::now();
    while is_active(db) {
        if start.elapsed() >= timeout {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
}

/// 删除锁文件（供 clear 使用，调用方需确认无活跃 helper）。
pub fn remove_lock_file(db: &Path) {
    let _ = std::fs::remove_file(lock_path(db));
}

/// helper 启动时把锁的 PID 改为自己。
fn adopt_lock(db: &Path) {
    write_lock(&lock_path(db), std::process::id());
}

/// helper 退出时释放自己持有的锁（不误删其他进程的锁）。
fn release_lock(db: &Path) {
    let path = lock_path(db);
    let mine = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| s.lines().next().and_then(|l| l.trim().parse::<u32>().ok()))
        == Some(std::process::id());
    if mine {
        let _ = std::fs::remove_file(&path);
    }
}

/// Windows：用 CreateProcessW 显式 bInheritHandles=FALSE 派生完全脱离的 helper。
/// std::process::Command 在 Windows 上会继承父进程的可继承句柄（如 Python
/// capture_output=True 创建的 stdout 管道），导致调用方等到 helper 退出才收到 EOF。
#[cfg(windows)]
fn spawn_detached(exe: &Path, db: &Path, origin_pid: u32) -> std::io::Result<()> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[repr(C)]
    struct StartupInfoW {
        cb: u32,
        lp_reserved: *mut u16,
        lp_desktop: *mut u16,
        lp_title: *mut u16,
        dw_x: u32,
        dw_y: u32,
        dw_x_size: u32,
        dw_y_size: u32,
        dw_x_count_chars: u32,
        dw_y_count_chars: u32,
        dw_fill_attribute: u32,
        dw_flags: u32,
        w_show_window: u16,
        cb_reserved2: u16,
        lp_reserved2: *mut u8,
        h_std_input: *mut std::ffi::c_void,
        h_std_output: *mut std::ffi::c_void,
        h_std_error: *mut std::ffi::c_void,
    }
    #[repr(C)]
    struct ProcessInformation {
        h_process: *mut std::ffi::c_void,
        h_thread: *mut std::ffi::c_void,
        dw_process_id: u32,
        dw_thread_id: u32,
    }
    extern "system" {
        fn CreateProcessW(
            lp_application_name: *const u16,
            lp_command_line: *mut u16,
            lp_process_attributes: *mut std::ffi::c_void,
            lp_thread_attributes: *mut std::ffi::c_void,
            b_inherit_handles: i32,
            dw_creation_flags: u32,
            lp_environment: *mut std::ffi::c_void,
            lp_current_directory: *const u16,
            lp_startup_info: *mut StartupInfoW,
            lp_process_information: *mut ProcessInformation,
        ) -> i32;
        fn CloseHandle(h: *mut std::ffi::c_void) -> i32;
    }

    let cmd = format!(
        "\"{}\" -d \"{}\" --no-helper -q --origin-pid {} index-tick",
        exe.display(),
        db.display(),
        origin_pid
    );
    let exe_w: Vec<u16> = OsStr::new(exe).encode_wide().chain(Some(0)).collect();
    let mut cmd_w: Vec<u16> = OsStr::new(&cmd).encode_wide().chain(Some(0)).collect();
    let mut si: StartupInfoW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<StartupInfoW>() as u32;
    let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };
    const DETACHED_PROCESS: u32 = 0x00000008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x00000200;
    let ok = unsafe {
        CreateProcessW(
            exe_w.as_ptr(),
            cmd_w.as_mut_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0, // bInheritHandles = FALSE
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut si,
            &mut pi,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    unsafe {
        CloseHandle(pi.h_process);
        CloseHandle(pi.h_thread);
    }
    Ok(())
}

#[cfg(not(windows))]
fn spawn_detached(exe: &Path, db: &Path, origin_pid: u32) -> std::io::Result<()> {
    Command::new(exe)
        .arg("-d")
        .arg(db)
        .arg("--no-helper")
        .arg("-q")
        .arg("--origin-pid")
        .arg(origin_pid.to_string())
        .arg("index-tick")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
}

/// 检查当前是否已有活跃 helper；若无则原子占位并派生一个，
/// 并把当前进程 PID 作为原始主进程 PID 透传给 helper。
pub fn spawn_helper(db: &Path) -> bool {
    spawn_helper_with_origin(db, std::process::id())
}

/// 链式续拉时透传原始主进程 PID，避免链条永远自我延续。
pub fn spawn_helper_with_origin(db: &Path, origin_pid: u32) -> bool {
    if !try_acquire_lock(db) {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else {
        release_lock(db);
        return false;
    };
    if spawn_detached(&exe, db, origin_pid).is_err() {
        release_lock(db);
        return false;
    }
    true
}

/// 降低 helper 进程优先级，把 CPU/IO 让给前台搜索。
#[cfg(windows)]
fn lower_priority() {
    extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn SetPriorityClass(hProcess: *mut std::ffi::c_void, dwPriorityClass: u32) -> i32;
    }
    const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x00004000;
    unsafe {
        SetPriorityClass(GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS);
    }
}

#[cfg(not(windows))]
fn lower_priority() {
    extern "C" {
        fn nice(increment: i32) -> i32;
    }
    unsafe {
        nice(10);
    }
}

/// helper 进程入口：消费 pending 队列，最多运行 HELPER_BUDGET_SECS 秒。
/// 主进程仍存活且 pending 未清空时，释放锁后链式拉起下一轮；主进程退出则本轮结束后停止。
pub fn run_tick(db: &Path, origin_pid: Option<u32>) -> i32 {
    lower_priority();
    adopt_lock(db);
    let code = run_tick_inner(db);
    release_lock(db);
    if code == 0 {
        if let Some(origin) = origin_pid {
            if process_alive(origin) {
                let pending = index::open_write(db)
                    .map(|c| index::pending_count(&c))
                    .unwrap_or(0);
                if pending > 0 {
                    let _ = spawn_helper_with_origin(db, origin);
                }
            }
        }
    }
    code
}

/// 距上次自动增量扫描是否已超过节流间隔。
fn should_incremental_scan(conn: &rusqlite::Connection) -> bool {
    let now = epoch_millis() / 1000;
    let last: u64 = index::get_meta(conn, "last_incremental_scan_utc")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    now.saturating_sub(last) >= crate::config::INCREMENTAL_SCAN_INTERVAL_SECS
}

fn run_tick_inner(db: &Path) -> i32 {
    let Ok(conn) = index::open_write(db) else {
        return 2;
    };
    let mut pending = index::pending_count(&conn);
    let mut budget = HELPER_BUDGET_SECS;

    // 待办为空时，按节流间隔做一次自动增量扫描（search 触发的"越用越新"）
    if pending == 0 {
        if should_incremental_scan(&conn) {
            let now = epoch_millis() / 1000;
            let _ = index::set_meta(&conn, "last_incremental_scan_utc", &now.to_string());
            drop(conn);
            let scan_start = std::time::Instant::now();
            match crate::commands::index::incremental_refresh(db) {
                Ok(_) => {
                    let spent = scan_start.elapsed().as_secs();
                    budget = HELPER_BUDGET_SECS.saturating_sub(spent);
                    let c = match index::open_write(db) {
                        Ok(c) => c,
                        Err(_) => return 2,
                    };
                    pending = index::pending_count(&c);
                    drop(c);
                }
                Err(_) => return 2,
            }
        } else {
            drop(conn);
        }
    } else {
        drop(conn);
    }

    if pending == 0 || budget == 0 {
        return 0;
    }

    let jobs = std::thread::available_parallelism()
        .map(|n| n.get().min(2).max(1))
        .unwrap_or(1);
    let progress = ProgressReporter::new(false, true);
    match process_pending(
        db,
        jobs,
        DEFAULT_BATCH,
        usize::MAX,
        budget,
        &progress,
        true, // polite：每批提交后短暂让路给搜索
    ) {
        Ok(_) => 0,
        Err(_) => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_lifecycle_and_stale_cleanup() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("test.db");
        assert!(try_acquire_lock(&db));
        // 活跃锁（当前进程 PID）阻止重复派生
        assert!(!try_acquire_lock(&db));
        // 模拟进程已死且已过宽限期：写入不存在的 PID + 过期时间戳
        std::fs::write(lock_path(&db), "99999999\n0\n").unwrap();
        assert!(try_acquire_lock(&db));
        release_lock(&db);
        assert!(!lock_path(&db).exists());
    }

    #[test]
    fn lock_adopt_grace_period() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("test.db");
        // 父进程已退出但 helper 尚未 adopt（新时间戳）：宽限期内视为活跃
        std::fs::write(lock_path(&db), format!("99999999\n{}\n", epoch_millis())).unwrap();
        assert!(is_active(&db));
        assert!(!try_acquire_lock(&db));
    }

    #[test]
    fn incremental_scan_throttle() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("test.db");
        let conn = index::open_write(&db).unwrap();
        assert!(should_incremental_scan(&conn)); // 从未扫描
        let now = epoch_millis() / 1000;
        index::set_meta(&conn, "last_incremental_scan_utc", &now.to_string()).unwrap();
        assert!(!should_incremental_scan(&conn)); // 刚扫过，节流
        index::set_meta(&conn, "last_incremental_scan_utc", "0").unwrap();
        assert!(should_incremental_scan(&conn));
    }
}
