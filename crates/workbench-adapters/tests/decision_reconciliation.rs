use workbench_adapters::DeterministicReconciler;
use workbench_core::{ImplementationSignal, Reconciler, SpecSignal};

fn required(path: &str) -> SpecSignal {
    SpecSignal::RequiredFile { path: path.into() }
}

fn file(path: &str) -> ImplementationSignal {
    ImplementationSignal::File { path: path.into() }
}

#[tokio::test]
async fn required_file_signal_matches_normalized_and_nested_inventory_paths() {
    let conflicts = DeterministicReconciler
        .reconcile(
            &[required("./x"), required("pages/privacy.html")],
            &[file("x"), file("pages/privacy.html")],
        )
        .await
        .unwrap();

    assert!(conflicts.is_empty());
}

#[tokio::test]
async fn missing_required_file_is_reported_once_for_repeated_markers() {
    let conflicts = DeterministicReconciler
        .reconcile(
            &[required("privacy.html"), required("./privacy.html")],
            &[file("index.html")],
        )
        .await
        .unwrap();

    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].subject, "required-file:privacy.html");
    assert!(conflicts[0].question.contains("privacy.html"));
}

#[tokio::test]
async fn invalid_paths_and_directory_markers_are_ignored() {
    let long_path = "a".repeat(201);
    let conflicts = DeterministicReconciler
        .reconcile(
            &[
                required("../x"),
                required("/abs"),
                required(""),
                required(&long_path),
                required("assets"),
            ],
            &[file("assets/logo.svg")],
        )
        .await
        .unwrap();

    assert!(conflicts.is_empty());
}

#[tokio::test]
async fn semantic_signals_are_unsupported_without_an_assessor() {
    let conflicts = DeterministicReconciler
        .reconcile(
            &[SpecSignal::Semantic {
                id: "signup-validation".into(),
                statement: "Email addresses must be verified".into(),
            }],
            &[ImplementationSignal::Semantic {
                id: "signup-validation".into(),
                statement: "Email verification is not required".into(),
            }],
        )
        .await
        .unwrap();

    assert!(conflicts.is_empty());
}
