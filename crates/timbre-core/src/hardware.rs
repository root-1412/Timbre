//! Local hardware detection used to recommend a model that fits the device.
//!
//! Everything here happens on the user's machine. No hardware information is
//! uploaded anywhere.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use sysinfo::System;

/// Canonical platform identifier such as `linux-x86_64` or `any`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlatformKey(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PlatformKeyError {
    #[error("platform key cannot be empty")]
    Empty,
    #[error("invalid platform key `{0}`")]
    Invalid(String),
}

impl PlatformKey {
    pub fn any() -> Self {
        Self("any".to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_any(&self) -> bool {
        self.0 == "any"
    }

    pub fn matches(&self, current: &PlatformKey) -> bool {
        self.is_any() || self == current
    }
}

impl fmt::Display for PlatformKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for PlatformKey {
    type Err = PlatformKeyError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(PlatformKeyError::Empty);
        }
        if trimmed.eq_ignore_ascii_case("any") {
            return Ok(Self::any());
        }
        let valid = trimmed.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        });
        if !valid {
            return Err(PlatformKeyError::Invalid(value.to_string()));
        }
        let Some((os, arch)) = trimmed.split_once('-') else {
            return Err(PlatformKeyError::Invalid(value.to_string()));
        };
        Ok(Self(format!(
            "{}-{}",
            normalize_os(os),
            normalize_arch(arch)
        )))
    }
}

impl Serialize for PlatformKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for PlatformKey {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        value.parse().map_err(serde::de::Error::custom)
    }
}

impl std::borrow::Borrow<str> for PlatformKey {
    fn borrow(&self) -> &str {
        &self.0
    }
}

/// CPU instruction set names used by catalog requirements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CpuFeature {
    #[serde(rename = "avx2")]
    Avx2,
    #[serde(rename = "avx512f")]
    Avx512f,
    #[serde(rename = "fma")]
    Fma,
    #[serde(rename = "neon")]
    Neon,
}

impl fmt::Display for CpuFeature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CpuFeature::Avx2 => "avx2",
            CpuFeature::Avx512f => "avx512f",
            CpuFeature::Fma => "fma",
            CpuFeature::Neon => "neon",
        })
    }
}

/// CPU instruction sets that matter for ONNX Runtime performance.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CpuFeatures {
    pub avx2: bool,
    pub avx512f: bool,
    pub fma: bool,
    pub neon: bool,
}

impl CpuFeatures {
    /// Detect the feature set of the running CPU.
    pub fn detect() -> Self {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        {
            CpuFeatures {
                avx2: std::arch::is_x86_feature_detected!("avx2"),
                avx512f: std::arch::is_x86_feature_detected!("avx512f"),
                fma: std::arch::is_x86_feature_detected!("fma"),
                neon: false,
            }
        }

        #[cfg(target_arch = "aarch64")]
        {
            CpuFeatures {
                avx2: false,
                avx512f: false,
                fma: false,
                neon: true,
            }
        }

        #[cfg(not(any(target_arch = "x86", target_arch = "x86_64", target_arch = "aarch64")))]
        {
            CpuFeatures::default()
        }
    }

    /// Whether the running CPU supports `feature`.
    pub fn supports(&self, feature: CpuFeature) -> bool {
        match feature {
            CpuFeature::Avx2 => self.avx2,
            CpuFeature::Avx512f => self.avx512f,
            CpuFeature::Fma => self.fma,
            CpuFeature::Neon => self.neon,
        }
    }

    /// Human readable summary, e.g. `avx2, fma`.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if self.avx2 {
            parts.push("avx2");
        }
        if self.avx512f {
            parts.push("avx512f");
        }
        if self.fma {
            parts.push("fma");
        }
        if self.neon {
            parts.push("neon");
        }
        if parts.is_empty() {
            "baseline".to_string()
        } else {
            parts.join(", ")
        }
    }
}

/// A snapshot of the device Timbre is running on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareProfile {
    pub os: String,
    pub arch: String,
    pub cpu_brand: String,
    pub physical_cores: usize,
    pub logical_cores: usize,
    pub total_ram_mb: u64,
    pub available_ram_mb: u64,
    /// Available space in the app data directory, or `None` when the probe fails.
    pub free_disk_mb: Option<u64>,
    pub is_low_ram_device: bool,
    pub cpu_features: CpuFeatures,
}

impl HardwareProfile {
    /// Probe the current machine.
    ///
    /// On Android the shell should build the profile from the Kotlin values and
    /// call [`HardwareProfile::normalize`] instead, because Android hides some
    /// of the information from `/proc`.
    pub fn detect() -> Self {
        let mut system = System::new();
        system.refresh_memory();
        system.refresh_cpu_all();

        let total_ram_mb = system.total_memory() / (1024 * 1024);
        let available_ram_mb = system.available_memory() / (1024 * 1024);
        let logical_cores = system.cpus().len();
        let physical_cores = System::physical_core_count().unwrap_or(logical_cores);
        let cpu_brand = system
            .cpus()
            .first()
            .map(|cpu| cpu.brand().trim().to_string())
            .unwrap_or_else(|| "unknown CPU".to_string());

        let free_disk_mb = free_disk_mb();

        let mut profile = HardwareProfile {
            os: current_os().to_string(),
            arch: current_arch().to_string(),
            cpu_brand,
            physical_cores,
            logical_cores,
            total_ram_mb,
            available_ram_mb,
            free_disk_mb,
            is_low_ram_device: false,
            cpu_features: CpuFeatures::detect(),
        };
        profile.normalize();
        profile
    }

