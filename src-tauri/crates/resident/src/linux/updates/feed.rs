use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use reqwest::{Client, Url};
use semver::Version;
use serde::Deserialize;

use super::{CheckError, Release, release_url, truncate_notes, version};

const CHANNEL: &str = "latest-linux.yml";
const MAX_FEED_BYTES: usize = 256 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy)]
pub enum Format {
    AppImage,
    Deb,
}

pub struct Installation {
    pub executable: PathBuf,
    pub source: Source,
}

impl Installation {
    pub fn detect(binary: &Path, appimage: Option<PathBuf>) -> Option<Self> {
        if !cfg!(target_arch = "x86_64")
            || std::env::var_os("SNAP").is_some()
            || std::env::var_os("FLATPAK_ID").is_some()
        {
            return None;
        }
        let resources = binary.parent()?.join("resources");
        let (executable, format) = match appimage {
            Some(path) if path.is_absolute() => (path, Format::AppImage),
            None if read_text(&resources.join("package-type"))?.trim() == "deb" => (binary.to_owned(), Format::Deb),
            _ => return None,
        };
        let installed = version(read_text(&resources.join("resident-version"))?.trim())?;
        let provider = serde_saphyr::from_str(&read_text(&resources.join("app-update.yml"))?).ok()?;
        Some(Self { executable, source: Source::new(provider, installed, format)? })
    }
}

fn read_text(path: &Path) -> Option<String> {
    let mut text = String::new();
    std::fs::File::open(path).ok()?.take(4097).read_to_string(&mut text).ok()?;
    (text.len() <= 4096).then_some(text)
}

#[derive(Deserialize)]
#[serde(tag = "provider", rename_all = "lowercase")]
enum Provider {
    Github { owner: String, repo: String },
    Generic { url: String },
}

impl Provider {
    fn feed(self) -> Option<Url> {
        let mut base = match self {
            Self::Github { owner, repo } if owner == "nathanmota-dev" && repo == "life-board" => {
                Url::parse("https://github.com/nathanmota-dev/life-board/releases/latest/download/").ok()?
            }
            Self::Generic { url } => Url::parse(&url).ok().filter(|url| url.scheme() == "https")?,
            _ => return None,
        };
        // Generic test packages use the same packaged feed as electron-updater.
        let mut segments = base.path_segments_mut().ok()?;
        segments.pop_if_empty().push(CHANNEL);
        drop(segments);
        Some(base)
    }
}

#[derive(Clone)]
pub struct Source {
    url: Url,
    installed: Version,
    format: Format,
}

impl Source {
    fn new(provider: Provider, installed: Version, format: Format) -> Option<Self> {
        Some(Self { url: provider.feed()?, installed, format })
    }

    pub async fn check(self) -> Result<Option<Release>, CheckError> {
        let client =
            Client::builder().https_only(true).timeout(REQUEST_TIMEOUT).build().map_err(|_| CheckError::Network)?;
        let response = client.get(self.url).send().await.map_err(|_| CheckError::Network)?;
        let body = read_feed(response).await?;
        select_update(&body, self.format, &self.installed)
    }
}

