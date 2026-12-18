//! The callable `LogicHost` port — drive the engine directly, with no HTTP assumption.
//!
//! `runlet-core`'s public entry point. A consumer builds an [`Invocation`] (inline source
//! or a registry key, a JSON context, a [`Profile`], and the [`CapabilitySet`] to inject)
//! and calls [`LogicHost::run`]; the host acquires a pooled runtime, executes, and returns
//! an [`Outcome`] (the `{data,error}` envelope, the declarative `emit` effects, and the
//! per-capability metrics). The HTTP front (`runlet`) is one consumer; a write-path / CDC /
//! action scheduler is another.
//!
//! `run` is synchronous and must be called from a blocking context — `QuickJS` is
//! single-threaded and must not run on a runtime worker. The host drives no I/O itself; any
//! async capability work happens in the backend each composed capability binds
//! (an [`Egress`](crate::egress::Egress) implementation), which carries its own runtime handle.

use core::fmt;
use std::sync::Arc;

use crate::bytecode::BytecodeCacheStats;
use crate::capability::{CapabilityDef, CapabilityRegistry, RegistryError};
use crate::config::EngineConfig;
use crate::currency::CurrencyTable;
use crate::engine::{
    self, Effect, EngineError, ExecOutcome, ExecParams, LogEntry, LogLevel, Profile,
};
#[cfg(feature = "http")]
use crate::http::{HttpMetric, HttpTransport};
use crate::pool::{JsPool, PoolStats};
use crate::registry::ScriptRegistry;
use crate::sys::SysConfig;

/// A reusable, callable logic host.
///
/// A pooled `QuickJS` engine plus the resilience wiring, usable without any HTTP
/// involvement. Cheap to [`Clone`] (all state is `Arc`/`Copy`-backed) so it can be moved
/// into a `spawn_blocking` task per request.
#[derive(Clone, Debug)]
pub struct LogicHost {
    /// Pool of pre-warmed runtimes.
    pool: JsPool,
    /// Engine sandbox limits (timeout, `max_ops`, output cap, wildcard policy, …).
    limits: EngineConfig,
    /// Relax the SSRF private-IP block for local-dev — the in-engine `http` targets and the
    /// capability mux's `ScriptControlled` guard.
    allow_private_targets: bool,
    /// Registry resolving `CodeRef::Registered` keys to source.
    registry: Arc<ScriptRegistry>,
    /// The composed capability set (the mux routing table + the JS wrappers to inject). Empty
    /// for a host built via [`LogicHost::new`]; populated by [`LogicHost::builder`].
    capabilities: CapabilityRegistry,
    /// The operator's resolved currency table as JSON, serialized once at build; `None` = the
    /// bundled ISO 4217 defaults.
    currency_table: Option<Arc<str>>,
}

/// Engine-level settings for a [`LogicHost`] (grouped so `new` stays within the
/// argument-count limit).
#[derive(Debug, Clone)]
pub struct HostSettings {
    /// Engine sandbox limits.
    pub limits: EngineConfig,
    /// Relax the SSRF private-IP block (`http`) — local-dev only.
    pub allow_private_targets: bool,
    /// The operator's resolved currency table; `None` = the built-in ISO 4217 defaults.
    pub currencies: Option<CurrencyTable>,
}

/// Where a script's source comes from.
#[derive(Debug, Clone, Copy)]
pub enum CodeRef<'a> {
    /// Inline source supplied by the caller.
    Inline(&'a str),
    /// A key resolved against the host's [`ScriptRegistry`].
    Registered(&'a str),
}

/// Which capabilities to inject for an invocation (per-request, opt-in).
///
/// The driver-backed capabilities are named in [`io`](Self::io) (their wrappers come from the
/// host's registered [`CapabilityDef`]s); the in-engine `http`/`sys` still carry their
/// config here. Under [`Profile::Deterministic`] every I/O capability is withheld regardless
/// (the boundary is enforced by the engine, not trusted here); the one exception is `http`
/// served by a caller-supplied deterministic (fixture) `HttpTransport`.
#[derive(Debug, Clone, Copy)]
pub struct CapabilitySet<'a> {
    /// Allowed hosts for the `http` HTTP client (empty = `http` disabled).
    #[cfg(feature = "http")]
    pub allowed_hosts: &'a [String],
    /// `$std` env/secrets context.
    pub sys: Option<&'a SysConfig>,
    /// Names of registered capabilities (from the host's builder registry) to enable for this
    /// invocation. A registered def's wrapper is injected only if its name appears here — the
    /// embedder's opt-in gate for every composed capability. The connection + credentials live in
    /// the def's in-process [`crate::Egress`] backend.
    pub io: &'a [&'a str],
}