    /// Clamp core counts and derive `is_low_ram_device` from a profile built
    /// field-by-field by a platform shell or test.
    pub fn normalize(&mut self) {
        self.physical_cores = self.physical_cores.max(1);
        self.logical_cores = self.logical_cores.max(1);
        self.is_low_ram_device = self.total_ram_mb < 4096;
    }

    /// The key used by the model catalog, e.g. `linux-x86_64` or `android-arm64`.
    pub fn platform_key(&self) -> PlatformKey {
        PlatformKey(format!(
            "{}-{}",
            normalize_os(&self.os),
            normalize_arch(&self.arch)
        ))
    }

    /// One-line human summary.
    pub fn summary(&self) -> String {
        let disk = match self.free_disk_mb {
            Some(free) => format!("{free} MB disk free"),
            None => "disk space unknown".to_string(),
        };
        format!(
            "{} {}, {} physical / {} logical cores, {} MB RAM ({} MB free), {}, {}",
            self.os,
            self.arch,
            self.physical_cores,
            self.logical_cores,
            self.total_ram_mb,
            self.available_ram_mb,
            disk,
            self.cpu_features.summary()
        )
    }
}

/// The platform key used by the model catalog for the running process.
///
/// This does not probe memory, CPU or disks, so update checks can use it
/// without paying for a full hardware scan.
pub fn current_platform_key() -> PlatformKey {
    PlatformKey(format!(
        "{}-{}",
        normalize_os(current_os()),
        normalize_arch(current_arch())
    ))
}

fn free_disk_mb() -> Option<u64> {
    let app_dir = crate::store::paths::app_data_root_or_temp();
    let probe = if app_dir.exists() {
        app_dir
    } else {
        app_dir
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(std::env::temp_dir)
    };
    fs2::available_space(probe)
        .ok()
        .map(|bytes| bytes / (1024 * 1024))
}

fn current_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "android") {
        "android"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

fn current_arch() -> &'static str {
    if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "aarch64") {
        "arm64"
    } else if cfg!(target_arch = "x86") {
        "x86"
    } else if cfg!(target_arch = "arm") {
        "arm"
    } else {
        "unknown"
    }
}

fn normalize_os(os: &str) -> String {
    match os.to_ascii_lowercase().as_str() {
        "win" | "win32" | "windows" => "windows".to_string(),
        "darwin" | "mac" | "macos" => "macos".to_string(),
        "android" => "android".to_string(),
        other => other.to_string(),
    }
}

fn normalize_arch(arch: &str) -> String {
    match arch.to_ascii_lowercase().as_str() {
        "x64" | "x86_64" | "amd64" => "x86_64".to_string(),
        "arm64" | "aarch64" => "arm64".to_string(),
        "x86" | "i386" | "i686" => "x86".to_string(),
        "arm" | "armv7" | "armv7l" => "arm".to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_returns_sane_values() {
        let hw = HardwareProfile::detect();
        assert!(hw.total_ram_mb > 0, "total RAM should be positive");
        assert!(hw.logical_cores >= 1);
        assert!(!hw.platform_key().as_str().is_empty());
    }

    fn test_profile(total_ram_mb: u64) -> HardwareProfile {
        let mut hw = HardwareProfile {
            os: "linux".into(),
            arch: "x86_64".into(),
            cpu_brand: "test".into(),
            physical_cores: 2,
            logical_cores: 4,
            total_ram_mb,
            available_ram_mb: 1024,
            free_disk_mb: Some(10_000),
            is_low_ram_device: false,
            cpu_features: CpuFeatures::default(),
        };
        hw.normalize();
        hw
    }

    #[test]
    fn current_platform_key_matches_profile_key() {
        let mut hw = test_profile(1024);
        hw.os = current_os().into();
        hw.arch = current_arch().into();
        assert_eq!(hw.platform_key(), current_platform_key());
    }

    #[test]
    fn platform_key_parses_and_normalises_aliases() {
        let parsed: PlatformKey = "Windows-AMD64".parse().unwrap();
        assert_eq!(parsed.as_str(), "windows-x86_64");
        assert_eq!(PlatformKey::any().as_str(), "any");
        assert!(PlatformKey::any().matches(&parsed));
        assert!("".parse::<PlatformKey>().is_err());
        assert!("bad key".parse::<PlatformKey>().is_err());
        assert!("linux".parse::<PlatformKey>().is_err());
    }

    #[test]
    fn platform_normalisation() {
        assert_eq!(normalize_os("Windows"), "windows");
        assert_eq!(normalize_os("android"), "android");
        assert_eq!(normalize_arch("amd64"), "x86_64");
        assert_eq!(normalize_arch("aarch64"), "arm64");
    }

    #[test]
    fn low_ram_flag() {
        assert!(test_profile(2048).is_low_ram_device);
        assert!(!test_profile(8192).is_low_ram_device);
    }

    #[test]
    fn summary_reports_unknown_disk_space() {
        let mut hw = test_profile(8192);
        hw.free_disk_mb = None;
        assert!(hw.summary().contains("disk space unknown"));
    }

    #[test]
    fn normalize_clamps_zero_core_counts() {
        let mut hw = test_profile(8192);
        hw.physical_cores = 0;
        hw.logical_cores = 0;
        hw.normalize();
        assert_eq!(hw.physical_cores, 1);
        assert_eq!(hw.logical_cores, 1);
    }
}
