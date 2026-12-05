//! 豆包工作客户端的探测与启动。
//!
//! 豆包工作的每日签到只能在官方客户端点「立即签到」，本程序不代签。
//! 总览页的「客户端签到」按钮因此做的是**把客户端打开**，而不是发签到请求；
//! 找不到安装时由命令层退回打开官网，提示用户先装客户端。
//!
//! 探测顺序：卸载注册表（HKCU/HKLM × 32/64 位视图）→ 常见安装目录。
//! 注册表里能拿到 `InstallLocation` / `DisplayIcon` / `UninstallString` 三个线索，
//! 都归一到「安装目录 + DoubaoWork.exe」，最后**必须文件真实存在**才算命中。

use std::path::{Path, PathBuf};

/// 豆包工作客户端可执行文件名。
pub const DOUBAO_WORK_EXE: &str = "DoubaoWork.exe";

/// 官网地址：未安装客户端时由命令层打开，让用户先装。
pub const DOUBAO_WORK_HOME: &str = "https://www.doubao.com/";

/// 「客户端签到」命令的返回：`opened=false` 表示没找到客户端、已退回官网。
#[derive(Debug, Clone, serde::Serialize)]
pub struct ClientLaunch {
    pub opened: bool,
    pub detail: String,
}

/// 卸载注册表里的 `DisplayName` 是不是豆包工作。
///
/// 同时认中文名与 `doubao`：个人版豆包也会命中，但后续推导出的是
/// `Doubao.exe` 所在目录，拼 `DoubaoWork.exe` 通常不存在，文件检查会把它挡掉。
pub fn is_doubao_entry(display_name: &str) -> bool {
    let name = display_name.trim();
    if name.is_empty() {
        return false;
    }
    name.contains("豆包工作") || name.to_ascii_lowercase().contains("doubao")
}

/// 把 `DisplayIcon` 归一成客户端 exe。
///
/// 卸载项常见两种写法：
/// - `"D:\APP\DoubaoWork\DoubaoWork.exe",0`
/// - `D:\APP\DoubaoWork\icon.ico`（图标就放在安装目录里）
///
/// 不是 `.exe` 时按「图标在安装目录」处理，取父目录拼 `DoubaoWork.exe`。
pub fn exe_from_display_icon(icon: &str) -> Option<PathBuf> {
    let raw = clean_icon_path(icon)?;
    if raw
        .extension()
        .map(|e| e.eq_ignore_ascii_case("exe"))
        .unwrap_or(false)
    {
        return Some(raw);
    }
    raw.parent().map(|dir| dir.join(DOUBAO_WORK_EXE))
}

/// 去掉引号与末尾的图标序号（`,0` / `,-123`）。
fn clean_icon_path(raw: &str) -> Option<PathBuf> {
    let mut s = raw.trim();
    if let Some(rest) = s.strip_prefix('"') {
        // 引号包裹时，路径在下一个引号前结束；引号外的 `,0` 自然被丢掉。
        s = rest.split('"').next().unwrap_or(rest);
    } else if let Some((head, tail)) = s.rsplit_once(',') {
        if tail.trim().parse::<i32>().is_ok() {
            s = head;
        }
    }
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    Some(PathBuf::from(s))
}

/// `InstallLocation` 直接就是安装目录。
pub fn exe_from_install_location(location: &str) -> Option<PathBuf> {
    let dir = location.trim().trim_matches('"');
    if dir.is_empty() {
        return None;
    }
    Some(Path::new(dir).join(DOUBAO_WORK_EXE))
}

/// `UninstallString` 通常是卸载器路径；取第一个参数，再拼安装目录下的客户端。
///
/// 卸载器不一定和客户端同级（例如放在 `uninstall\` 子目录），所以这条只是线索之一，
/// 前面的 `DisplayIcon` 往往更准。
pub fn exe_from_uninstall_string(command: &str) -> Option<PathBuf> {
    let first = first_token(command)?;
    Path::new(first)
        .parent()
        .map(|dir| dir.join(DOUBAO_WORK_EXE))
}

