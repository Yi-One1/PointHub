//! 关键操作日志：把用户在软件里的动作写成摘要，供预览终端一眼看清。
//!
//! 写到数据目录的 `logs/ops.log`，每行 `[HH:MM:SS] 消息`；后台细节仍走
//! `logs/YYYY-MM-DD.log` 与 `logs/login.log`，两者互不影响。

use std::fs::OpenOptions;
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use tauri::Manager;

use crate::SharedState;

fn write_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// 记录一条用户操作摘要；不抢占主流程，写失败就忽略。
pub fn log(app: &tauri::AppHandle, message: impl AsRef<str>) {
    let Some(state) = app.try_state::<SharedState>() else {
        return;
    };
    let _ = append_line(&state.data_dir, message.as_ref());
}

fn append_line(data_dir: &std::path::Path, message: &str) -> std::io::Result<()> {
    let dir = data_dir.join("logs");
    std::fs::create_dir_all(&dir)?;
    let line = format!(
        "[{}] {}\n",
        chrono::Local::now().format("%H:%M:%S"),
        message.trim()
    );
    let _guard = write_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("ops.log"))?;
    file.write_all(line.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_timestamped_line_to_ops_log() {
        let dir = std::env::temp_dir().join(format!(
            "pointhub-ops-test-{}-{}",
            std::process::id(),
            chrono::Local::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        append_line(&dir, "手动刷新：开始").unwrap();
        let text = std::fs::read_to_string(dir.join("logs").join("ops.log")).unwrap();
        let line = text.lines().next().unwrap();
        assert!(line.starts_with('['), "{line}");
        assert_eq!(&line[9..10], "]", "时间戳应为 [HH:MM:SS]：{line}");
        assert_eq!(&line[11..], "手动刷新：开始", "{line}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}