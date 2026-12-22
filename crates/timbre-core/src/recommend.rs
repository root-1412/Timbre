//! Turns a hardware profile plus the catalog into a ranked recommendation.

use serde::{Deserialize, Serialize};

use crate::catalog::{ModelCatalog, ModelEntry, Task};
use crate::hardware::HardwareProfile;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// The best overall choice for this device and task.
    Recommended,
    /// The quickest option that still fits.
    Fastest,
    /// The highest quality option that still fits.
    BestQuality,
    /// Works, but is not the best choice.
    Compatible,
    /// Does not fit the device.
    NotRecommended,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Verdict::Recommended => "Recommended",
            Verdict::Fastest => "Fastest",
            Verdict::BestQuality => "Best quality",
            Verdict::Compatible => "Compatible",
            Verdict::NotRecommended => "Not recommended",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recommendation {
    pub model: ModelEntry,
    pub verdict: Verdict,
    pub score: f32,
    pub reasons: Vec<String>,
    pub warnings: Vec<String>,
}

impl Recommendation {
    pub fn is_usable(&self) -> bool {
        self.verdict != Verdict::NotRecommended
    }
}

pub struct Recommender;

impl Recommender {
    /// Rank every model for `task` on `hardware`.
    ///
    /// The result is sorted: usable models first (best score first), then
    /// models that do not fit with the reason they were rejected.
    pub fn evaluate(
        catalog: &ModelCatalog,
        hardware: &HardwareProfile,
        task: Task,
    ) -> Vec<Recommendation> {
        let mut recommendations: Vec<Recommendation> = catalog
            .for_task(task)
            .map(|model| evaluate_model(model, hardware))
            .collect();

        recommendations.sort_by(|a, b| {
            let usable = b.is_usable().cmp(&a.is_usable());
            usable.then(
                b.score
                    .partial_cmp(&a.score)
                    .unwrap_or(std::cmp::Ordering::Equal),
            )
        });

        assign_verdicts(&mut recommendations);
        recommendations
    }

    /// The single best usable model for `task`, if any.
    pub fn best(
        catalog: &ModelCatalog,
        hardware: &HardwareProfile,
        task: Task,
    ) -> Option<Recommendation> {
        Self::evaluate(catalog, hardware, task)
            .into_iter()
            .find(Recommendation::is_usable)
    }

    /// Recommendations for every task present in the catalog.
    pub fn all(
        catalog: &ModelCatalog,
        hardware: &HardwareProfile,
    ) -> Vec<(Task, Vec<Recommendation>)> {
        catalog
            .tasks()
            .into_iter()
            .map(|task| (task, Self::evaluate(catalog, hardware, task)))
            .collect()
    }
}

