//! 自动更新：查询 GitHub Releases、比较版本、下载安装包。
//!
//! 这里只做「查 + 下」，**不做静默自替换**：
//! - Windows 下载 NSIS 安装包后交给系统安装（安装器负责覆盖旧文件）；
//! - 安卓下载 APK 到应用私有目录，再交给系统安装器（FileProvider + Intent），
//!   安装确认仍由用户在系统界面完成。
//!
//! 更新源可配置：默认直连 GitHub；国内慢时在设置里填镜像前缀，
//! 前缀会拼在完整 GitHub 地址前面，查询与下载走同一条规则。

use ph_core::{Error, Result, UpdateSettings, UpdateSource};
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 仓库的 Releases API。
pub const RELEASES_API: &str = "https://api.github.com/repos/Yi-One1/PointHub/releases/latest";
/// 仓库的 Releases 页面（手动下载兜底）。
pub const RELEASES_PAGE: &str = "https://github.com/Yi-One1/PointHub/releases/latest";

/// 当前平台该拿哪种安装包。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Windows,
    Android,
}

/// 产物名里的架构标记，与 `scripts/build-windows.ps1` 的推导规则一致：
/// x86_64 → `x64`，aarch64 → `arm64`。其它架构返回编译器自己的名字，
/// 匹配不到资产就当作「没有更新」，绝不装错包。
pub fn arch() -> &'static str {
    #[cfg(target_arch = "x86_64")]
    {
        "x64"
    }
    #[cfg(target_arch = "aarch64")]
    {
        "arm64"
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        std::env::consts::ARCH
    }
}

/// 当前平台要匹配的资产名后缀：`-x64-setup.exe` / `-arm64.apk`。
fn asset_suffix(target: Target) -> String {
    match target {
        Target::Windows => format!("-{}-setup.exe", arch()),
        Target::Android => format!("-{}.apk", arch()),
    }
}

/// 资产名是不是安装包（新命名 `…-setup.exe`）。
///
/// 便携版是 zip，不能自己替换自己；只有 setup 才走静默覆盖。
/// 一次性发出的旧名 `…_Setup.exe` 只给旧版更新器用，这里刻意不认。
pub fn is_setup_asset(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with("-setup.exe")
}