impl CapabilitySet<'_> {
    /// An empty set — no capabilities requested (the natural default for the deterministic
    /// profile, where I/O is withheld anyway).
    pub const NONE: CapabilitySet<'static> = CapabilitySet {
        #[cfg(feature = "http")]
        allowed_hosts: &[],
        sys: None,
        io: &[],
    };
}

/// One execution request.
///
/// `#[non_exhaustive]`: construct via [`Invocation::inline`] / [`Invocation::registered`] and
/// the builder setters, never a struct literal. This makes additive fields backward-compatible
/// for external consumers (see
/// `crates/runlet-core/CONSUMER_NOTES.md` item #2).
#[non_exhaustive]
pub struct Invocation<'a> {
    /// Inline source or a registry key.
    pub code: CodeRef<'a>,
    /// Opaque JSON context, passed straight to `QuickJS` (validated as JSON by the caller).
    pub context_json: &'a str,
    /// Capability + determinism profile.
    pub profile: Profile,
    /// Capabilities to inject (subject to the profile).
    pub caps: CapabilitySet<'a>,
    /// Partition/tenant namespace for the bytecode cache key. Identical source under different
    /// namespaces gets separate cache entries (no cross-tenant dedup / compile-timing leak).
    /// `None` = global. Typically the caller's partition key.
    pub cache_namespace: Option<&'a str>,
    /// Per-request diagnostic-log level floor override (D6/OQ2). `None` uses the host's configured
    /// `EngineConfig.log_level`; a caller lowers it (e.g. the HTTP front's `log_level` request field)
    /// to get `debug`/`trace` for one invocation while the default stays `info`+.
    pub log_level: Option<LogLevel>,
    /// Resolved default currency for `$` / `money` construction (`config.currency` else the operator
    /// `default_currency`). `None` leaves the construction cascade fallback unset.
    pub default_currency: Option<&'a str>,
    /// The transport serving `$std.http` for this invocation. `None` = the live, SSRF-guarded
    /// client (only under [`Profile::Full`]). A transport whose
    /// [`HttpTransport::is_deterministic`] is `true` (e.g. a test fixture) also keeps `http`
    /// under [`Profile::Deterministic`]; a non-deterministic one never does.
    #[cfg(feature = "http")]
    pub http_transport: Option<Arc<dyn HttpTransport>>,
}

impl fmt::Debug for Invocation<'_> {
    #[expect(
        clippy::renamed_function_params,
        reason = "descriptive name over the trait's terse `f`, matching the crate's min-ident lint"
    )]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let base = &mut formatter.debug_struct("Invocation");
        let fields = base
            .field("code", &self.code)
            .field("context_json", &self.context_json)
            .field("profile", &self.profile)
            .field("caps", &self.caps)
            .field("cache_namespace", &self.cache_namespace)
            .field("log_level", &self.log_level)
            .field("default_currency", &self.default_currency);
        #[cfg(feature = "http")]
        let all = fields.field("http_transport", &self.http_transport.is_some());
        #[cfg(not(feature = "http"))]
        let all = fields;
        all.finish()
    }
}

impl<'a> Invocation<'a> {
    /// An invocation from inline source + JSON context, defaulting to [`Profile::Full`], no
    /// capabilities ([`CapabilitySet::NONE`]), and the global (unnamespaced)
    /// bytecode cache. Refine with the builder setters.
    #[must_use]
    pub const fn inline(source: &'a str, context_json: &'a str) -> Self {
        Self::with_defaults(CodeRef::Inline(source), context_json)
    }

    /// An invocation from a registry key + JSON context, with the same defaults as
    /// [`inline`](Self::inline).
    #[must_use]
    pub const fn registered(key: &'a str, context_json: &'a str) -> Self {
        Self::with_defaults(CodeRef::Registered(key), context_json)
    }

    /// Shared constructor: all optionals at their defaults.
    #[must_use]
    const fn with_defaults(code: CodeRef<'a>, context_json: &'a str) -> Self {
        Self {
            code,
            context_json,
            profile: Profile::Full,
            caps: CapabilitySet::NONE,
            cache_namespace: None,
            log_level: None,
            default_currency: None,
            #[cfg(feature = "http")]
            http_transport: None,
        }
    }

