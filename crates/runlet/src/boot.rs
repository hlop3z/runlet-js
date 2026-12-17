//! Shared host boot: config → registries → pool → `LogicHost`.
//!
//! Silent by design (no logging): `serve` initialises telemetry *after* the config loads, and
//! `run` / `test` never install a log subscriber.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;

use runlet_core::EngineConfig;
use runlet_core::host::{HostSettings, LogicHost};
use runlet_core::modules::ModuleRegistry;
use runlet_core::pool::JsPool;
use runlet_core::registry::ScriptRegistry;

use crate::config::Config;

/// Everything a front-end (server, `run`, `test`) needs from a booted engine.
#[derive(Debug)]
pub(crate) struct Booted {
    /// The callable logic host (owns the pool and engine limits).
    pub(crate) host: LogicHost,
    /// The read-only script registry (shared with the host).
    pub(crate) registry: Arc<ScriptRegistry>,
    /// The resolved engine limits.
    pub(crate) engine_cfg: EngineConfig,
    /// The loaded configuration.
    pub(crate) config: Config,
    /// Number of injectable ES modules loaded (for the server's startup log).
    pub(crate) module_count: usize,
}

/// Loads `config_path` and builds the engine: script registry, module registry, runtime pool and
/// the `LogicHost`. The box ships **zero** capability defs (the built-in `http` is in-engine).
///
/// # Errors
///
/// Returns an error if the config is invalid, a registry fails to load, or the pool or host
/// cannot be built.
pub(crate) fn boot(config_path: &Path) -> Result<Booted, Box<dyn Error + Send + Sync>> {
    let config = Config::load(config_path)?;

    let script_registry = config.scripts_dir.as_deref().map_or_else(
        || Ok(ScriptRegistry::default()),
        |dir| ScriptRegistry::load(dir, config.engine.max_script_size),
    )?;
    let module_registry = config.modules_dir.as_deref().map_or_else(
        || Ok(ModuleRegistry::default()),
        |dir| ModuleRegistry::load(dir, config.engine.max_script_size),
    )?;
    let module_count = module_registry.count();

    let js_pool = JsPool::new(config.engine, Arc::new(module_registry))?;
    // `EngineConfig` is `Copy`: read the resolved limits out before the pool moves into the host.
    let engine_cfg = *js_pool.engine_config();
    let registry = Arc::new(script_registry);
    let host = LogicHost::builder(
        js_pool,
        Arc::clone(&registry),
        HostSettings {
            limits: engine_cfg,
            allow_private_targets: config.debug,
            currencies: config.currency_table.clone(),
        },
    )
    .build()
    .map_err(|err| err.to_string())?;

    Ok(Booted {
        host,
        registry,
        engine_cfg,
        config,
        module_count,
    })
}
