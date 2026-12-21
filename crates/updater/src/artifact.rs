//! Release artifact naming convention and platform matching.
//!
//! ```text
//! handu-forge-<version>-<os>-<arch>[-setup].<ext>
//!
//! handu-forge-1.1.0-windows-x64-setup.exe
//! handu-forge-1.1.0-windows-arm64-setup.exe
//! handu-forge-1.1.0-windows-x64.msix
//! handu-forge-1.1.0-linux-x64.AppImage
//! handu-forge-1.1.0-linux-x64.deb
//! handu-forge-1.1.0-linux-x64.rpm
//! handu-forge-1.1.0-macos-arm64.dmg
//! handu-forge-1.1.0-macos-x64.dmg
//! handu-forge-1.1.0-android-arm64.apk
//! ```
//!
//! Releases made before the rename (ADR-0055) used `handu-data-studio-`;
//! those names are still read.
//!
//! Plus `SHA256SUMS` and `SHA256SUMS.sig` (see [`crate::manifest`]).

use serde::{Deserialize, Serialize};

pub const ARTIFACT_PREFIX: &str = "handu-forge-";

/// Prefix of releases published before the product was renamed.
pub const LEGACY_ARTIFACT_PREFIX: &str = "handu-data-studio-";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Windows,
    Macos,
    Linux,
    Android,
    Ios,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Arch {
    X64,
    Arm64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PackageKind {
    WindowsSetupExe,
    Msix,
    Dmg,
    AppImage,
    Deb,
    Rpm,
    Apk,
}

impl Os {
    pub fn token(self) -> &'static str {
        match self {
            Os::Windows => "windows",
            Os::Macos => "macos",
            Os::Linux => "linux",
            Os::Android => "android",
            Os::Ios => "ios",
        }
    }
    fn from_token(s: &str) -> Option<Self> {
        Some(match s {
            "windows" => Os::Windows,
            "macos" => Os::Macos,
            "linux" => Os::Linux,
            "android" => Os::Android,
            "ios" => Os::Ios,
            _ => return None,
        })
    }
    /// Map Rust's `std::env::consts::OS`.
    pub fn from_rust(os: &str) -> Option<Self> {
        Some(match os {
            "windows" => Os::Windows,
            "macos" => Os::Macos,
            "linux" => Os::Linux,
            "android" => Os::Android,
            "ios" => Os::Ios,
            _ => return None,
        })
    }
}

impl Arch {
    pub fn token(self) -> &'static str {
        match self {
            Arch::X64 => "x64",
            Arch::Arm64 => "arm64",
        }
    }
    fn from_token(s: &str) -> Option<Self> {
        Some(match s {
            "x64" => Arch::X64,
            "arm64" => Arch::Arm64,
            _ => return None,
        })
    }
    /// Map Rust's `std::env::consts::ARCH`.
    pub fn from_rust(arch: &str) -> Option<Self> {
        Some(match arch {
            "x86_64" => Arch::X64,
            "aarch64" => Arch::Arm64,
            _ => return None,
        })
    }
}