    /// Sets the capability + determinism profile.
    #[must_use]
    pub const fn profile(mut self, profile: Profile) -> Self {
        self.profile = profile;
        self
    }

    /// Sets the capabilities to inject (subject to the profile).
    #[must_use]
    pub const fn caps(mut self, caps: CapabilitySet<'a>) -> Self {
        self.caps = caps;
        self
    }

    /// Sets the bytecode-cache partition namespace (per-tenant cache isolation).
    #[must_use]
    pub const fn cache_namespace(mut self, namespace: &'a str) -> Self {
        self.cache_namespace = Some(namespace);
        self
    }

    /// Overrides the diagnostic-log level floor for this request (D6/OQ2), e.g. to get
    /// `debug`/`trace` for one invocation.
    #[must_use]
    pub const fn log_level(mut self, level: LogLevel) -> Self {
        self.log_level = Some(level);
        self
    }

    /// Sets the resolved default currency for `$` / `money` construction (the cascade fallback).
    #[must_use]
    pub const fn default_currency(mut self, currency: &'a str) -> Self {
        self.default_currency = Some(currency);
        self
    }

    /// Supplies the transport serving `$std.http` for this invocation (in place of the live
    /// client). A deterministic transport also keeps `http` under [`Profile::Deterministic`].
    #[cfg(feature = "http")]
    #[must_use]
    pub fn http_transport(mut self, transport: Arc<dyn HttpTransport>) -> Self {
        self.http_transport = Some(transport);
        self
    }
}

/// The result of an execution.
///
/// Carries the handler outcome, the declarative `emit` effects, and the drained
/// per-capability metrics. Each [`Effect`] pairs a routing `kind` tag with an opaque JSON
/// `value` the consumer interprets ("logic proposes, the engine disposes"); the effects are
/// captured on both the success and error paths.
#[derive(Debug)]
pub struct Outcome {
    /// Handler envelope (`{data,error}` JSON) or a classified engine error.
    pub result: ExecOutcome,
    /// Tagged effects appended via `emit(kind, value)`, in call order.
    pub effects: Vec<Effect>,
    /// Diagnostic log entries appended via `log.<level>(...)`, in call order, captured on both the
    /// success and error paths (capture-on-failure). Outside the reproducible `result`/`effects`
    /// contract; the consumer routes them to a sink (edge-side).
    pub logs: Vec<LogEntry>,
    /// Per-capability operation metrics.
    pub metrics: ExecMetrics,
}

/// In-engine capability metrics drained from one execution (`http`).
///
/// Composed capabilities run in the backend their def binds (an
/// [`Egress`](crate::egress::Egress) implementation), not the engine, so the consumer drains
/// their metrics straight from that backend; they don't ride here.
#[derive(Debug, Default)]
// With no in-engine capability the struct is empty, so it can (and per the lint must) be
// `Copy`; with `http` it holds a `Vec` and cannot.
#[cfg_attr(not(feature = "http"), derive(Clone, Copy))]
pub struct ExecMetrics {
    /// HTTP (`http`) request metrics.
    #[cfg(feature = "http")]
    pub http: Vec<HttpMetric>,
}

/// Resolved script source — borrowed (inline) or owned (a registry `Arc<str>` kept alive
/// for the duration of the call).
enum ResolvedSource<'a> {
    /// Inline source borrowed from the invocation.
    Borrowed(&'a str),
    /// Source resolved from the registry, owned for the call.
    Owned(Arc<str>),
}

impl ResolvedSource<'_> {
    /// The source text.
    fn as_str(&self) -> &str {
        match self {
            Self::Borrowed(source) => source,
            Self::Owned(source) => source,
        }
    }
}

/// Serializes a resolved table once, for lending to every request.
fn table_json(table: &CurrencyTable) -> Arc<str> {
    Arc::from(table.to_json())
}

impl LogicHost {
    /// Builds a host from a runtime pool, the script registry, and the engine [`HostSettings`],
    /// with **no** registered capabilities (the deterministic / `http`-only host). To
    /// compose capabilities, use [`builder`](Self::builder).
    #[must_use]
    pub fn new(pool: JsPool, registry: Arc<ScriptRegistry>, settings: HostSettings) -> Self {
        Self {
            pool,
            limits: settings.limits,
            allow_private_targets: settings.allow_private_targets,
            registry,
            capabilities: CapabilityRegistry::default(),
            currency_table: settings.currencies.map(|table| table_json(&table)),
        }
    }

