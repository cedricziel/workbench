pub mod mcp;
pub mod web;

use std::path::Path;
use std::sync::Arc;
use workbench_adapters::{LocalDeployer, StaticBuilder, TemplateAgent};
use workbench_core::{Factory, InMemoryStore};

/// Wires the standard adapter set. Replace individual adapters here (LLM
/// agent, container builder, Docker/K8s/PaaS deployer) without changing the
/// surfaces or the pipeline.
pub fn build_factory(data_dir: &Path) -> anyhow::Result<Arc<Factory>> {
    let data_dir = data_dir.to_path_buf();
    std::fs::create_dir_all(&data_dir)?;

    let store = Arc::new(InMemoryStore::new());
    let agent = Arc::new(TemplateAgent);
    let builder = Arc::new(StaticBuilder);
    let deployer = Arc::new(LocalDeployer::new(data_dir.join("apps")));

    Ok(Arc::new(Factory::new(
        store, agent, builder, deployer, data_dir,
    )))
}