fn evaluate_model(model: &ModelEntry, hardware: &HardwareProfile) -> Recommendation {
    let mut reasons = Vec::new();
    let mut warnings = Vec::new();
    let requirements = &model.requirements;

    if !model.supports_platform(hardware) {
        reasons.push(format!(
            "not available for {}{}",
            hardware.platform_key(),
            if requirements.platforms.is_empty() {
                String::new()
            } else {
                format!(" (supported: {})", requirements.platforms.join(", "))
            }
        ));
        return Recommendation {
            model: model.clone(),
            verdict: Verdict::NotRecommended,
            score: 0.0,
            reasons,
            warnings,
        };
    }

    if hardware.total_ram_mb < requirements.min_ram_mb {
        reasons.push(format!(
            "needs at least {} MB RAM (this device has {})",
            requirements.min_ram_mb, hardware.total_ram_mb
        ));
    }

    if let Some(free_disk_mb) = hardware.free_disk_mb {
        if free_disk_mb < requirements.min_free_disk_mb {
            reasons.push(format!(
                "needs at least {} MB free disk (this device has {})",
                requirements.min_free_disk_mb, free_disk_mb
            ));
        }
    }

    if !reasons.is_empty() {
        return Recommendation {
            model: model.clone(),
            verdict: Verdict::NotRecommended,
            score: 0.0,
            reasons,
            warnings,
        };
    }

    // Soft checks: the model will run, but the experience may be worse.
    if requirements.recommended_ram_mb > hardware.available_ram_mb {
        warnings.push(format!(
            "close other apps first: {} MB free, {} MB recommended",
            hardware.available_ram_mb, requirements.recommended_ram_mb
        ));
    }

    for feature in &requirements.cpu_features {
        match feature.as_str() {
            "avx2" if !hardware.cpu_features.avx2 => {
                warnings.push(format!("CPU lacks {feature}; inference will be slower"));
            }
            "avx512f" if !hardware.cpu_features.avx512f => {
                warnings.push(format!("CPU lacks {feature}; inference will be slower"));
            }
            "fma" if !hardware.cpu_features.fma => {
                warnings.push(format!("CPU lacks {feature}; inference will be slower"));
            }
            "neon" if !hardware.cpu_features.neon => {
                warnings.push(format!("CPU lacks {feature}; inference will be slower"));
            }
            "avx2" | "avx512f" | "fma" | "neon" => {}
            unknown => {
                warnings.push(format!(
                    "unknown CPU requirement `{unknown}` was not checked"
                ));
            }
        }
    }

    if requirements.estimated_rtf >= 4.0 {
        warnings.push(format!(
            "slow on this class of CPU (about {:.1}x real time)",
            requirements.estimated_rtf
        ));
    }

    let ram_fit = if hardware.total_ram_mb >= requirements.recommended_ram_mb {
        2.0
    } else if hardware.total_ram_mb >= requirements.min_ram_mb {
        1.0
    } else {
        0.0
    };

    let score = f32::from(model.quality) * 2.0
        + f32::from(model.speed)
        + ram_fit
        + if model.tags.iter().any(|tag| tag.as_str() == "recommended") {
            0.5
        } else {
            0.0
        }
        - warnings.len() as f32 * 0.75;

    reasons.push(format!(
        "fits: {} MB download, from {} MB RAM",
        model.total_size_mb(),
        requirements.min_ram_mb
    ));
    if requirements.estimated_rtf > 0.0 {
        reasons.push(format!(
            "about {:.1} min for a 4-minute file",
            (240.0 * requirements.estimated_rtf) / 60.0
        ));
    }
    if !requirements.stems.is_empty() {
        reasons.push(format!("stems: {}", requirements.stems.join(", ")));
    }

    Recommendation {
        model: model.clone(),
        verdict: Verdict::Compatible,
        score,
        reasons,
        warnings,
    }
}