impl Target {
    /// 编译期确定，不做运行期判断：Windows 包里永远不会有 Android 分支。
    pub fn current() -> Self {
        #[cfg(target_os = "android")]
        {
            Target::Android
        }
        #[cfg(not(target_os = "android"))]
        {
            Target::Windows
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AssetInfo {
    pub name: String,
    /// 已套用镜像前缀的下载地址。
    pub url: String,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReleaseInfo {
    /// 归一化后的版本号（去掉 `v` 前缀）。
    pub version: String,
    pub notes: String,
    pub page_url: String,
    pub published_at: Option<String>,
    /// 当前平台的安装包；该版本没上传时为空。
    pub asset: Option<AssetInfo>,
}

/// 把 GitHub 地址套上镜像前缀。镜像为空时原样返回。
pub fn proxied(s: &UpdateSettings, url: &str) -> String {
    if s.source != UpdateSource::Mirror {
        return url.to_string();
    }
    let prefix = s.mirror.trim();
    if prefix.is_empty() {
        return url.to_string();
    }
    format!("{}/{}", prefix.trim_end_matches('/'), url)
}

pub fn api_url(s: &UpdateSettings) -> String {
    proxied(s, RELEASES_API)
}

pub fn releases_page(s: &UpdateSettings) -> String {
    proxied(s, RELEASES_PAGE)
}

/// `v0.5.0` / `0.5.0-beta.1` → `0.5.0`。
pub fn normalize_version(tag: &str) -> String {
    let t = tag.trim().trim_start_matches(['v', 'V']);
    t.split(['-', '+']).next().unwrap_or("").trim().to_string()
}

fn version_parts(v: &str) -> Option<Vec<u64>> {
    let core = normalize_version(v);
    if core.is_empty() {
        return None;
    }
    core.split('.').map(|p| p.parse::<u64>().ok()).collect()
}

/// `latest` 是否比 `current` 新。任一侧解析不了就当作「不是更新」，
/// 宁可漏一次提示，也不要把用户引去装一个更旧的包。
pub fn is_newer(current: &str, latest: &str) -> bool {
    match (version_parts(current), version_parts(latest)) {
        (Some(cur), Some(new)) => new > cur,
        _ => false,
    }
}

/// 从 GitHub 的 release JSON 里取版本、说明和当前平台的安装包。
pub fn parse_release(body: &Value, s: &UpdateSettings, target: Target) -> Result<ReleaseInfo> {
    let tag = body
        .get("tag_name")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Format("发布信息里没有 tag_name".into()))?;
    let version = normalize_version(tag);
    if version.is_empty() {
        return Err(Error::Format("发布信息的版本号为空".into()));
    }

    let page_url = proxied(
        s,
        body.get("html_url")
            .and_then(Value::as_str)
            .unwrap_or(RELEASES_PAGE),
    );
    let notes = body
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let published_at = body
        .get("published_at")
        .and_then(Value::as_str)
        .map(str::to_string);

    let assets = body
        .get("assets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let asset = pick_asset(&assets, target).map(|(name, url, size)| AssetInfo {
        name,
        url: proxied(s, &url),
        size,
    });

    Ok(ReleaseInfo {
        version,
        notes,
        page_url,
        published_at,
        asset,
    })
}

/// 在资产列表里挑出当前平台、当前架构该下载的那一个。
///
/// 只认新命名：`PointHub-v<版本>-<架构>-setup.exe` / `…-<架构>.apk`。
/// 便携包是 zip、旧名安装包是给旧版更新器的一次性兼容文件，都不在这里匹配。
fn pick_asset(assets: &[Value], target: Target) -> Option<(String, String, Option<u64>)> {
    let suffix = asset_suffix(target);
    assets.iter().find_map(|a| {
        let name = a.get("name").and_then(Value::as_str)?;
        if !name.to_ascii_lowercase().ends_with(&suffix) {
            return None;
        }
        let url = a
            .get("browser_download_url")
            .and_then(Value::as_str)?
            .to_string();
        let size = a.get("size").and_then(Value::as_u64);
        Some((name.to_string(), url, size))
    })
}

fn build_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(concat!("PointHub-Updater/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(25))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| Error::Network(format!("HTTP 客户端初始化失败：{e}")))
}

/// 查最近的发布；返回 `Some` 表示确实有更新。
pub async fn check(current: &str, s: &UpdateSettings) -> Result<Option<ReleaseInfo>> {
    check_for(current, s, Target::current()).await
}

/// 指定平台版本的 `check`，测试与桌面端显式调用时用。
pub async fn check_for(
    current: &str,
    s: &UpdateSettings,
    target: Target,
) -> Result<Option<ReleaseInfo>> {
    let client = build_client()?;
    let resp = client
        .get(api_url(s))
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?;

    let status = resp.status();
    if !status.is_success() {
        let msg = match status.as_u16() {
            403 => "更新源拒绝访问（可能是请求太频繁），稍后再试".to_string(),
            404 => "更新源里还没有发布记录".to_string(),
            c => format!("更新源返回 HTTP {c}"),
        };
        return Err(Error::Upstream(msg));
    }

    let body: Value = resp.json().await?;
    let release = parse_release(&body, s, target)?;
    Ok(if is_newer(current, &release.version) {
        Some(release)
    } else {
        None
    })
}

/// 上一次已经下载好的安装包；大小对得上才复用。
///
/// 安卓去系统设置开「安装未知应用」再回来时，不必重新走一遍网络。
pub fn cached(asset: &AssetInfo, dir: &Path) -> Option<PathBuf> {
    let path = dir.join(safe_file_name(&asset.name));
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() == 0 {
        return None;
    }
    if let Some(expect) = asset.size {
        if expect > 0 && meta.len() != expect {
            return None;
        }
    }
    Some(path)
}

/// 下载进度百分比（0–100）。总量未知或为 0 时返回 `None`，
/// 界面据此显示不确定进度，而不是假装走了 0%。
pub fn percent(done: u64, total: Option<u64>) -> Option<u8> {
    let total = total.filter(|t| *t > 0)?;
    Some(((done.min(total) as u128 * 100) / total as u128) as u8)
}

/// 下载安装包到 `dir`，返回落盘路径。大小对不上视为下载不完整。
pub async fn download(asset: &AssetInfo, dir: &Path) -> Result<PathBuf> {
    download_with_progress(asset, dir, |_, _| {}).await
}

/// 带进度的下载：每收到一块就回调 `(已下载字节, 总量)`。
///
/// 先写 `.part` 临时文件，大小校验通过后再改名；中途失败不会留下一个
/// 看起来可用的半截安装包。
pub async fn download_with_progress<F>(
    asset: &AssetInfo,
    dir: &Path,
    mut on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(u64, Option<u64>) + Send,
{
    std::fs::create_dir_all(dir)?;
    let client = build_client()?;
    let resp = client.get(&asset.url).send().await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(Error::Network(format!(
            "下载安装包失败：HTTP {}",
            status.as_u16()
        )));
    }

    let path = dir.join(safe_file_name(&asset.name));
    let part = path.with_extension("part");
    if let Err(e) = write_stream(resp, &part, asset.size, &mut on_progress).await {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&part, &path) {
        let _ = std::fs::remove_file(&part);
        return Err(e.into());
    }
    Ok(path)
}

async fn write_stream<F>(
    mut resp: reqwest::Response,
    part: &Path,
    expect: Option<u64>,
    on_progress: &mut F,
) -> Result<u64>
where
    F: FnMut(u64, Option<u64>) + Send,
{
    use std::io::Write;

    let mut file = std::fs::File::create(part)?;
    let mut done: u64 = 0;
    while let Some(chunk) = resp.chunk().await? {
        if chunk.is_empty() {
            continue;
        }
        file.write_all(&chunk)?;
        done += chunk.len() as u64;
        on_progress(done, expect);
    }
    file.flush()?;
    if done == 0 {
        return Err(Error::Network("下载到的安装包是空的".into()));
    }
    if let Some(expect) = expect {
        if expect > 0 && done != expect {
            return Err(Error::Network(format!(
                "安装包不完整：应为 {expect} 字节，实际 {done} 字节"
            )));
        }
    }
    Ok(done)
}

/// 资产名来自网络，落盘前只保留最后一段，避免路径穿越。
fn safe_file_name(name: &str) -> String {
    let base = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if base.is_empty() || base == "." || base == ".." {
        "update.bin".to_string()
    } else {
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn github() -> UpdateSettings {
        UpdateSettings::default()
    }

    fn mirror() -> UpdateSettings {
        UpdateSettings {
            source: UpdateSource::Mirror,
            mirror: "https://ghfast.top/".into(),
            ..UpdateSettings::default()
        }
    }

    #[test]
    fn version_comparison() {
        assert!(is_newer("0.4.2", "0.4.3"));
        assert!(is_newer("0.4.2", "0.5.0"));
        assert!(is_newer("0.9.9", "0.10.0"));
        assert!(!is_newer("0.4.2", "v0.4.2"));
        assert!(!is_newer("0.5.0", "0.4.9"));
        // 解析不了时不当成更新，避免把用户引去装更旧的包
        assert!(!is_newer("0.4.2", "nightly"));
        assert!(!is_newer("nightly", "0.5.0"));
    }

    #[test]
    fn version_normalization() {
        assert_eq!(normalize_version("v0.5.0"), "0.5.0");
        assert_eq!(normalize_version(" 0.5.0 "), "0.5.0");
        assert_eq!(normalize_version("0.5.0-beta.1"), "0.5.0");
    }

    #[test]
    fn mirror_prefix_applies_to_api_and_assets() {
        let g = github();
        assert_eq!(api_url(&g), RELEASES_API);
        assert_eq!(releases_page(&g), RELEASES_PAGE);
        assert_eq!(
            api_url(&mirror()),
            format!("https://ghfast.top/{RELEASES_API}")
        );

        let body = json!({
            "tag_name": "v0.5.0",
            "html_url": "https://github.com/Yi-One1/PointHub/releases/tag/v0.5.0",
            "assets": [
                {"name": format!("PointHub-v0.5.0-{}-setup.exe", arch()), "browser_download_url": "https://github.com/a/setup.exe", "size": 10}
            ]
        });
        let r = parse_release(&body, &mirror(), Target::Windows).unwrap();
        assert_eq!(
            r.asset.unwrap().url,
            "https://ghfast.top/https://github.com/a/setup.exe"
        );
    }

    /// 测试里用的「另一种架构」，保证与当前构建架构不同。
    fn other_arch() -> &'static str {
        if arch() == "x64" {
            "arm64"
        } else {
            "x64"
        }
    }

    #[test]
    fn windows_picks_current_arch_setup_only() {
        let cur = arch();
        let other = other_arch();
        let body = json!({
            "tag_name": "v0.28.0",
            "assets": [
                {"name": format!("PointHub-v0.28.0-{cur}-portable.zip"), "browser_download_url": "https://github.com/a/portable.zip"},
                {"name": format!("PointHub-v0.28.0-{other}-setup.exe"), "browser_download_url": "https://github.com/a/other.exe"},
                {"name": "PointHub_v0.28.0_Setup.exe", "browser_download_url": "https://github.com/a/legacy.exe"},
                {"name": format!("PointHub-v0.28.0-{cur}-setup.exe"), "browser_download_url": "https://github.com/a/setup.exe", "size": 456}
            ]
        });
        let r = parse_release(&body, &github(), Target::Windows).unwrap();
        let asset = r.asset.expect("应选中安装包");
        assert_eq!(asset.name, format!("PointHub-v0.28.0-{cur}-setup.exe"));
        assert_eq!(asset.size, Some(456));
    }

    #[test]
    fn windows_without_setup_has_no_asset() {
        // 便携版是 zip，不能自己替换自己：没有 setup 就当没有更新包。
        let body = json!({
            "tag_name": "v0.28.0",
            "assets": [
                {"name": format!("PointHub-v0.28.0-{}-portable.zip", arch()), "browser_download_url": "https://github.com/a/portable.zip"}
            ]
        });
        let r = parse_release(&body, &github(), Target::Windows).unwrap();
        assert!(r.asset.is_none());
    }

    #[test]
    fn android_picks_current_arch_apk() {
        let cur = arch();
        let other = other_arch();
        let body = json!({
            "tag_name": "v0.28.0",
            "assets": [
                {"name": format!("PointHub-v0.28.0-{other}.apk"), "browser_download_url": "https://github.com/a/other.apk"},
                {"name": format!("PointHub-v0.28.0-{cur}-debug.apk"), "browser_download_url": "https://github.com/a/debug.apk"},
                {"name": format!("PointHub-v0.28.0-{cur}.apk"), "browser_download_url": "https://github.com/a/app.apk", "size": 7400000}
            ]
        });
        let r = parse_release(&body, &github(), Target::Android).unwrap();
        let asset = r.asset.expect("应选到正式 APK");
        assert_eq!(asset.name, format!("PointHub-v0.28.0-{cur}.apk"));
        assert_eq!(asset.size, Some(7_400_000));
    }

    #[test]
    fn setup_asset_only_matches_new_name() {
        assert!(is_setup_asset("PointHub-v0.28.0-x64-setup.exe"));
        assert!(is_setup_asset("积分枢纽PointHub-v0.28.0-x64-Setup.EXE"));
        // 一次性旧名只服务旧版更新器，新版不认。
        assert!(!is_setup_asset("PointHub_v0.28.0_Setup.exe"));
        assert!(!is_setup_asset("PointHub-v0.28.0-x64-portable.zip"));
    }

    #[test]
    fn release_without_platform_asset_is_ok() {
        let body = json!({"tag_name": "v0.5.0", "assets": []});
        let r = parse_release(&body, &github(), Target::Windows).unwrap();
        assert_eq!(r.version, "0.5.0");
        assert!(r.asset.is_none());
    }

    #[test]
    fn asset_name_cannot_escape_directory() {
        assert_eq!(safe_file_name("../../evil.exe"), "evil.exe");
        assert_eq!(safe_file_name(".."), "update.bin");
        assert_eq!(safe_file_name("C:\\Windows\\x.exe"), "x.exe");
    }

    #[test]
    fn cached_only_reuses_complete_file() {
        let dir = std::env::temp_dir().join(format!("ph-update-cache-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("PointHub.apk");
        std::fs::write(&path, b"abc").unwrap();

        let complete = AssetInfo {
            name: "PointHub.apk".into(),
            url: String::new(),
            size: Some(3),
        };
        assert_eq!(cached(&complete, &dir), Some(path.clone()));

        // 大小对不上（下载被截断）时不能复用
        let truncated = AssetInfo {
            size: Some(4),
            ..complete.clone()
        };
        assert_eq!(cached(&truncated, &dir), None);

        let missing = AssetInfo {
            name: "other.apk".into(),
            url: String::new(),
            size: None,
        };
        assert_eq!(cached(&missing, &dir), None);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn download_progress_percent() {
        assert_eq!(percent(0, Some(100)), Some(0));
        assert_eq!(percent(50, Some(100)), Some(50));
        assert_eq!(percent(100, Some(100)), Some(100));
        // 下载超出声明大小时不显示超过 100%
        assert_eq!(percent(150, Some(100)), Some(100));
        // 总量未知或为 0：交给界面显示不确定进度
        assert_eq!(percent(10, None), None);
        assert_eq!(percent(10, Some(0)), None);
        // 大文件也不溢出
        assert_eq!(percent(u64::MAX, Some(u64::MAX)), Some(100));
    }
}
