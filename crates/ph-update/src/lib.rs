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

/// 一次下载最多尝试次数（首次 + 两次重试）。
const DOWNLOAD_ATTEMPTS: u32 = 3;
/// 单次等待数据的最长时间：只要还在持续收到数据就不会超时。
const DOWNLOAD_READ_TIMEOUT: Duration = Duration::from_secs(60);
/// 重试前的退避时间（第 1 次失败等 500ms，第 2 次等 1s）。
const RETRY_BACKOFF: Duration = Duration::from_millis(500);

fn client_builder() -> reqwest::ClientBuilder {
    // reqwest 启用了 system-proxy：默认自动读取系统代理（加速器设置的系统代理）。
    reqwest::Client::builder().user_agent(concat!("PointHub-Updater/", env!("CARGO_PKG_VERSION")))
}

fn build_check_client() -> Result<reqwest::Client> {
    client_builder()
        .timeout(Duration::from_secs(25))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| Error::Network(format!("HTTP 客户端初始化失败：{e}")))
}

fn build_download_client() -> Result<reqwest::Client> {
    // 下载不设总超时：大文件走慢速代理可能超过 25 秒，只限制连接和单次读取等待。
    client_builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(DOWNLOAD_READ_TIMEOUT)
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
    let client = build_check_client()?;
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
/// 先写 `.part` 临时文件，全部校验通过后再改名；中途断线保留 `.part`，
/// 下次尝试用 HTTP Range 从断点续传（最多尝试 3 次），失败不会留下一个
/// 看起来可用的半截安装包。
pub async fn download_with_progress<F>(
    asset: &AssetInfo,
    dir: &Path,
    on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(u64, Option<u64>) + Send,
{
    let client = build_download_client()?;
    download_with_client(&client, asset, dir, on_progress).await
}

/// 可注入客户端的下载入口：测试用本地服务，不依赖外网。
async fn download_with_client<F>(
    client: &reqwest::Client,
    asset: &AssetInfo,
    dir: &Path,
    mut on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(u64, Option<u64>) + Send,
{
    std::fs::create_dir_all(dir)?;
    let path = dir.join(safe_file_name(&asset.name));
    let part = path.with_extension("part");
    let expect = asset.size.filter(|s| *s > 0);

    // 上次已经下完但没来得及改名：直接完成，不再重下。
    if let Some(expect) = expect {
        if std::fs::metadata(&part).is_ok_and(|m| m.is_file() && m.len() == expect) {
            if let Err(e) = std::fs::rename(&part, &path) {
                let _ = std::fs::remove_file(&part);
                return Err(e.into());
            }
            on_progress(expect, Some(expect));
            return Ok(path);
        }
    }

    for attempt in 1..=DOWNLOAD_ATTEMPTS {
        match download_attempt(client, asset, &part, &mut on_progress).await {
            Ok(()) => {
                if let Err(e) = std::fs::rename(&part, &path) {
                    let _ = std::fs::remove_file(&part);
                    return Err(e.into());
                }
                return Ok(path);
            }
            Err(AttemptError::Permanent(e)) => return Err(e),
            Err(AttemptError::Retryable(e)) => {
                if attempt == DOWNLOAD_ATTEMPTS {
                    return Err(e);
                }
                // 退避后再来：下一次会读取保留的 .part 并发 Range 续传。
                tokio::time::sleep(RETRY_BACKOFF * attempt).await;
            }
        }
    }
    unreachable!("DOWNLOAD_ATTEMPTS 至少为 1")
}

enum AttemptError {
    /// 网络中断、超时、大小不完整等，可以续传重试。
    Retryable(Error),
    /// 4xx、落盘失败等，重试也不会变好。
    Permanent(Error),
}

impl From<AttemptError> for Error {
    fn from(e: AttemptError) -> Self {
        match e {
            AttemptError::Retryable(e) | AttemptError::Permanent(e) => e,
        }
    }
}

async fn download_attempt<F>(
    client: &reqwest::Client,
    asset: &AssetInfo,
    part: &Path,
    on_progress: &mut F,
) -> std::result::Result<(), AttemptError>
where
    F: FnMut(u64, Option<u64>) + Send,
{
    use std::io::Write;

    let mut resume_from = std::fs::metadata(part)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .unwrap_or(0);
    if let Some(expect) = asset.size.filter(|s| *s > 0) {
        if resume_from > expect {
            let _ = std::fs::remove_file(part);
            resume_from = 0;
        }
    }

    let mut req = client.get(&asset.url);
    if resume_from > 0 {
        req = req.header(reqwest::header::RANGE, format!("bytes={resume_from}-"));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| AttemptError::Retryable(Error::Network(format!("下载安装包失败：{e}"))))?;
    let status = resp.status();

    if resume_from > 0 && status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
        // 本地 .part 和目标文件不匹配，丢掉重下（下一次为完整请求）。
        let _ = std::fs::remove_file(part);
        return Err(AttemptError::Retryable(Error::Network(
            "断点续传位置无效，正在重新下载".into(),
        )));
    }
    if !status.is_success() {
        let retryable = status.is_server_error()
            || status == reqwest::StatusCode::REQUEST_TIMEOUT
            || status == reqwest::StatusCode::TOO_MANY_REQUESTS;
        let err = Error::Network(format!("下载安装包失败：HTTP {}", status.as_u16()));
        return Err(if retryable {
            AttemptError::Retryable(err)
        } else {
            let _ = std::fs::remove_file(part);
            AttemptError::Permanent(err)
        });
    }

    let partial = status == reqwest::StatusCode::PARTIAL_CONTENT && resume_from > 0;
    if partial {
        let range_ok = resp
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| content_range_starts_at(v, resume_from));
        if !range_ok {
            let _ = std::fs::remove_file(part);
            return Err(AttemptError::Retryable(Error::Network(
                "断点续传响应范围不符，正在重新下载".into(),
            )));
        }
    }

    // 206 只追加剩余部分；200 说明服务端忽略了 Range，截断重写。
    let append = partial;
    let mut done = if append { resume_from } else { 0 };
    let expect = asset
        .size
        .filter(|s| *s > 0)
        .or_else(|| resp.content_length().map(|n| n + done));
    let file = if append {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(part)
    } else {
        std::fs::File::create(part)
    };
    let mut file = file.map_err(|e| AttemptError::Permanent(e.into()))?;
    on_progress(done, expect);

    let mut resp = resp;
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| AttemptError::Retryable(Error::Network(format!("下载安装包中断：{e}"))))?
    {
        if chunk.is_empty() {
            continue;
        }
        file.write_all(&chunk)
            .map_err(|e| AttemptError::Permanent(e.into()))?;
        done += chunk.len() as u64;
        on_progress(done, expect);
    }
    file.flush().map_err(|e| AttemptError::Permanent(e.into()))?;

    if done == 0 {
        return Err(AttemptError::Retryable(Error::Network(
            "下载到的安装包是空的".into(),
        )));
    }
    if let Some(expect) = expect {
        if done < expect {
            // 连接提前断开：保留 .part，下一次 Range 续传。
            return Err(AttemptError::Retryable(Error::Network(format!(
                "安装包不完整：应为 {expect} 字节，实际 {done} 字节"
            ))));
        }
        if done > expect {
            let _ = std::fs::remove_file(part);
            return Err(AttemptError::Permanent(Error::Network(format!(
                "安装包不完整：应为 {expect} 字节，实际 {done} 字节"
            ))));
        }
    }
    Ok(())
}