fn assign_verdicts(recommendations: &mut [Recommendation]) {
    let usable_indices: Vec<usize> = recommendations
        .iter()
        .enumerate()
        .filter(|(_, recommendation)| recommendation.is_usable())
        .map(|(index, _)| index)
        .collect();

    if usable_indices.is_empty() {
        return;
    }

    let best_score_index = *usable_indices
        .iter()
        .max_by(|a, b| {
            recommendations[**a]
                .score
                .partial_cmp(&recommendations[**b].score)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .expect("usable_indices is not empty");

    recommendations[best_score_index].verdict = Verdict::Recommended;

    let fastest_index = *usable_indices
        .iter()
        .max_by_key(|index| recommendations[**index].model.speed)
        .expect("usable_indices is not empty");
    if fastest_index != best_score_index {
        recommendations[fastest_index].verdict = Verdict::Fastest;
    }

    let best_quality_index = *usable_indices
        .iter()
        .max_by_key(|index| recommendations[**index].model.quality)
        .expect("usable_indices is not empty");
    if best_quality_index != best_score_index && best_quality_index != fastest_index {
        recommendations[best_quality_index].verdict = Verdict::BestQuality;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::CpuFeatures;

    fn device(total_ram_mb: u64, available_ram_mb: u64) -> HardwareProfile {
        let mut profile = HardwareProfile {
            os: "linux".into(),
            arch: "x86_64".into(),
            cpu_brand: "test cpu".into(),
            physical_cores: 4,
            logical_cores: 8,
            total_ram_mb,
            available_ram_mb,
            free_disk_mb: Some(50_000),
            is_low_ram_device: false,
            cpu_features: CpuFeatures {
                avx2: true,
                avx512f: false,
                fma: true,
                neon: false,
            },
        };
        profile.normalize();
        profile
    }

    #[test]
    fn recommends_bandit_on_8gb() {
        let catalog = ModelCatalog::builtin().unwrap();
        let best = Recommender::best(&catalog, &device(8192, 6000), Task::CleanMedia)
            .expect("a clean media model should fit");
        assert_eq!(best.model.id, "bandit-v2-int8");
    }

    #[test]
    fn recommends_bs_roformer_for_music_on_8gb() {
        let catalog = ModelCatalog::builtin().unwrap();
        let best = Recommender::best(&catalog, &device(8192, 6000), Task::Music4Stem)
            .expect("a music model should fit");
        assert_eq!(best.model.id, "bs-roformer-4stem-onnx");
    }

    #[test]
    fn rejects_sam_large_on_8gb() {
        let catalog = ModelCatalog::builtin().unwrap();
        let results =
            Recommender::evaluate(&catalog, &device(8192, 6000), Task::TextPromptSeparation);
        let large = results
            .iter()
            .find(|recommendation| recommendation.model.id == "sam-audio-large-q8")
            .expect("SAM large is in the catalog");
        assert_eq!(large.verdict, Verdict::NotRecommended);
        assert!(!large.reasons.is_empty());
    }

    #[test]
    fn rejects_bs_roformer_on_3gb() {
        let catalog = ModelCatalog::builtin().unwrap();
        let results = Recommender::evaluate(&catalog, &device(3072, 1500), Task::Music4Stem);
        let model = results
            .iter()
            .find(|recommendation| recommendation.model.id == "bs-roformer-4stem-onnx")
            .expect("BS-RoFormer is in the catalog");
        assert_eq!(model.verdict, Verdict::NotRecommended);
    }

    #[test]
    fn recommends_cohere_nano_for_transcription_on_8gb() {
        let catalog = ModelCatalog::builtin().unwrap();
        let best = Recommender::best(&catalog, &device(8192, 6000), Task::Transcription)
            .expect("a transcription model should fit");
        assert_eq!(best.model.id, "cohere-transcribe-2-nano-q8");
    }

    #[test]
    fn offers_cohere_2b_as_optional_on_8gb() {
        let catalog = ModelCatalog::builtin().unwrap();
        let results = Recommender::evaluate(&catalog, &device(8192, 6000), Task::Transcription);
        let larger = results
            .iter()
            .find(|recommendation| recommendation.model.id == "cohere-transcribe-2-q5")
            .expect("Cohere Transcribe 2 is in the catalog");
        assert!(larger.is_usable());
        assert_ne!(larger.verdict, Verdict::Recommended);
    }

    #[test]
    fn unknown_cpu_feature_warns_instead_of_passing_silently() {
        let mut catalog = ModelCatalog::builtin().unwrap();
        let model = catalog
            .models
            .iter_mut()
            .find(|model| model.id == "bandit-v2-int8")
            .unwrap();
        model.requirements.cpu_features.push("made-up-feature".into());

        let results = Recommender::evaluate(&catalog, &device(8192, 6000), Task::CleanMedia);
        let bandit = results
            .iter()
            .find(|recommendation| recommendation.model.id == "bandit-v2-int8")
            .unwrap();
        assert!(
            bandit
                .warnings
                .iter()
                .any(|warning| warning.contains("made-up-feature")),
            "{:?}",
            bandit.warnings
        );
    }

    #[test]
    fn rejects_cohere_2b_on_3gb() {
        let catalog = ModelCatalog::builtin().unwrap();
        let results = Recommender::evaluate(&catalog, &device(3072, 1500), Task::Transcription);
        let larger = results
            .iter()
            .find(|recommendation| recommendation.model.id == "cohere-transcribe-2-q5")
            .expect("Cohere Transcribe 2 is in the catalog");
        assert_eq!(larger.verdict, Verdict::NotRecommended);
        assert!(!larger.reasons.is_empty());
    }
}
