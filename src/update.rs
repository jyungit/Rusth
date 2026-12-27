//! On-demand GitHub release metadata only. The browser handles all downloads.
use semver::Version;
use serde::Deserialize;
use std::{path::Path, time::Duration};
use windows::{
    core::h,
    Foundation::Uri,
    Storage::Streams::{Buffer, DataReader, InputStreamOptions},
    Web::Http::{
        Filters::{
            HttpBaseProtocolFilter, HttpCacheReadBehavior, HttpCacheWriteBehavior,
            HttpCookieUsageBehavior,
        },
        HttpClient, HttpCompletionOption,
    },
};

const RELEASES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases");
pub const LATEST: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest");
const INSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Rusth";

#[derive(Debug, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Idle,
    Checking,
    Current,
    Available(Version, Package),
    Failed(&'static str),
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Package {
    Installer,
    Portable,
    Unknown,
}

impl Package {
    fn detect() -> Self {
        let Ok(exe) = std::env::current_exe() else {
            return Self::Unknown;
        };
        let Some(dir) = exe.parent() else {
            return Self::Unknown;
        };
        let installed = windows_registry::CURRENT_USER
            .open(INSTALL_KEY)
            .and_then(|key| key.get_string("InstallLocation"))
            .ok();
        Self::classify(dir, installed.as_deref().map(Path::new))
    }

    fn classify(dir: &Path, installed: Option<&Path>) -> Self {
        let registered = installed.is_some_and(|path| {
            path == dir || path.as_os_str().eq_ignore_ascii_case(dir.as_os_str())
        });
        let uninstaller = dir.join("Uninstall.exe").is_file();
        if registered && uninstaller {
            Self::Installer
        } else if !registered
            && !uninstaller
            && [
                "rusth-mcp.exe",
                "usage.md",
                "LICENSE",
                "THIRD-PARTY-NOTICES.txt",
            ]
            .iter()
            .all(|file| dir.join(file).is_file())
        {
            Self::Portable
        } else {
            Self::Unknown
        }
    }

    fn filename(self, version: &Version) -> Option<String> {
        let suffix = match self {
            Self::Installer => "-Setup.exe",
            Self::Portable => ".zip",
            Self::Unknown => return None,
        };
        Some(format!("Rusth-{version}-windows-x64{suffix}"))
    }

    pub fn url(self, version: &Version) -> String {
        match self.filename(version) {
            Some(file) => format!("{RELEASES}/download/v{version}/{file}"),
            None => release_url(version),
        }
    }
}

pub fn release_url(version: &Version) -> String {
    format!("{RELEASES}/tag/v{version}")
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
    browser_download_url: String,
}

fn parse(bytes: &[u8], current: &Version) -> Status {
    const INVALID: Status = Status::Failed("无法确认正式版信息");
    let Ok(release) = serde_json::from_slice::<Release>(bytes) else {
        return INVALID;
    };
    let Some(version) = release
        .tag_name
        .strip_prefix('v')
        .and_then(|v| Version::parse(v).ok())
    else {
        return INVALID;
    };
    if release.draft
        || release.prerelease
        || !version.pre.is_empty()
        || !version.build.is_empty()
        || [version.major, version.minor, version.patch]
            .into_iter()
            .any(|n| n > 99_999_999)
    {
        return INVALID;
    }
    if &version <= current {
        return Status::Current;
    }

    // Match the release workflow and website. Never open a URL supplied by the response.
    let files = [
        Package::Installer.filename(&version).unwrap(),
        Package::Portable.filename(&version).unwrap(),
        "SHA256SUMS.txt".to_owned(),
    ];
    for file in files {
        let url = format!("{RELEASES}/download/v{version}/{file}");
        if !release.assets.iter().any(|a| {
            a.name == file && a.state == "uploaded" && a.size > 0 && a.browser_download_url == url
        }) {
            return Status::Failed("新版发布文件不完整");
        }
    }
    Status::Available(version, Package::detect())
}

fn client() -> windows::core::Result<HttpClient> {
    let filter = HttpBaseProtocolFilter::new()?;
    filter.SetAllowAutoRedirect(false)?;
    filter.SetAllowUI(false)?;
    filter.SetCookieUsageBehavior(HttpCookieUsageBehavior::NoCookies)?;
    let cache = filter.CacheControl()?;
    cache.SetReadBehavior(HttpCacheReadBehavior::NoCache)?;
    cache.SetWriteBehavior(HttpCacheWriteBehavior::NoCache)?;
    let client = HttpClient::Create(&filter)?;
    let headers = client.DefaultRequestHeaders()?;
    headers.Append(h!("User-Agent"), h!("Rusth"))?;
    headers.Append(h!("Accept"), h!("application/vnd.github+json"))?;
    Ok(client)
}

async fn fetch(client: &HttpClient) -> windows::core::Result<Status> {
    let uri = Uri::CreateUri(h!(
        "https://api.github.com/repos/jyungit/Rusth/releases/latest"
    ))?;
    let response = client
        .GetWithOptionAsync(&uri, HttpCompletionOption::ResponseHeadersRead)?
        .await?;
    match response.StatusCode()?.0 {
        200 => (),
        403 | 429 => return Ok(Status::Failed("GitHub 暂时限制访问，请稍后重试")),
        _ => return Ok(Status::Failed("暂时无法获取发布信息")),
    }
    const LIMIT: u32 = 256 * 1024;
    let read = {
        let open = response.Content()?.ReadAsInputStreamAsync()?;
        let stream = open.await?;
        stream.ReadAsync(
            &Buffer::Create(LIMIT + 1)?,
            LIMIT + 1,
            InputStreamOptions::None,
        )?
    };
    let data = read.await?;
    let len = data.Length()?;
    if len > LIMIT {
        return Ok(Status::Failed("发布信息超出大小限制"));
    }
    let mut bytes = vec![0; len as usize];
    DataReader::FromBuffer(&data)?.ReadBytes(&mut bytes)?;
    let current = Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo package version");
    Ok(parse(&bytes, &current))
}

pub async fn check() -> Status {
    const OFFLINE: Status = Status::Failed("无法连接 GitHub，请检查网络");
    let Ok(client) = client() else { return OFFLINE };
    let result = tokio::time::timeout(Duration::from_secs(5), fetch(&client)).await;
    let _ = client.Close();
    match result {
        Ok(Ok(status)) => status,
        Ok(Err(_)) => OFFLINE,
        Err(_) => Status::Failed("连接 GitHub 超时"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn release() -> Value {
        let assets = ["Rusth-0.3.12-windows-x64-Setup.exe", "Rusth-0.3.12-windows-x64.zip", "SHA256SUMS.txt"]
            .map(|name| json!({
                "name": name, "size": 100, "state": "uploaded",
                "browser_download_url": format!("https://github.com/jyungit/Rusth/releases/download/v0.3.12/{name}"),
            }));
        json!({"tag_name": "v0.3.12", "draft": false, "prerelease": false, "assets": assets})
    }

    #[test]
    fn compares_versions_numerically_without_downgrades() {
        let bytes = release().to_string();
        let check = |patch| parse(bytes.as_bytes(), &Version::new(0, 3, patch));
        assert!(matches!(check(9), Status::Available(v, _) if v == Version::new(0, 3, 12)));
        assert_eq!(check(12), Status::Current);
        assert_eq!(check(13), Status::Current);
    }

    #[test]
    fn rejects_bad_metadata_and_unpublished_versions() {
        let current = Version::new(0, 3, 12);
        assert!(matches!(parse(b"not JSON", &current), Status::Failed(_)));
        for (field, value) in [
            ("draft", json!(true)),
            ("prerelease", json!(true)),
            ("tag_name", json!("v0.3.12-beta.1")),
            ("tag_name", json!("v0.3.12+build")),
            ("tag_name", json!("0.3.12")),
            ("tag_name", json!("v0.3.12/other")),
        ] {
            let mut r = release();
            r[field] = value;
            assert!(matches!(
                parse(r.to_string().as_bytes(), &current),
                Status::Failed(_)
            ));
        }
    }

    #[test]
    fn requires_complete_packages_from_this_release() {
        let current = Version::new(0, 3, 9);
        for index in 0..3 {
            let mut r = release();
            r["assets"].as_array_mut().unwrap().remove(index);
            assert!(matches!(
                parse(r.to_string().as_bytes(), &current),
                Status::Failed(_)
            ));
        }
        for (field, value) in [
            ("size", json!(0)),
            ("state", json!("new")),
            (
                "browser_download_url",
                json!("https://example.org/setup.exe"),
            ),
        ] {
            let mut r = release();
            r["assets"][0][field] = value;
            assert!(matches!(
                parse(r.to_string().as_bytes(), &current),
                Status::Failed(_)
            ));
        }
    }

    #[test]
    fn distinguishes_portable_installed_and_ambiguous_copies() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let version = Version::new(0, 3, 12);
        let unknown = Package::classify(dir, None);
        assert_eq!(unknown, Package::Unknown);
        assert_eq!(unknown.url(&version), release_url(&version));
        for name in [
            "rusth-mcp.exe",
            "usage.md",
            "LICENSE",
            "THIRD-PARTY-NOTICES.txt",
        ] {
            std::fs::File::create(dir.join(name)).unwrap();
        }
        assert_eq!(Package::classify(dir, dir.parent()), Package::Portable);
        assert_eq!(Package::classify(dir, Some(dir)), Package::Unknown);
        std::fs::File::create(dir.join("Uninstall.exe")).unwrap();
        assert_eq!(Package::classify(dir, Some(dir)), Package::Installer);
        assert_eq!(Package::classify(dir, None), Package::Unknown);
        let files = release()["assets"].clone();
        assert_eq!(
            Package::Installer.url(&version),
            files[0]["browser_download_url"]
        );
        assert_eq!(
            Package::Portable.url(&version),
            files[1]["browser_download_url"]
        );
    }

    #[tokio::test]
    #[ignore = "contacts the public GitHub Releases API"]
    async fn live_release() {
        let status = tokio::spawn(check()).await.unwrap();
        assert!(
            matches!(status, Status::Current | Status::Available(..)),
            "{status:?}"
        );
    }
}
