//! Downloading and verifying an update artifact.

use crate::artifact::{ArtifactName, parse_artifact_name};
use crate::check::UpdateOffer;
use crate::config::ReleaseSource;
use crate::error::{UpdaterError, UpdaterResult};
use crate::http::HttpClient;
use crate::manifest::verify_and_parse;
use hds_core::{NetworkPolicy, NetworkPurpose};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// An artifact whose checksum matched the signed manifest. Only this module
/// can construct one, so installer code cannot be handed an unverified file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedArtifact {
    path: PathBuf,
    name: ArtifactName,
    file_name: String,
    sha256: String,
}

impl VerifiedArtifact {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn name(&self) -> &ArtifactName {
        &self.name
    }
    pub fn file_name(&self) -> &str {
        &self.file_name
    }
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// Re-hash the file immediately before handing it to an installer, so a
    /// file modified after download is never executed.
    pub fn reverify(&self) -> UpdaterResult<()> {
        let actual = sha256_file(&self.path)?;
        if actual != self.sha256 {
            return Err(UpdaterError::ChecksumMismatch {
                file: self.file_name.clone(),
                expected: self.sha256.clone(),
                actual,
            });
        }
        Ok(())
    }
}

pub fn sha256_file(path: &Path) -> UpdaterResult<String> {
    let mut f = File::open(path).map_err(|e| UpdaterError::io(path, e))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| UpdaterError::io(path, e))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// Largest download accepted when the release does not announce a size.
pub const MAX_ARTIFACT_BYTES: u64 = 1024 * 1024 * 1024;

struct HashingWriter<W: Write> {
    inner: W,
    hasher: Sha256,
    written: u64,
    /// Bytes accepted at most: a server that sends more is cut off, so it
    /// cannot fill the disk (HDS-093).
    limit: u64,
}

impl<W: Write> Write for HashingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.written.saturating_add(buf.len() as u64) > self.limit {
            return Err(std::io::Error::other(format!(
                "the download is larger than the {} bytes announced",
                self.limit
            )));
        }
        let n = self.inner.write(buf)?;
        self.hasher.update(&buf[..n]);
        self.written += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn is_newer_than_this_build(version: &str) -> bool {
    match (
        crate::version::parse_tag(version),
        crate::version::parse_tag(hds_core::APP_VERSION),
    ) {
        (Ok(offered), Ok(current)) => offered > current,
        _ => false,
    }
}

