use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

use timbre_core::store::hash::sha256_file;

const BIN: &str = env!("CARGO_BIN_EXE_timbre-cli");

struct Scratch {
    path: PathBuf,
}

impl Scratch {
    fn new(label: &str) -> Self {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("timbre-cli-{label}-{}-{stamp}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn run(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .output()
        .expect("timbre CLI should start")
}

fn assert_success(output: Output) -> String {
    assert!(
        output.status.success(),
        "command failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn assert_failure(output: Output) -> String {
    assert!(
        !output.status.success(),
        "command unexpectedly succeeded\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn doctor_json_lists_recommendations_for_the_requested_task() {
    let stdout = assert_success(run(&["doctor", "--json", "--task", "clean-media"]));
    let payload: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let recommendations = payload["recommendations"].as_array().unwrap();
    assert_eq!(recommendations.len(), 1);
    assert_eq!(recommendations[0]["task"], "clean-media");
    assert!(recommendations[0]["recommendations"].is_array());
    assert!(payload["hardware"]["os"].is_string());
}

#[test]
fn catalog_json_can_be_filtered_by_task() {
    let stdout = assert_success(run(&["catalog", "--json", "--task", "transcription"]));
    let models: Vec<serde_json::Value> = serde_json::from_str(&stdout).unwrap();
    assert!(!models.is_empty());
    assert!(
        models
            .iter()
            .all(|model| model["task"].as_str() == Some("transcription"))
    );
    assert!(
        models
            .iter()
            .any(|model| model["id"].as_str().is_some_and(|id| id.contains("cohere")))
    );

    let invalid = assert_failure(run(&["catalog", "--json", "--task", "not-a-task"]));
    assert!(invalid.contains("unknown task"), "{invalid}");

    let planned = assert_success(run(&["catalog", "--json", "--task", "denoise"]));
    let planned_models: Vec<serde_json::Value> = serde_json::from_str(&planned).unwrap();
    assert!(!planned_models.is_empty());
    assert!(
        planned_models
            .iter()
            .all(|model| model["available"] == serde_json::Value::Bool(false))
    );
}

#[test]
fn doctor_rejects_planned_tasks_without_a_runtime_owner() {
    let failed = assert_failure(run(&["doctor", "--json", "--task", "denoise"]));
    assert!(failed.contains("not available in this build"), "{failed}");
    let failed = assert_failure(run(&[
        "doctor",
        "--json",
        "--task",
        "text-prompt-separation",
    ]));
    assert!(failed.contains("not available in this build"), "{failed}");

    let stdout = assert_success(run(&["doctor", "--json"]));
    let payload: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let tasks: Vec<&str> = payload["recommendations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["task"].as_str().unwrap())
        .collect();
    assert_eq!(tasks, vec!["clean-media", "music-4stem", "transcription"]);
}

#[test]
fn models_show_prints_catalog_details_and_rejects_unknown_ids() {
    let stdout = assert_success(run(&["models", "show", "cohere-transcribe-2-nano-q8"]));
    assert!(stdout.contains("cohere-transcribe-2-nano-q8"));
    assert!(stdout.contains("Speech to text"));

    let invalid = assert_failure(run(&["models", "show", "missing-model"]));
    assert!(invalid.contains("is not in the catalog"), "{invalid}");
}

#[test]
fn models_store_list_import_verify_and_remove_use_the_requested_store() {
    let scratch = Scratch::new("models");
    let store = scratch.path.join("store");
    let store_arg = store.to_str().unwrap();

    let empty = assert_success(run(&["models", "list", "--json", "--store", store_arg]));
    let installed: Vec<serde_json::Value> = serde_json::from_str(&empty).unwrap();
    assert!(installed.is_empty());

    let bogus = scratch.path.join("not-a-model.onnx");
    fs::write(&bogus, b"not the expected weights").unwrap();
    let bogus_arg = bogus.to_str().unwrap();

    let verify_failed = assert_failure(run(&[
        "models",
        "verify",
        bogus_arg,
        "--model",
        "bandit-v2-int8",
    ]));
    assert!(
        verify_failed.contains("does not match model"),
        "{verify_failed}"
    );

    let import_failed = assert_failure(run(&[
        "models",
        "import",
        bogus_arg,
        "--model",
        "bandit-v2-int8",
        "--store",
        store_arg,
    ]));
    assert!(
        import_failed.contains("could not import"),
        "{import_failed}"
    );
    assert!(!store.join("installed.json").exists());

    let remove_failed = assert_failure(run(&[
        "models",
        "remove",
        "bandit-v2-int8",
        "--store",
        store_arg,
    ]));
    assert!(remove_failed.contains("not installed"), "{remove_failed}");
}

#[test]
fn update_verify_checks_a_file_against_an_expected_sha256() {
    let scratch = Scratch::new("update-verify");
    let artifact = scratch.path.join("artifact.bin");
    fs::write(&artifact, b"timbre update payload").unwrap();
    let artifact_arg = artifact.to_str().unwrap();
    let digest = sha256_file(Path::new(&artifact)).unwrap();

    let stdout = assert_success(run(&[
        "update",
        "verify",
        artifact_arg,
        "--sha256",
        &digest,
    ]));
    assert!(stdout.contains("matches the expected SHA-256"), "{stdout}");

    let wrong = "0".repeat(64);
    let failed = assert_failure(run(&["update", "verify", artifact_arg, "--sha256", &wrong]));
    assert!(failed.contains("hash mismatch"), "{failed}");
}

#[test]
fn update_check_rejects_an_invalid_public_key_before_reporting_success() {
    let scratch = Scratch::new("update-check");
    let manifest = scratch.path.join("latest.json");
    fs::write(&manifest, b"{}").unwrap();
    let failed = assert_failure(run(&[
        "update",
        "check",
        "--manifest",
        manifest.to_str().unwrap(),
        "--public-key",
        "not-a-hex-key",
    ]));
    assert!(failed.contains("could not fetch"), "{failed}");
}

#[test]
fn separate_reports_missing_input_as_a_cli_error() {
    let scratch = Scratch::new("separate");
    let model = scratch.path.join("model.onnx");
    let input = scratch.path.join("missing.wav");
    let out = scratch.path.join("out");
    fs::write(&model, b"not a model").unwrap();
    let failed = assert_failure(run(&[
        "separate",
        "--model",
        model.to_str().unwrap(),
        "--input",
        input.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]));
    assert!(failed.contains("could not separate"), "{failed}");
    assert!(failed.contains("could not read"), "{failed}");
}
