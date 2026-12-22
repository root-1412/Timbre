use std::path::PathBuf;

use anyhow::{Context, Result};
use timbre_engine::pipeline::{SeparationOptions, separate_file};

pub(crate) fn run(
    model: PathBuf,
    input: PathBuf,
    out: PathBuf,
    threads: usize,
    chunk_seconds: f64,
    overlap_seconds: f64,
) -> Result<()> {
    let options = SeparationOptions {
        threads,
        chunk_seconds,
        overlap_seconds,
    };
    let mut last_percent = -1i32;
    let result = separate_file(&model, &input, &out, &options, &mut |fraction, stage| {
        let percent = (fraction * 100.0).round() as i32;
        if percent != last_percent {
            eprint!("\r{percent:3}%  {stage:<36}");
            last_percent = percent;
        }
    })
    .with_context(|| format!("could not separate {}", input.display()))?;
    eprintln!("\r100%  done                                ");
    println!("Stems written to {}", result.output_dir.display());
    for path in result.output_paths() {
        println!("  {}", path.display());
    }
    println!(
        "Peak clean {:.3}, RMS {:.1} dBFS",
        timbre_engine::wav::peak(&result.clean),
        timbre_engine::wav::rms_db(&result.clean)
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separate_reports_missing_input() {
        let error = run(
            PathBuf::from("missing-model.onnx"),
            PathBuf::from("missing-input.wav"),
            PathBuf::from("out"),
            1,
            6.0,
            1.0,
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("could not separate"), "{error}");
    }
}