/// 取命令行里的第一个 token：优先引号内容，否则按空白切。
fn first_token(command: &str) -> Option<&str> {
    let s = command.trim();
    if let Some(rest) = s.strip_prefix('"') {
        return rest.split('"').next().filter(|t| !t.trim().is_empty());
    }
    s.split_whitespace().next()
}

/// 常见安装目录兜底（便携安装、注册表没写全时用）。
///
/// `env` 注入进来是为了单测：跑测试的机器上并不需要真的装豆包。
pub fn common_dir_candidates_from(mut env: impl FnMut(&str) -> Option<String>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut push = |root_key: &str, sub: &[&str]| {
        let Some(root) = env(root_key) else { return };
        let root = root.trim();
        if root.is_empty() {
            return;
        }
        let mut p = PathBuf::from(root);
        for part in sub {
            p.push(part);
        }
        p.push(DOUBAO_WORK_EXE);
        out.push(p);
    };
    push("LOCALAPPDATA", &["Programs", "DoubaoWork"]);
    push("LOCALAPPDATA", &["DoubaoWork"]);
    push("PROGRAMFILES", &["DoubaoWork"]);
    push("PROGRAMFILES(X86)", &["DoubaoWork"]);
    push("PROGRAMDATA", &["DoubaoWork"]);
    out
}

/// 返回第一个真实存在的候选。单测直接喂临时目录验证「不存在就跳过」。
pub fn first_existing(candidates: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    candidates.into_iter().find(|p| p.is_file())
}

/// 查找豆包工作客户端；找不到返回 `None`。
pub fn find_doubao_work_exe() -> Option<PathBuf> {
    first_existing(doubao_candidates())
}

/// 所有候选路径：注册表线索在前（最准），常见目录兜底。
pub fn doubao_candidates() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let mut all = registry_candidates();
        all.extend(common_dir_candidates_from(|k| std::env::var(k).ok()));
        all
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// 扫描卸载注册表：HKCU/HKLM 的 64 位与 `WOW6432Node`（32 位）两个视图。
#[cfg(windows)]
fn registry_candidates() -> Vec<PathBuf> {
    use windows_registry::{CURRENT_USER, LOCAL_MACHINE};

    const ROOTS: [&str; 2] = [
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall",
        r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    ];

    let mut out = Vec::new();
    for base in [CURRENT_USER, LOCAL_MACHINE] {
        for root in ROOTS {
            let Ok(key) = base.open(root) else { continue };
            let Ok(subkeys) = key.keys() else { continue };
            for name in subkeys {
                let Ok(entry) = key.open(&name) else { continue };
                let display = entry.get_string("DisplayName").unwrap_or_default();
                if !is_doubao_entry(&display) {
                    continue;
                }
                if let Ok(v) = entry.get_string("InstallLocation") {
                    out.extend(exe_from_install_location(&v));
                }
                if let Ok(v) = entry.get_string("DisplayIcon") {
                    out.extend(exe_from_display_icon(&v));
                }
                if let Ok(v) = entry.get_string("UninstallString") {
                    out.extend(exe_from_uninstall_string(&v));
                }
            }
        }
    }
    out
}