    /// Starts composing a host from a set of [`CapabilityDef`]s (D1). The built value is a single
    /// non-generic [`LogicHost`] — capabilities are held as data (a `Vec`/`HashMap`), never a type
    /// parameter per capability — so adding or removing a capability never changes a downstream
    /// signature. See [`LogicHostBuilder`].
    #[must_use]
    pub const fn builder(
        pool: JsPool,
        registry: Arc<ScriptRegistry>,
        settings: HostSettings,
    ) -> LogicHostBuilder {
        LogicHostBuilder {
            pool,
            registry,
            settings,
            capabilities: Vec::new(),
        }
    }

    /// The composed capability registry (the mux routing table + registered defs).
    #[must_use]
    pub const fn capabilities(&self) -> &CapabilityRegistry {
        &self.capabilities
    }

    /// The script registry, for a consumer that resolves keys itself (e.g. to size or
    /// pre-validate the source before invoking).
    #[must_use]
    pub fn registry(&self) -> &ScriptRegistry {
        &self.registry
    }

    /// The engine sandbox limits.
    #[must_use]
    pub const fn limits(&self) -> &EngineConfig {
        &self.limits
    }

    /// A snapshot of the compiled-bytecode cache's activity (resident entries + hit/miss/store
    /// counters) — for metrics / observability of the autonomous size-gated caching.
    #[must_use]
    pub fn bytecode_cache_stats(&self) -> BytecodeCacheStats {
        self.pool.bytecode_cache().stats()
    }

    /// A snapshot of runtime-pool liveness (configured size, idle, in-flight) — for
    /// operability gauges and for a consumer to drive its own graceful-drain loop.
    #[must_use]
    pub fn pool_stats(&self) -> PoolStats {
        self.pool.stats()
    }

    /// Begins graceful teardown: subsequent [`run`](Self::run) calls are rejected with
    /// [`EngineError::ShuttingDown`], and the warm runtime pool is disposed (in-flight
    /// executions finish and dispose their own runtime on release).
    ///
    /// This is a **surface-agnostic primitive**: signal handling and in-flight draining stay
    /// with the consumer. A typical sequence is `host.shutdown()`, then poll
    /// [`pool_stats`](Self::pool_stats) until `in_flight` reaches zero (bounded by the
    /// wall-clock cap) before exiting. Because each capability uses a fresh per-request connection (torn down
    /// at request end), no long-lived driver connections outlive the host. Idempotent; cheap.
    pub fn shutdown(&self) {
        self.pool.shutdown();
    }

    /// Executes one [`Invocation`] on a pooled runtime.
    ///
    /// # Errors
    ///
    /// Returns an [`EngineError`] for a pre-execution failure that yields no outcome: a
    /// `CodeRef::Registered` miss ([`EngineError::ScriptNotFound`]), a pool/runtime
    /// acquisition failure, or context creation ([`EngineError::Internal`]). Every
    /// in-execution failure is carried in `Outcome.result` as [`ExecOutcome::Error`].
    #[expect(
        clippy::needless_pass_by_value,
        reason = "the port takes the invocation by value so its signature stays stable when a \
                  future non-`Copy` field is added (`Invocation` is `#[non_exhaustive]`)"
    )]
    pub fn run(&self, inv: Invocation<'_>) -> Result<Outcome, EngineError> {
        if !self.pool.is_accepting() {
            return Err(EngineError::ShuttingDown);
        }

        let source = match inv.code {
            CodeRef::Inline(source) => ResolvedSource::Borrowed(source),
            CodeRef::Registered(key) => {
                ResolvedSource::Owned(self.registry.get(key).ok_or_else(|| {
                    EngineError::ScriptNotFound(format!("no registered script for key `{key}`"))
                })?)
            }
        };

        let runtime = self
            .pool
            .acquire()
            .map_err(|err| EngineError::Internal(err.to_string()))?;

        // Scope `params` so its borrow of `runtime` ends before the runtime is released.
        let exec = {
            let params = ExecParams {
                runtime: &runtime,
                bytecode_cache: Some(self.pool.bytecode_cache()),
                surface: self.pool.surface(),
                cache_namespace: inv.cache_namespace,
                script: source.as_str(),
                context_json: inv.context_json,
                timeout: self.limits.timeout(),
                profile: inv.profile,
                #[cfg(feature = "http")]
                allowed_hosts: inv.caps.allowed_hosts,
                #[cfg(feature = "http")]
                http_transport: inv.http_transport.as_ref(),
                sys_config: inv.caps.sys,
                registry: Some(&self.capabilities),
                enabled_io: inv.caps.io,
                default_currency: inv.default_currency,
                currency_table: self.currency_table.as_deref(),
                max_ops: self.limits.max_ops,
                max_emit_kind_len: self.limits.max_emit_kind_len,
                // The per-request override (D6/OQ2) else the host's configured floor.
                log_level: inv.log_level.unwrap_or(self.limits.log_level),
                max_log_entries: self.limits.max_log_entries,
                max_log_entry_bytes: self.limits.max_log_entry_bytes,
                max_log_total_bytes: self.limits.max_log_total_bytes,
                max_output_size: self.limits.max_output_size,
                allow_private_targets: self.allow_private_targets,
                // `*` honored only as explicit opt-in, never in SSRF-relaxed debug mode.
                #[cfg(feature = "http")]
                wildcard_hosts_allowed: self.limits.allow_wildcard_hosts
                    && !self.allow_private_targets,
            };
            engine::run(&params)
        };
        self.pool.release(runtime);

        let result = exec?;
        Ok(Outcome {
            result: result.outcome,
            effects: result.effects,
            logs: result.logs,
            metrics: ExecMetrics {
                #[cfg(feature = "http")]
                http: result.http_metrics,
            },
        })
    }
}