async fn read_feed(mut response: reqwest::Response) -> Result<Vec<u8>, CheckError> {
    if !response.status().is_success() {
        return Err(CheckError::Network);
    }
    if response.content_length().is_some_and(|length| length > MAX_FEED_BYTES as u64) {
        return Err(CheckError::Metadata);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| CheckError::Network)? {
        if body.len() + chunk.len() > MAX_FEED_BYTES {
            return Err(CheckError::Metadata);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Feed {
    version: String,
    files: Vec<Artifact>,
    release_date: Option<String>,
    release_notes: Option<Notes>,
}

#[derive(Deserialize)]
struct Artifact {
    url: Option<String>,
    sha512: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Notes {
    Text(String),
    Entries(Vec<Note>),
}

#[derive(Deserialize)]
struct Note {
    note: String,
}

fn select_update(bytes: &[u8], format: Format, installed: &Version) -> Result<Option<Release>, CheckError> {
    if bytes.len() > MAX_FEED_BYTES {
        return Err(CheckError::Metadata);
    }
    let feed: Feed = serde_saphyr::from_slice(bytes).map_err(|_| CheckError::Metadata)?;
    let candidate = version(&feed.version).filter(|version| version.pre.is_empty()).ok_or(CheckError::Metadata)?;
    if !feed.files.iter().any(|file| file.matches(format, &feed.version)) {
        return Err(CheckError::Metadata);
    }
    if !candidate.cmp_precedence(installed).is_gt() {
        return Ok(None);
    }
    let release_date = feed.release_date.filter(|date| {
        chrono::DateTime::parse_from_rfc3339(date).is_ok()
            || chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok()
    });
    let notes = feed.release_notes.map(|notes| match notes {
        Notes::Text(text) => text,
        Notes::Entries(entries) => entries.into_iter().map(|entry| entry.note).collect::<Vec<_>>().join("\n\n"),
    });
    Ok(Some(Release {
        url: release_url(&feed.version),
        version: feed.version,
        release_date,
        notes: truncate_notes(notes),
    }))
}

impl Artifact {
    fn matches(&self, format: Format, version: &str) -> bool {
        let Some(name) = self.url.as_deref() else { return false };
        let Some(hash) = self.sha512.as_deref().and_then(|digest| digest.strip_suffix("==")) else { return false };
        if hash.len() != 86 || !hash.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/')) {
            return false;
        }
        ["x64", "x86_64", "amd64"].into_iter().any(|arch| {
            let expected = match format {
                Format::AppImage => format!("life-board-{version}-{arch}.AppImage"),
                Format::Deb => format!("life-board_{version}_{arch}.deb"),
            };
            name == expected
        })
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
pub(super) mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    fn fixture(version: &str, name: &str) -> String {
        format!(
            "version: {version}\nfiles:\n  - url: {name}\n    sha512: {}==\nreleaseDate: '2026-01-01T00:00:00Z'\nreleaseNotes:\n  - note: Hello\n  - note: World\n",
            "A".repeat(86)
        )
    }

    fn select(input: &str, format: Format) -> Result<Option<Release>, CheckError> {
        select_update(input.as_bytes(), format, &Version::new(1, 5, 1))
    }

    #[test]
    fn selects_each_linux_format_and_preserves_release_details() {
        for (format, file) in
            [(Format::Deb, "life-board_1.6.0_amd64.deb"), (Format::AppImage, "life-board-1.6.0-x86_64.AppImage")]
        {
            let release = select(&fixture("1.6.0", file), format).expect("feed").expect("new version");
            assert_eq!(release.version, "1.6.0");
            assert_eq!(release.notes.as_deref(), Some("Hello\n\nWorld"));
            assert_eq!(release.release_date.as_deref(), Some("2026-01-01T00:00:00Z"));
            assert_eq!(release.url, "https://github.com/nathanmota-dev/life-board/releases/tag/v1.6.0");
        }
    }

    #[test]
    fn rejects_invalid_feeds_instead_of_reporting_up_to_date() {
        for input in [
            "files: [".into(),
            "version: 1.6.0".into(),
            "a".repeat(MAX_FEED_BYTES + 1),
            fixture("1.6.0-rc.1", "life-board_1.6.0-rc.1_amd64.deb"),
            fixture("1.6.0", "life-board_1.6.0_arm64.deb"),
            fixture("1.6.0", "life-board_1.6.0_amd64.deb").replace("==", "ZZ"),
            fixture("1.6.0", "other_1.6.0_amd64.deb"),
            fixture("1.6.0", "life-board_1.6.1_amd64.deb"),
            fixture("1.6.0", "life-board-1.6.0-x86_64.AppImage"),
            fixture("1.6.0", "../life-board_1.6.0_amd64.deb"),
        ] {
            assert_eq!(select(&input, Format::Deb), Err(CheckError::Metadata));
        }
    }

    #[test]
    fn accepts_plain_dates_and_text_notes_but_not_a_short_hash() {
        let feed = fixture("1.6.0", "life-board_1.6.0_amd64.deb")
            .replace("'2026-01-01T00:00:00Z'", "2026-01-02")
            .replace("\n  - note: Hello\n  - note: World", " Just text");
        let release = select(&feed, Format::Deb).expect("feed").expect("new version");
        assert_eq!(release.release_date.as_deref(), Some("2026-01-02"));
        assert_eq!(release.notes.as_deref(), Some("Just text"));

        let short = fixture("1.6.0", "life-board_1.6.0_amd64.deb").replacen('A', "", 1);
        assert_eq!(select(&short, Format::Deb), Err(CheckError::Metadata));
    }

    /// The packaged files of an installation in `dir`, next to `life-board-app`.
    pub(crate) fn package(dir: &Path, package_type: Option<&str>) -> PathBuf {
        let resources = dir.join("resources");
        std::fs::create_dir_all(&resources).expect("resources");
        std::fs::write(resources.join("resident-version"), "1.5.1\n").expect("version");
        std::fs::write(resources.join("app-update.yml"), "provider: generic\nurl: https://127.0.0.1:1\n")
            .expect("feed config");
        if let Some(package_type) = package_type {
            std::fs::write(resources.join("package-type"), package_type).expect("package type");
        }
        dir.join("life-board-app")
    }

    #[test]
    fn detects_only_a_deb_or_an_absolute_appimage() {
        let dir = tempfile::tempdir().expect("installation");
        let binary = package(dir.path(), None);
        let image = dir.path().join("Life Board.AppImage");
        let detected = Installation::detect(&binary, Some(image.clone())).expect("AppImage");
        assert_eq!(detected.executable, image);
        assert!(Installation::detect(&binary, Some("relative.AppImage".into())).is_none());
        assert!(Installation::detect(&binary, None).is_none());

        package(dir.path(), Some("rpm"));
        assert!(Installation::detect(&binary, None).is_none());
        package(dir.path(), Some("deb\n"));
        assert_eq!(Installation::detect(&binary, None).expect("DEB").executable, binary);
    }

    #[tokio::test]
    async fn an_unreachable_feed_is_a_network_error() {
        let dir = tempfile::tempdir().expect("installation");
        let binary = package(dir.path(), Some("deb"));
        let source = Installation::detect(&binary, None).expect("DEB").source;
        assert_eq!(source.check().await, Err(CheckError::Network));
    }

    #[test]
    fn equal_and_older_versions_are_never_offered() {
        for version in ["1.5.0", "1.5.1", "1.5.1+other"] {
            let feed = fixture(version, &format!("life-board_{version}_amd64.deb"));
            assert_eq!(select(&feed, Format::Deb), Ok(None));
        }
    }

    #[test]
    fn uses_the_packaged_https_feed() {
        for (config, expected) in [
            (
                "provider: github\nowner: nathanmota-dev\nrepo: life-board",
                Some("https://github.com/nathanmota-dev/life-board/releases/latest/download/latest-linux.yml"),
            ),
            (
                "provider: generic\nurl: https://localhost:8957/test",
                Some("https://localhost:8957/test/latest-linux.yml"),
            ),
            ("provider: generic\nurl: http://localhost:8957", None),
            ("provider: github\nowner: other\nrepo: life-board", None),
        ] {
            let provider: Provider = serde_saphyr::from_str(config).expect("provider");
            assert_eq!(provider.feed().as_ref().map(Url::as_str), expected);
        }
    }

    #[tokio::test]
    async fn bounds_response_bodies_with_or_without_a_length_header() {
        for (headers, body, expected) in [
            ("200 OK\r\nContent-Length: 3".into(), "foo".into(), Ok(b"foo".to_vec())),
            (format!("200 OK\r\nContent-Length: {}", MAX_FEED_BYTES + 1), String::new(), Err(CheckError::Metadata)),
            (
                "200 OK\r\nTransfer-Encoding: chunked".into(),
                format!("{:x}\r\n{}\r\n0\r\n\r\n", MAX_FEED_BYTES + 1, "a".repeat(MAX_FEED_BYTES + 1)),
                Err(CheckError::Metadata),
            ),
            ("404 Not Found\r\nContent-Length: 0".into(), String::new(), Err(CheckError::Network)),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.expect("test socket");
            let address = listener.local_addr().expect("local address");
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.expect("test HTTP request");
                let mut request = [0; 1024];
                assert!(stream.read(&mut request).await.expect("request bytes") > 0);
                let _ =
                    stream.write_all(format!("HTTP/1.1 {headers}\r\nConnection: close\r\n\r\n{body}").as_bytes()).await;
            });
            let client = Client::builder().no_proxy().build().expect("test client");
            let response = client.get(format!("http://{address}")).send().await.expect("test response");
            assert_eq!(read_feed(response).await, expected);
            server.await.expect("HTTP fixture");
        }
    }
}