/// 启动客户端。只拉起进程，不等待、不注入参数——签到仍由用户在客户端里点。
pub fn spawn_doubao_work(exe: &Path) -> std::io::Result<()> {
    std::process::Command::new(exe).spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_doubao_work_entries() {
        assert!(is_doubao_entry("豆包工作"));
        assert!(is_doubao_entry("Doubao Work"));
        assert!(is_doubao_entry("doubao"));
        assert!(!is_doubao_entry(""));
        assert!(!is_doubao_entry("  "));
        assert!(!is_doubao_entry("微信"));
    }

    #[test]
    fn derives_exe_from_display_icon() {
        assert_eq!(
            exe_from_display_icon(r#""D:\APP\DoubaoWork\DoubaoWork.exe",0"#),
            Some(PathBuf::from(r"D:\APP\DoubaoWork\DoubaoWork.exe"))
        );
        assert_eq!(
            exe_from_display_icon(r"D:\APP\DoubaoWork\DoubaoWork.exe,0"),
            Some(PathBuf::from(r"D:\APP\DoubaoWork\DoubaoWork.exe"))
        );
        // 图标在安装目录里时，回到父目录拼客户端名。
        assert_eq!(
            exe_from_display_icon(r" D:\APP\DoubaoWork\icon.ico "),
            Some(PathBuf::from(r"D:\APP\DoubaoWork\DoubaoWork.exe"))
        );
        assert_eq!(exe_from_display_icon("   "), None);
    }

    #[test]
    fn derives_exe_from_install_location_and_uninstall_string() {
        assert_eq!(
            exe_from_install_location(r" D:\APP\DoubaoWork\ "),
            Some(PathBuf::from(r"D:\APP\DoubaoWork\DoubaoWork.exe"))
        );
        assert_eq!(exe_from_install_location(""), None);
        assert_eq!(
            exe_from_uninstall_string(r#""D:\APP\DoubaoWork\uninst.exe" /S"#),
            Some(PathBuf::from(r"D:\APP\DoubaoWork\DoubaoWork.exe"))
        );
        // 无引号路径可含空格：只按空白切会错，所以带空格一律应加引号；
        // 这里验证无引号时取第一个 token，不会把 `/S` 当成路径。
        assert_eq!(
            exe_from_uninstall_string(r"D:\DoubaoWork\uninst.exe /S"),
            Some(PathBuf::from(r"D:\DoubaoWork\DoubaoWork.exe"))
        );
        assert_eq!(exe_from_uninstall_string("   "), None);
    }

    #[test]
    fn common_dirs_follow_environment() {
        let paths = common_dir_candidates_from(|k| match k {
            "LOCALAPPDATA" => Some(r"C:\Users\a\AppData\Local".into()),
            "PROGRAMFILES" => Some(r"C:\Program Files".into()),
            _ => None,
        });
        assert_eq!(paths.len(), 3, "只应生成环境里存在的根目录");
        assert_eq!(
            paths[0],
            PathBuf::from(r"C:\Users\a\AppData\Local\Programs\DoubaoWork\DoubaoWork.exe")
        );
        assert_eq!(
            paths[1],
            PathBuf::from(r"C:\Users\a\AppData\Local\DoubaoWork\DoubaoWork.exe")
        );
        assert_eq!(
            paths[2],
            PathBuf::from(r"C:\Program Files\DoubaoWork\DoubaoWork.exe")
        );
    }

    #[test]
    fn empty_environment_yields_no_candidates() {
        assert!(common_dir_candidates_from(|_| None).is_empty());
        assert!(common_dir_candidates_from(|_| Some("   ".into())).is_empty());
    }

    #[test]
    fn first_existing_skips_missing_paths() {
        let dir = std::env::temp_dir().join(format!("ph-doubao-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let real = dir.join(DOUBAO_WORK_EXE);
        std::fs::write(&real, b"stub").unwrap();

        let missing = dir.join("not-installed").join(DOUBAO_WORK_EXE);
        let found = first_existing(vec![missing, real.clone()]);
        assert_eq!(found.as_deref(), Some(real.as_path()));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn command_is_registered_and_module_declared() {
        let lib = include_str!("lib.rs");
        assert!(
            lib.contains("pub mod client_app;"),
            "lib.rs 需要声明 client_app 模块"
        );
        assert!(
            lib.contains("commands::open_client_checkin"),
            "open_client_checkin 必须注册到 invoke_handler"
        );
    }
}
