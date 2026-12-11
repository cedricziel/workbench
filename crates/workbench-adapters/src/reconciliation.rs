use async_trait::async_trait;
use std::collections::HashSet;
use std::path::{Component, Path};
use workbench_core::{
    DecisionEvidence, ImplementationSignal, Reconciler, ReconciliationConflict, Result, SpecSignal,
};

/// Compares required-file specification markers with the generated file list.
pub struct DeterministicReconciler;

#[async_trait]
impl Reconciler for DeterministicReconciler {
    fn name(&self) -> &'static str {
        "deterministic-required-file"
    }

    async fn reconcile(
        &self,
        specification: &[SpecSignal],
        implementation: &[ImplementationSignal],
    ) -> Result<Vec<ReconciliationConflict>> {
        let files = implementation
            .iter()
            .filter_map(|signal| match signal {
                ImplementationSignal::File { path } => Some(path.as_str()),
                ImplementationSignal::Semantic { .. } => None,
            })
            .collect::<HashSet<_>>();
        let mut checked = HashSet::new();
        let mut conflicts = Vec::new();
        for signal in specification {
            let SpecSignal::RequiredFile { path } = signal else {
                continue;
            };
            if !is_relative_file(path)
                || !checked.insert(path.as_str())
                || files.contains(path.as_str())
            {
                continue;
            }
            let marker = format!("workbench:required-file {path}");
            conflicts.push(ReconciliationConflict {
                subject: format!("required-file:{path}"),
                question: format!("The specification requires `{path}`, but it is missing."),
                evidence: vec![
                    DecisionEvidence {
                        source: "specification".into(),
                        detail: marker,
                        location: Some("SPEC.md".into()),
                    },
                    DecisionEvidence {
                        source: "generated-files".into(),
                        detail: format!("The generated file inventory does not contain `{path}`."),
                        location: None,
                    },
                ],
            });
        }
        Ok(conflicts)
    }
}

fn is_relative_file(path: &str) -> bool {
    let path = Path::new(path);
    !path.as_os_str().is_empty()
        && !path.is_absolute()
        && path
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
}
