//! Local hardware detection used to recommend a model that fits the device.
//!
//! Everything here happens on the user's machine. No hardware information is
//! uploaded anywhere.

use serde::{Deserialize, Serialize};
use sysinfo::System;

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
    pub fn platform_key(&self) -> String {
        format!("{}-{}", normalize_os(&self.os), normalize_arch(&self.arch))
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
pub fn current_platform_key() -> String {
    format!(
        "{}-{}",
        normalize_os(current_os()),
        normalize_arch(current_arch())
    )
}

fn free_disk_mb() -> Option<u64> {
    let app_dir = crate::paths::app_data_root_or_temp();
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
        assert!(!hw.platform_key().is_empty());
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