/// `Content-Range: bytes 100-199/200` 的起点是否等于 `start`。
fn content_range_starts_at(value: &str, start: u64) -> bool {
    value
        .trim()
        .strip_prefix("bytes ")
        .and_then(|v| v.split_once('-'))
        .and_then(|(s, _)| s.trim().parse::<u64>().ok())
        == Some(start)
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

    #[test]
    fn content_range_start_is_checked() {
        assert!(content_range_starts_at("bytes 5-10/11", 5));
        assert!(content_range_starts_at(" bytes 0-0/1 ", 0));
        assert!(!content_range_starts_at("bytes 4-10/11", 5));
        assert!(!content_range_starts_at("items 5-10/11", 5));
        assert!(!content_range_starts_at("", 5));
    }

    #[test]
    fn reqwest_enables_system_proxy_for_accelerators() {
        let root = include_str!("../../../Cargo.toml");
        assert!(
            root.contains("\"system-proxy\""),
            "reqwest 需要启用 system-proxy 才能走系统代理"
        );
    }

    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    struct TestServer {
        addr: SocketAddr,
        requests: Arc<Mutex<Vec<String>>>,
        stop: Arc<AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl TestServer {
        fn start<F>(responder: F) -> Self
        where
            F: Fn(usize, &str) -> Vec<u8> + Send + 'static,
        {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let addr = listener.local_addr().unwrap();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let requests_thread = Arc::clone(&requests);
            let stop_thread = Arc::clone(&stop);
            let handle = std::thread::spawn(move || {
                let mut index = 0usize;
                while !stop_thread.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            // Windows 上 accept 出来的 socket 可能继承监听 socket 的非阻塞状态，
                            // 不切回阻塞会让 read 在请求到达前就返回 WouldBlock，请求变成空串。
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                            let mut buf = Vec::new();
                            let mut chunk = [0u8; 1024];
                            loop {
                                match stream.read(&mut chunk) {
                                    Ok(0) => break,
                                    Ok(n) => {
                                        buf.extend_from_slice(&chunk[..n]);
                                        if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                                            break;
                                        }
                                    }
                                    Err(_) => break,
                                }
                            }
                            let req = String::from_utf8_lossy(&buf).to_string();
                            requests_thread.lock().unwrap().push(req.clone());
                            let response = responder(index, &req);
                            let _ = stream.write_all(&response);
                            let _ = stream.flush();
                            index += 1;
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                addr,
                requests,
                stop,
                handle: Some(handle),
            }
        }

        fn url(&self, path: &str) -> String {
            format!("http://{}{}", self.addr, path)
        }

        fn requests(&self) -> Vec<String> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }

    fn local_client() -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(8))
            .build()
            .unwrap()
    }

    fn download_asset(url: String, size: u64) -> AssetInfo {
        AssetInfo {
            name: "PointHub-v-test-x64-setup.exe".into(),
            url,
            size: Some(size),
        }
    }

    fn temp_download_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ph-update-dl-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn http_ok(body: &[u8]) -> Vec<u8> {
        let mut out =
            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())
                .into_bytes();
        out.extend_from_slice(body);
        out
    }

    fn has_range_from(req: &str, start: u64) -> bool {
        req.to_ascii_lowercase()
            .contains(&format!("range: bytes={start}-"))
    }

    #[tokio::test]
    async fn download_resumes_from_existing_part() {
        let full = b"hello world"; // 11 bytes
        let server = TestServer::start(|_, req| {
            assert!(has_range_from(req, 5), "应从第 5 字节续传：{req}");
            let mut out = b"HTTP/1.1 206 Partial Content\r\nContent-Length: 6\r\nContent-Range: bytes 5-10/11\r\nConnection: close\r\n\r\n".to_vec();
            out.extend_from_slice(b" world");
            out
        });
        let dir = temp_download_dir("resume-part");
        std::fs::write(dir.join("PointHub-v-test-x64-setup.part"), b"hello").unwrap();

        let mut progress = Vec::new();
        let path = download_with_client(
            &local_client(),
            &download_asset(server.url("/setup.exe"), full.len() as u64),
            &dir,
            |done, total| progress.push((done, total)),
        )
        .await
        .unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), full);
        assert!(!dir.join("PointHub-v-test-x64-setup.part").exists());
        assert_eq!(progress.last(), Some(&(full.len() as u64, Some(full.len() as u64))));
        assert_eq!(server.requests().len(), 1);
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn download_retries_interrupted_stream_with_range() {
        let full = b"hello world"; // 11 bytes
        let server = TestServer::start(|index, req| {
            if index == 0 {
                let mut out =
                    b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n".to_vec();
                out.extend_from_slice(b"hello");
                out
            } else {
                assert!(has_range_from(req, 5), "第二次应从第 5 字节续传：{req}");
                let mut out = b"HTTP/1.1 206 Partial Content\r\nContent-Length: 6\r\nContent-Range: bytes 5-10/11\r\nConnection: close\r\n\r\n".to_vec();
                out.extend_from_slice(b" world");
                out
            }
        });
        let dir = temp_download_dir("retry-resume");

        let mut progress = Vec::new();
        let path = download_with_client(
            &local_client(),
            &download_asset(server.url("/setup.exe"), full.len() as u64),
            &dir,
            |done, total| progress.push((done, total)),
        )
        .await
        .unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), full);
        let requests = server.requests();
        assert_eq!(requests.len(), 2, "第一次断线后应重试一次");
        assert!(has_range_from(&requests[0], 0) == false);
        assert!(progress.iter().any(|(done, _)| *done == 5));
        assert_eq!(progress.last(), Some(&(full.len() as u64, Some(full.len() as u64))));
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn download_restarts_when_server_ignores_range() {
        let full = b"fresh-content";
        let server = TestServer::start(|_, req| {
            assert!(has_range_from(req, 3), "应先尝试续传：{req}");
            http_ok(full)
        });
        let dir = temp_download_dir("ignore-range");
        let part = dir.join("PointHub-v-test-x64-setup.part");
        std::fs::write(&part, b"old").unwrap();

        let mut progress = Vec::new();
        let path = download_with_client(
            &local_client(),
            &download_asset(server.url("/setup.exe"), full.len() as u64),
            &dir,
            |done, total| progress.push((done, total)),
        )
        .await
        .unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), full);
        assert!(!part.exists());
        assert_eq!(progress.last(), Some(&(full.len() as u64, Some(full.len() as u64))));
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn download_retries_transient_http_error() {
        let full = b"ok";
        let server = TestServer::start(|index, _| {
            if index == 0 {
                b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_vec()
            } else {
                http_ok(full)
            }
        });
        let dir = temp_download_dir("retry-429");

        let path = download_with_client(
            &local_client(),
            &download_asset(server.url("/setup.exe"), full.len() as u64),
            &dir,
            |_, _| {},
        )
        .await
        .unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), full);
        assert_eq!(server.requests().len(), 2);
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn download_does_not_retry_permanent_http_error() {
        let server = TestServer::start(|_, _| {
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
        });
        let dir = temp_download_dir("no-retry-404");

        let err = download_with_client(
            &local_client(),
            &download_asset(server.url("/missing.exe"), 10),
            &dir,
            |_, _| {},
        )
        .await
        .unwrap_err();

        assert!(err.to_string().contains("HTTP 404"), "{err}");
        assert_eq!(server.requests().len(), 1, "404 不应重试");
        std::fs::remove_dir_all(dir).ok();
    }
}