/// Composes a [`LogicHost`] from [`CapabilityDef`]s (D1).
///
/// Capabilities accumulate as data; [`build`](Self::build) collapses them into a single
/// non-generic [`LogicHost`] — there is deliberately no capability type parameter, so a
/// downstream signature never changes when the capability set does.
pub struct LogicHostBuilder {
    /// Pre-warmed runtime pool for the built host.
    pool: JsPool,
    /// Script registry for `CodeRef::Registered` resolution.
    registry: Arc<ScriptRegistry>,
    /// Engine sandbox limits + the SSRF-relax flag.
    settings: HostSettings,
    /// Accumulated capability definitions, in registration order.
    capabilities: Vec<CapabilityDef>,
}

impl fmt::Debug for LogicHostBuilder {
    #[expect(
        clippy::renamed_function_params,
        reason = "descriptive name over the trait's terse `f`, matching the crate's min-ident lint"
    )]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LogicHostBuilder")
            .field("limits", &self.settings.limits)
            .field("capabilities", &self.capabilities)
            .finish_non_exhaustive()
    }
}

impl LogicHostBuilder {
    /// Registers a capability. Duplicate names are rejected at [`build`](Self::build), not here,
    /// so the whole set is reported together.
    #[must_use]
    pub fn capability(mut self, def: CapabilityDef) -> Self {
        self.capabilities.push(def);
        self
    }

    /// Registers every capability in an iterator.
    #[must_use]
    pub fn capabilities<I: IntoIterator<Item = CapabilityDef>>(mut self, defs: I) -> Self {
        self.capabilities.extend(defs);
        self
    }

    /// Builds the host, validating the capability set (D1: duplicate names and backend-less defs
    /// fail here, before any request is served).
    ///
    /// # Errors
    ///
    /// Returns [`RegistryError`] if two capabilities share a name or one has no backend.
    pub fn build(self) -> Result<LogicHost, RegistryError> {
        let capabilities = CapabilityRegistry::build(self.capabilities)?;
        Ok(LogicHost {
            pool: self.pool,
            limits: self.settings.limits,
            allow_private_targets: self.settings.allow_private_targets,
            registry: self.registry,
            capabilities,
            currency_table: self.settings.currencies.as_ref().map(table_json),
        })
    }
}

/// D1 compile-time guard: the built value is a single, non-generic [`LogicHost`]. This function
/// exists only to be type-checked — its signature names `LogicHost` with **no** capability type
/// parameter, so a future refactor that reintroduced a `LogicHost<Db, Http, …>` generic would
/// fail to compile here (and, more importantly, in every consumer's signatures). Never called.
#[expect(
    dead_code,
    reason = "D1 type-level guard: proves LogicHost stays non-generic over capabilities"
)]
const fn assert_logic_host_is_not_capability_generic(host: LogicHost) -> LogicHost {
    host
}
