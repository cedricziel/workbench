use workbench_adapters::DeterministicReconciler;
use workbench_core::{ImplementationSignal, Reconciler, SpecSignal};

#[tokio::test]
async fn required_file_signal_matches_generated_inventory() {
    let reconciler = DeterministicReconciler;
    let conflicts = reconciler
        .reconcile(
            &[SpecSignal::RequiredFile {
                path: "index.html".into(),
            }],
            &[ImplementationSignal::File {
                path: "index.html".into(),
            }],
        )
        .await
        .unwrap();

    assert!(conflicts.is_empty());
}

#[tokio::test]
async fn missing_required_file_is_reported_as_a_conflict() {
    let reconciler = DeterministicReconciler;
    let conflicts = reconciler
        .reconcile(
            &[SpecSignal::RequiredFile {
                path: "privacy.html".into(),
            }],
            &[ImplementationSignal::File {
                path: "index.html".into(),
            }],
        )
        .await
        .unwrap();

    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].subject, "required-file:privacy.html");
    assert!(conflicts[0].question.contains("privacy.html"));
}

#[tokio::test]
async fn semantic_signals_are_unsupported_without_an_assessor() {
    let reconciler = DeterministicReconciler;
    let conflicts = reconciler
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