/// Download the offered artifact into `dest_dir` and verify it.
///
/// On any verification failure the partial/corrupt file is deleted (it is a
/// cache file created by this function, never user data).
pub fn download_and_verify(
    http: &dyn HttpClient,
    source: &ReleaseSource,
    policy: &NetworkPolicy,
    offer: &UpdateOffer,
    dest_dir: &Path,
    progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
) -> UpdaterResult<VerifiedArtifact> {
    policy.check(NetworkPurpose::UpdateDownload)?;
    // The offer is read back from the local store: check again that it is
    // newer than this build, so it can never be used to install an older one.
    if !is_newer_than_this_build(&offer.version) {
        return Err(UpdaterError::Unsupported(format!(
            "{} is not newer than this version ({})",
            offer.version,
            hds_core::APP_VERSION
        )));
    }
    let key = source
        .verifying_key
        .ok_or(UpdaterError::NoVerificationKey)?;

    for asset in [&offer.artifact, &offer.manifest, &offer.signature] {
        if !source.is_trusted_download_url(&asset.browser_download_url) {
            return Err(UpdaterError::Unsupported(format!(
                "refusing to download {} from an unexpected location",
                asset.name
            )));
        }
    }

    let name = parse_artifact_name(&offer.artifact.name)
        .filter(|n| n.version == offer.version)
        .ok_or_else(|| {
            UpdaterError::Unsupported(format!("unexpected artifact {}", offer.artifact.name))
        })?;

    // 1. Signed manifest.
    let manifest_bytes = http.get_bytes(
        &offer.manifest.browser_download_url,
        "application/octet-stream",
    )?;
    let sig_bytes = http.get_bytes(
        &offer.signature.browser_download_url,
        "application/octet-stream",
    )?;
    let manifest = verify_and_parse(&manifest_bytes, &sig_bytes, &key)?;
    let expected = manifest
        .sha256_of(&offer.artifact.name)
        .ok_or_else(|| UpdaterError::NotInManifest(offer.artifact.name.clone()))?
        .to_string();

    // 2. Stream the artifact to a .part file while hashing.
    let version_dir = dest_dir.join(&offer.version);
    std::fs::create_dir_all(&version_dir).map_err(|e| UpdaterError::io(&version_dir, e))?;
    let final_path = version_dir.join(&offer.artifact.name);
    let part_path = version_dir.join(format!("{}.part", offer.artifact.name));
    let file = File::create(&part_path).map_err(|e| UpdaterError::io(&part_path, e))?;
    let mut writer = HashingWriter {
        inner: std::io::BufWriter::new(file),
        hasher: Sha256::new(),
        written: 0,
        limit: if offer.artifact.size > 0 {
            offer.artifact.size
        } else {
            MAX_ARTIFACT_BYTES
        },
    };
    let result = http.download(&offer.artifact.browser_download_url, &mut writer, progress);
    let flush = writer.flush();
    let cleanup = || {
        let _ = std::fs::remove_file(&part_path);
    };
    // The file is closed before it is removed: Windows does not remove an
    // open file until its last handle is closed.
    let size = match (result, flush) {
        (Ok(n), Ok(())) => n,
        (Err(e), _) => {
            drop(writer);
            cleanup();
            return Err(e);
        }
        (_, Err(e)) => {
            drop(writer);
            cleanup();
            return Err(UpdaterError::io(&part_path, e));
        }
    };
    let actual = hex::encode(writer.hasher.finalize());
    drop(writer.inner);

    if offer.artifact.size > 0 && size != offer.artifact.size {
        cleanup();
        return Err(UpdaterError::SizeMismatch {
            file: offer.artifact.name.clone(),
            expected: offer.artifact.size,
            actual: size,
        });
    }
    if actual != expected {
        cleanup();
        return Err(UpdaterError::ChecksumMismatch {
            file: offer.artifact.name.clone(),
            expected,
            actual,
        });
    }
    std::fs::rename(&part_path, &final_path).map_err(|e| UpdaterError::io(&final_path, e))?;
    tracing::info!(file = %offer.artifact.name, sha256 = %actual, "update artifact verified");

    Ok(VerifiedArtifact {
        path: final_path,
        name,
        file_name: offer.artifact.name.clone(),
        sha256: actual,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::tests::release;
    use crate::check::{CheckOutcome, CheckRequest, evaluate};
    use crate::manifest::{sign_manifest, tests as mt};
    use crate::version::Channel;
    use std::collections::HashMap;

    const ART: &str = "handu-forge-1.1.0-linux-x64.AppImage";

    struct FakeServer {
        files: HashMap<String, Vec<u8>>,
        truncate_download: bool,
    }

    impl HttpClient for FakeServer {
        fn get_bytes(&self, url: &str, _: &str) -> UpdaterResult<Vec<u8>> {
            let name = url.rsplit('/').next().unwrap_or_default();
            self.files
                .get(name)
                .cloned()
                .ok_or(UpdaterError::HttpStatus {
                    status: 404,
                    url: url.into(),
                })
        }
        fn download(
            &self,
            url: &str,
            sink: &mut dyn Write,
            progress: &mut dyn FnMut(u64, Option<u64>) -> bool,
        ) -> UpdaterResult<u64> {
            let mut data = self.get_bytes(url, "")?;
            if self.truncate_download {
                data.truncate(data.len() / 2);
                sink.write_all(&data)
                    .map_err(|e| UpdaterError::io("sink", e))?;
                return Err(UpdaterError::Http("connection reset".into()));
            }
            sink.write_all(&data)
                .map_err(|e| UpdaterError::io("sink", e))?;
            progress(data.len() as u64, Some(data.len() as u64));
            Ok(data.len() as u64)
        }
    }

    fn setup(
        payload: &[u8],
        manifest_payload: &[u8],
        sign_with: [u8; 32],
    ) -> (FakeServer, UpdateOffer) {
        let hash = hex::encode(Sha256::digest(manifest_payload));
        let manifest = format!("{hash}  {ART}\n");
        let sig = sign_manifest(manifest.as_bytes(), &sign_with);
        let mut files = HashMap::new();
        files.insert(ART.to_string(), payload.to_vec());
        files.insert("SHA256SUMS".to_string(), manifest.into_bytes());
        files.insert("SHA256SUMS.sig".to_string(), sig.into_bytes());
        let mut rel = release("v1.1.0", false, &[ART, "SHA256SUMS", "SHA256SUMS.sig"]);
        rel.assets[0].size = payload.len() as u64;
        let req = CheckRequest {
            current_version: "1.0.0",
            channel: Channel::Stable,
            target: crate::check::tests::linux_appimage(),
            skipped_versions: &[],
        };
        let CheckOutcome::Available(offer) = evaluate(&[rel], &req).expect("eval") else {
            panic!("expected offer")
        };
        (
            FakeServer {
                files,
                truncate_download: false,
            },
            *offer,
        )
    }

    fn source(key: bool) -> ReleaseSource {
        ReleaseSource {
            owner: "acme".into(),
            repository: "hds".into(),
            api_base: crate::config::DEFAULT_API_BASE.into(),
            verifying_key: key.then(mt::public_key),
        }
    }

    fn run(
        server: &FakeServer,
        offer: &UpdateOffer,
        key: bool,
        dir: &Path,
    ) -> UpdaterResult<VerifiedArtifact> {
        download_and_verify(
            server,
            &source(key),
            &NetworkPolicy::default(),
            offer,
            dir,
            &mut |_, _| true,
        )
    }

    #[test]
    fn valid_download_is_verified() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (server, offer) = setup(b"binary", b"binary", mt::SEED);
        let v = run(&server, &offer, true, dir.path()).expect("verified");
        assert!(v.path().exists());
        v.reverify().expect("reverify");
        std::fs::write(v.path(), b"tampered").expect("tamper");
        assert!(
            v.reverify().is_err(),
            "tampering after download is detected"
        );
    }

    #[test]
    fn corrupted_artifact_is_rejected_and_deleted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (server, offer) = setup(b"corrupt", b"binary!", mt::SEED);
        let err = run(&server, &offer, true, dir.path()).expect_err("reject");
        assert!(matches!(err, UpdaterError::ChecksumMismatch { .. }));
        let leftovers: Vec<_> = std::fs::read_dir(dir.path().join("1.1.0"))
            .expect("dir")
            .collect();
        assert!(leftovers.is_empty(), "no corrupt file left behind");
    }

    #[test]
    fn invalid_signature_is_rejected_before_download() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (server, offer) = setup(b"binary", b"binary", [9u8; 32]);
        assert!(matches!(
            run(&server, &offer, true, dir.path()),
            Err(UpdaterError::BadSignature)
        ));
    }

    #[test]
    fn interrupted_download_is_cleaned_up() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut server, offer) = setup(b"binary-payload", b"binary-payload", mt::SEED);
        server.truncate_download = true;
        assert!(run(&server, &offer, true, dir.path()).is_err());
        assert!(
            !dir.path()
                .join("1.1.0")
                .join(format!("{ART}.part"))
                .exists()
        );
    }

    #[test]
    fn missing_key_refuses_download() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (server, offer) = setup(b"binary", b"binary", mt::SEED);
        assert!(matches!(
            run(&server, &offer, false, dir.path()),
            Err(UpdaterError::NoVerificationKey)
        ));
    }

    #[test]
    fn untrusted_url_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (server, mut offer) = setup(b"binary", b"binary", mt::SEED);
        offer.artifact.browser_download_url = format!("https://evil.example/{ART}");
        assert!(matches!(
            run(&server, &offer, true, dir.path()),
            Err(UpdaterError::Unsupported(_))
        ));
    }

    #[test]
    fn a_download_larger_than_announced_is_cut_off() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (server, mut offer) = setup(b"binary-payload", b"binary-payload", mt::SEED);
        offer.artifact.size = 4;
        let err = run(&server, &offer, true, dir.path()).expect_err("cut off");
        assert!(err.to_string().contains("larger than the 4 bytes"), "{err}");
        let leftovers: Vec<_> = std::fs::read_dir(dir.path().join("1.1.0"))
            .expect("dir")
            .collect();
        assert!(leftovers.is_empty(), "nothing left behind");
    }

    #[test]
    fn an_offer_not_newer_than_this_build_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (server, mut offer) = setup(b"binary", b"binary", mt::SEED);
        offer.version = "0.0.1".into();
        let err = run(&server, &offer, true, dir.path()).expect_err("older");
        assert!(err.to_string().contains("not newer"), "{err}");
        assert!(!is_newer_than_this_build(hds_core::APP_VERSION));
        assert!(!is_newer_than_this_build("not a version"));
    }
}
