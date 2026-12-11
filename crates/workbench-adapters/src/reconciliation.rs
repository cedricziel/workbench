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
            .filter_map(normalize_file_path)
            .collect::<HashSet<_>>();
        let mut checked = HashSet::new();
        let mut conflicts = Vec::new();
        for signal in specification {
            let SpecSignal::RequiredFile { path } = signal else {
                continue;
            };
            let Some(path) = normalize_file_path(path) else {
                continue;
            };
            if !checked.insert(path.clone()) || files.contains(path.as_str()) {
                continue;
            }
            if files
                .iter()
                .any(|file| file.starts_with(&format!("{path}/")))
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

fn normalize_file_path(path: &str) -> Option<String> {
    if path.chars().count() > 200 {
        return None;
    }
    let mut path = path;
    while let Some(stripped) = path.strip_prefix("./") {
        path = stripped;
    }
    let path = Path::new(path);
    if path.is_absolute() {
        return None;
    }
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(component) => components.push(component),
            Component::CurDir => {}
            _ => return None,
        }
    }
    if components.is_empty() {
        return None;
    }
    Some(
        components
            .iter()
            .map(|component| component.to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
    )
}