impl PackageKind {
    pub fn os(self) -> Os {
        match self {
            PackageKind::WindowsSetupExe | PackageKind::Msix => Os::Windows,
            PackageKind::Dmg => Os::Macos,
            PackageKind::AppImage | PackageKind::Deb | PackageKind::Rpm => Os::Linux,
            PackageKind::Apk => Os::Android,
        }
    }
    fn from_suffix(rest: &str) -> Option<(Self, &str)> {
        // rest is "<arch>-setup.exe", "<arch>.deb", ...
        for (suffix, kind) in [
            ("-setup.exe", PackageKind::WindowsSetupExe),
            (".msix", PackageKind::Msix),
            (".dmg", PackageKind::Dmg),
            (".AppImage", PackageKind::AppImage),
            (".deb", PackageKind::Deb),
            (".rpm", PackageKind::Rpm),
            (".apk", PackageKind::Apk),
        ] {
            if let Some(arch) = rest.strip_suffix(suffix) {
                return Some((kind, arch));
            }
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactName {
    pub version: String,
    pub os: Os,
    pub arch: Arch,
    pub kind: PackageKind,
}

/// Parse an asset file name against the naming convention.
pub fn parse_artifact_name(name: &str) -> Option<ArtifactName> {
    let rest = name
        .strip_prefix(ARTIFACT_PREFIX)
        .or_else(|| name.strip_prefix(LEGACY_ARTIFACT_PREFIX))?;
    // Find the "-<os>-" boundary; versions may themselves contain '-' (pre-releases).
    for os in [Os::Windows, Os::Macos, Os::Linux, Os::Android, Os::Ios] {
        let marker = format!("-{}-", os.token());
        if let Some(idx) = rest.rfind(&marker) {
            let version = &rest[..idx];
            let tail = &rest[idx + marker.len()..];
            let (kind, arch_tok) = PackageKind::from_suffix(tail)?;
            let arch = Arch::from_token(arch_tok)?;
            if kind.os() != os || Os::from_token(os.token()) != Some(os) || version.is_empty() {
                return None;
            }
            return Some(ArtifactName {
                version: version.to_string(),
                os,
                arch,
                kind,
            });
        }
    }
    None
}

/// Build the canonical file name (used by the release workflow and tests).
pub fn artifact_file_name(version: &str, os: Os, arch: Arch, kind: PackageKind) -> String {
    let ext = match kind {
        PackageKind::WindowsSetupExe => "-setup.exe",
        PackageKind::Msix => ".msix",
        PackageKind::Dmg => ".dmg",
        PackageKind::AppImage => ".AppImage",
        PackageKind::Deb => ".deb",
        PackageKind::Rpm => ".rpm",
        PackageKind::Apk => ".apk",
    };
    format!(
        "{ARTIFACT_PREFIX}{version}-{}-{}{ext}",
        os.token(),
        arch.token()
    )
}

/// Describes the running installation, used to pick the right artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallTarget {
    pub os: Os,
    pub arch: Arch,
    /// How the running copy was installed. Linux installs must be updated with
    /// the same package type (a .deb install is updated with a .deb).
    pub kind: PackageKind,
}

impl InstallTarget {
    /// Best-effort detection for the running process.
    pub fn detect() -> Option<Self> {
        let os = Os::from_rust(std::env::consts::OS)?;
        let arch = Arch::from_rust(std::env::consts::ARCH)?;
        let kind = match os {
            Os::Windows => PackageKind::WindowsSetupExe,
            Os::Macos => PackageKind::Dmg,
            Os::Android => PackageKind::Apk,
            // iOS updates come from the App Store / TestFlight only.
            Os::Ios => return None,
            Os::Linux => {
                if std::env::var_os("APPIMAGE").is_some() {
                    PackageKind::AppImage
                } else if std::path::Path::new("/etc/debian_version").exists() {
                    PackageKind::Deb
                } else if std::path::Path::new("/etc/redhat-release").exists()
                    || std::path::Path::new("/etc/fedora-release").exists()
                    || std::path::Path::new("/etc/SUSE-brand").exists()
                {
                    PackageKind::Rpm
                } else {
                    PackageKind::AppImage
                }
            }
        };
        Some(Self { os, arch, kind })
    }

    pub fn matches(&self, a: &ArtifactName) -> bool {
        a.os == self.os && a.arch == self.arch && a.kind == self.kind
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_documented_names() {
        let cases = [
            (
                "handu-forge-1.1.0-windows-x64-setup.exe",
                Os::Windows,
                Arch::X64,
                PackageKind::WindowsSetupExe,
            ),
            (
                "handu-forge-1.1.0-windows-arm64-setup.exe",
                Os::Windows,
                Arch::Arm64,
                PackageKind::WindowsSetupExe,
            ),
            (
                "handu-forge-1.1.0-linux-x64.AppImage",
                Os::Linux,
                Arch::X64,
                PackageKind::AppImage,
            ),
            (
                "handu-forge-1.1.0-linux-x64.deb",
                Os::Linux,
                Arch::X64,
                PackageKind::Deb,
            ),
            (
                "handu-forge-1.1.0-linux-x64.rpm",
                Os::Linux,
                Arch::X64,
                PackageKind::Rpm,
            ),
            (
                "handu-forge-1.1.0-macos-arm64.dmg",
                Os::Macos,
                Arch::Arm64,
                PackageKind::Dmg,
            ),
            (
                "handu-forge-1.1.0-macos-x64.dmg",
                Os::Macos,
                Arch::X64,
                PackageKind::Dmg,
            ),
            (
                "handu-forge-1.1.0-android-arm64.apk",
                Os::Android,
                Arch::Arm64,
                PackageKind::Apk,
            ),
        ];
        for (name, os, arch, kind) in cases {
            let a = parse_artifact_name(name).unwrap_or_else(|| panic!("{name}"));
            assert_eq!(
                (a.version.as_str(), a.os, a.arch, a.kind),
                ("1.1.0", os, arch, kind)
            );
            assert_eq!(artifact_file_name(&a.version, a.os, a.arch, a.kind), name);
        }
    }

    #[test]
    fn names_from_before_the_rename_are_read() {
        let a = parse_artifact_name("handu-data-studio-0.1.0-alpha.4-linux-x64.AppImage")
            .expect("parse");
        assert_eq!(
            (a.version.as_str(), a.os, a.arch, a.kind),
            ("0.1.0-alpha.4", Os::Linux, Arch::X64, PackageKind::AppImage)
        );
        // New names are always written with the new prefix.
        assert_eq!(
            artifact_file_name(&a.version, a.os, a.arch, a.kind),
            "handu-forge-0.1.0-alpha.4-linux-x64.AppImage"
        );
    }

    #[test]
    fn prerelease_versions_parse() {
        let a = parse_artifact_name("handu-forge-2.0.0-rc.1-linux-arm64.deb").expect("parse");
        assert_eq!(a.version, "2.0.0-rc.1");
        assert_eq!(a.arch, Arch::Arm64);
    }

    #[test]
    fn rejects_unexpected_names() {
        for n in [
            "SHA256SUMS",
            "handu-forge-1.0.0-linux-x64.tar.gz",
            "handu-forge-1.0.0-linux-riscv.deb",
            "handu-forge-1.0.0-windows-x64.dmg",
            "other-app-1.0.0-linux-x64.deb",
            "handu-forge--linux-x64.deb",
        ] {
            assert!(parse_artifact_name(n).is_none(), "{n}");
        }
    }
}
