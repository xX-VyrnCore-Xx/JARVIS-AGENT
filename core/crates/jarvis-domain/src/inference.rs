//! Model registry, routing, cost policy and pricing arithmetic (REQ-ROUTE-*, REQ-CST-*, REQ-ANA-002).
//!
//! Everything here is pure: privacy and capability filters run before any scoring, cost eligibility
//! runs before ranking, and money is integer nano-USD (a price of $3 per million tokens is exactly
//! 3000 nano-USD per token) so there is no floating point anywhere.

use crate::DataClass;

/// Who serves a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Provider {
    /// Local inference (llama.cpp / ONNX Runtime); never leaves the machine.
    Local,
    /// NVIDIA NIM; free tier, rate limited, remote.
    Nim,
    /// Anthropic Claude; paid, remote, only with explicit owner opt-in and a reserved budget.
    Claude,
}

impl Provider {
    /// Stable name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Nim => "nim",
            Self::Claude => "claude",
        }
    }

    /// Parses a stable name.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "local" => Self::Local,
            "nim" => Self::Nim,
            "claude" => Self::Claude,
            _ => return None,
        })
    }

    /// Whether data leaves the machine.
    #[must_use]
    pub const fn is_remote(self) -> bool {
        !matches!(self, Self::Local)
    }
}

/// One entry of the model registry. A model that is not registered can never be selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelProfile {
    /// Provider.
    pub provider: Provider,
    /// Provider model id.
    pub model_id: String,
    /// Context window in tokens.
    pub context_tokens: u32,
    /// Supports schema-constrained (structured) output.
    pub supports_schema: bool,
    /// Highest data class this model may receive (local models may take `Sensitive`; remote never above `Internal`).
    pub max_class: DataClass,
    /// 0..=100, from benchmark evidence (never invented: zero when unmeasured).
    pub quality: u8,
    /// Observed median latency, ms (0 when unmeasured).
    pub latency_ms: u32,
    /// Terms verified as no-fee (free tier or local software).
    pub verified_free: bool,
    /// Currently usable.
    pub available: bool,
}

/// A versioned set of models.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registry {
    /// Monotonic registry version, reported with every routing decision.
    pub version: u32,
    /// Registered models.
    pub models: Vec<ModelProfile>,
}

/// How hard the task is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Complexity {
    /// Short, low-stakes: local first.
    Simple,
    /// Needs the stronger remote model.
    Complex,
}

/// Cost mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CostMode {
    /// Only verified no-fee dispatch.
    FreeOnly,
    /// Claude allowed within the configured budgets.
    ClaudeOptIn,
}

/// The owner's cost policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CostPolicy {
    /// Mode.
    pub mode: CostMode,
    /// Monthly budget, nano-USD (zero by default).
    pub monthly_limit_nano: u64,
    /// Per-request budget, nano-USD (zero by default).
    pub per_request_limit_nano: u64,
    /// Policy revision.
    pub revision: u32,
}

impl CostPolicy {
    /// The default: free only, zero budgets.
    #[must_use]
    pub const fn free_only() -> Self {
        Self {
            mode: CostMode::FreeOnly,
            monthly_limit_nano: 0,
            per_request_limit_nano: 0,
            revision: 0,
        }
    }
}

/// Why a candidate was excluded, or why it was chosen. Stable codes for audit and clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// Chosen: simple task served locally.
    LocalForSimple,
    /// Chosen: complex task on NIM.
    NimForComplex,
    /// Eligible fallback after the preferred model.
    Fallback,
    /// Excluded: model is not available.
    Unavailable,
    /// Excluded: remote provider but egress is closed.
    EgressClosed,
    /// Excluded: context classification exceeds the model's allowance.
    PrivacyClass,
    /// Excluded: context window too small.
    ContextTooSmall,
    /// Excluded: structured output required but unsupported.
    SchemaUnsupported,
    /// Excluded: not verified free and not an authorised paid provider.
    NotFree,
    /// Excluded: Claude without owner opt-in.
    ClaudeNotOptedIn,
    /// Excluded: NIM quota exhausted right now.
    QuotaExhausted,
}

impl Reason {
    /// Stable code.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::LocalForSimple => "route.local_for_simple",
            Self::NimForComplex => "route.nim_for_complex",
            Self::Fallback => "route.fallback",
            Self::Unavailable => "route.excluded.unavailable",
            Self::EgressClosed => "route.excluded.egress_closed",
            Self::PrivacyClass => "route.excluded.privacy_class",
            Self::ContextTooSmall => "route.excluded.context_too_small",
            Self::SchemaUnsupported => "route.excluded.schema_unsupported",
            Self::NotFree => "route.excluded.not_free",
            Self::ClaudeNotOptedIn => "route.excluded.claude_not_opted_in",
            Self::QuotaExhausted => "route.excluded.quota_exhausted",
        }
    }
}

/// What the router needs to know.
#[derive(Debug, Clone, Copy)]
pub struct RouteRequest {
    /// Highest classification of anything in the context.
    pub context_class: DataClass,
    /// Tokens the prompt will use.
    pub input_tokens: u32,
    /// Structured output required.
    pub needs_schema: bool,
    /// Task complexity.
    pub complexity: Complexity,
    /// Egress currently open (READY, online, not isolated).
    pub egress_open: bool,
    /// NIM has capacity right now.
    pub nim_quota_available: bool,
    /// The owner's cost policy.
    pub policy: CostPolicy,
}

/// The routing result: an ordered list of eligible models and why everything else was excluded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    /// Registry version the decision was made against.
    pub registry_version: u32,
    /// Eligible models, preferred first, each with its reason code.
    pub eligible: Vec<(ModelProfile, Reason)>,
    /// Excluded models and the reason.
    pub excluded: Vec<(ModelProfile, Reason)>,
}

impl Route {
    /// The model to try first, if any. `None` means explicitly unavailable (never a silent downgrade).
    #[must_use]
    pub fn primary(&self) -> Option<&ModelProfile> {
        self.eligible.first().map(|(m, _)| m)
    }
}

fn exclusion(m: &ModelProfile, r: &RouteRequest) -> Option<Reason> {
    if !m.available {
        return Some(Reason::Unavailable);
    }
    if m.provider.is_remote() && !r.egress_open {
        return Some(Reason::EgressClosed);
    }
    if r.context_class > m.max_class
        || (m.provider.is_remote() && r.context_class > DataClass::Internal)
    {
        return Some(Reason::PrivacyClass);
    }
    if r.input_tokens > m.context_tokens {
        return Some(Reason::ContextTooSmall);
    }
    if r.needs_schema && !m.supports_schema {
        return Some(Reason::SchemaUnsupported);
    }
    match m.provider {
        Provider::Claude if r.policy.mode != CostMode::ClaudeOptIn => {
            return Some(Reason::ClaudeNotOptedIn);
        }
        Provider::Claude => {}
        _ if !m.verified_free => return Some(Reason::NotFree),
        Provider::Nim if !r.nim_quota_available => return Some(Reason::QuotaExhausted),
        _ => {}
    }
    None
}

/// Filters by privacy, capability, availability and cost eligibility FIRST, then orders what is
/// left: local before NIM for simple tasks, NIM before local for complex ones, Claude always last
/// (never silently preferred), ties broken by quality then latency then id for determinism.
#[must_use]
pub fn route(registry: &Registry, r: &RouteRequest) -> Route {
    let mut eligible = Vec::new();
    let mut excluded = Vec::new();
    for m in &registry.models {
        match exclusion(m, r) {
            Some(why) => excluded.push((m.clone(), why)),
            None => eligible.push(m.clone()),
        }
    }
    let rank = |m: &ModelProfile| -> u8 {
        match (m.provider, r.complexity) {
            (Provider::Local, Complexity::Simple) | (Provider::Nim, Complexity::Complex) => 0,
            (Provider::Local | Provider::Nim, _) => 1,
            (Provider::Claude, _) => 2,
        }
    };
    // Simple tasks: quality only counts in coarse bands (10 points), so among models of comparable quality the
    // faster one wins; complex tasks: exact quality first. Latency 0 means "unmeasured" and sorts last.
    let band = |m: &ModelProfile| -> u8 {
        match r.complexity {
            Complexity::Simple => m.quality / 10,
            Complexity::Complex => m.quality,
        }
    };
    let latency = |m: &ModelProfile| {
        if m.latency_ms == 0 {
            u32::MAX
        } else {
            m.latency_ms
        }
    };
    eligible.sort_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then(band(b).cmp(&band(a)))
            .then(latency(a).cmp(&latency(b)))
            .then(b.quality.cmp(&a.quality))
            .then(a.model_id.cmp(&b.model_id))
    });
    let eligible = eligible
        .into_iter()
        .enumerate()
        .map(|(i, m)| {
            let why = match (i, m.provider) {
                (0, Provider::Local) => Reason::LocalForSimple,
                (0, Provider::Nim) => Reason::NimForComplex,
                _ => Reason::Fallback,
            };
            (m, why)
        })
        .collect();
    Route {
        registry_version: registry.version,
        eligible,
        excluded,
    }
}

/// Outcome of the dispatch gate (ZERO_COST_POLICY `EvaluateDispatch`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dispatch {
    /// Verified no-fee dispatch.
    AllowFree,
    /// Paid dispatch, allowed only after the budget reservation succeeds.
    AllowReserved,
    /// Denied: paid or unverified.
    DenyCost,
    /// Denied: no validated price for a paid model.
    DenyUnknownPrice,
    /// Denied: free quota exhausted.
    DenyQuota,
}

/// Decides cost eligibility before any network dispatch.
#[must_use]
pub fn evaluate_dispatch(
    model: &ModelProfile,
    policy: &CostPolicy,
    price_known: bool,
    max_cost_nano: Option<u64>,
    quota_ok: bool,
) -> Dispatch {
    match model.provider {
        Provider::Claude => {
            if policy.mode != CostMode::ClaudeOptIn
                || policy.monthly_limit_nano == 0
                || policy.per_request_limit_nano == 0
            {
                return Dispatch::DenyCost;
            }
            if !price_known {
                return Dispatch::DenyUnknownPrice;
            }
            match max_cost_nano {
                Some(c) if c <= policy.per_request_limit_nano => Dispatch::AllowReserved,
                _ => Dispatch::DenyCost,
            }
        }
        _ if !model.verified_free => Dispatch::DenyCost,
        Provider::Nim if !quota_ok => Dispatch::DenyQuota,
        _ => Dispatch::AllowFree,
    }
}

/// Per-token prices of one immutable revision, nano-USD per token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Price {
    /// Uncached input.
    pub input: u64,
    /// Output.
    pub output: u64,
    /// Cache read, if the provider prices it.
    pub cache_read: Option<u64>,
    /// Cache write, if the provider prices it.
    pub cache_write: Option<u64>,
}

/// Token counts of one attempt; each may be unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tokens {
    /// Uncached input.
    pub input: Option<u64>,
    /// Output.
    pub output: Option<u64>,
    /// Cache read.
    pub cache_read: Option<u64>,
    /// Cache write.
    pub cache_write: Option<u64>,
}

/// Calculated charge in nano-USD. `None` when a needed count or rate is unknown: unknown is never
/// reported as zero. Absent cache counts are treated as zero only when the rate is also absent.
#[must_use]
pub fn calculated_cost_nano(t: &Tokens, p: &Price) -> Option<u128> {
    let term = |n: Option<u64>, rate: Option<u64>| -> Option<u128> {
        match (n, rate) {
            (Some(n), Some(r)) => Some(u128::from(n) * u128::from(r)),
            (None | Some(0), None) => Some(0),
            _ => None,
        }
    };
    Some(
        term(t.input, Some(p.input))?
            + term(t.output, Some(p.output))?
            + term(t.cache_read, p.cache_read)?
            + term(t.cache_write, p.cache_write)?,
    )
}

/// Worst-case cost to reserve before a paid attempt: all input at the uncached rate (conservative
/// even when part would be cached) plus the full output cap. Rejects a missing output cap.
#[must_use]
pub fn worst_case_nano(
    input_tokens: u64,
    max_output_tokens: Option<u64>,
    p: &Price,
) -> Option<u64> {
    let out = max_output_tokens?;
    let total =
        u128::from(input_tokens) * u128::from(p.input) + u128::from(out) * u128::from(p.output);
    u64::try_from(total).ok()
}

/// Delay before the next attempt: exponential from `base_ms`, capped, full-jitter scaled by
/// `jitter_permille` (0..=1000) into the upper half, and never below the provider's `Retry-After`.
#[must_use]
pub fn retry_delay_ms(
    attempt: u32,
    base_ms: u64,
    cap_ms: u64,
    retry_after_ms: Option<u64>,
    jitter_permille: u32,
) -> u64 {
    let exp = base_ms.saturating_mul(1u64 << attempt.min(20)).min(cap_ms);
    let j = u64::from(jitter_permille.min(1000));
    let jittered = exp / 2 + exp / 2 * j / 1000;
    jittered.max(retry_after_ms.unwrap_or(0))
}

/// Effective NIM attempts-per-minute cap: the minimum of the owner's and the provider's known
/// limit, always strictly below 40.
#[must_use]
pub fn effective_cap(owner_cap: u32, provider_known: Option<u32>) -> u32 {
    owner_cap.min(provider_known.unwrap_or(u32::MAX)).min(39)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn m(p: Provider, id: &str, class: DataClass, q: u8, free: bool) -> ModelProfile {
        ModelProfile {
            provider: p,
            model_id: id.into(),
            context_tokens: 8000,
            supports_schema: true,
            max_class: class,
            quality: q,
            latency_ms: 100,
            verified_free: free,
            available: true,
        }
    }
    fn reg() -> Registry {
        Registry {
            version: 7,
            models: vec![
                m(
                    Provider::Local,
                    "local-small",
                    DataClass::Sensitive,
                    40,
                    true,
                ),
                m(Provider::Nim, "nim-big", DataClass::Internal, 90, true),
                m(Provider::Claude, "claude-x", DataClass::Internal, 99, false),
            ],
        }
    }
    fn req() -> RouteRequest {
        RouteRequest {
            context_class: DataClass::Internal,
            input_tokens: 100,
            needs_schema: false,
            complexity: Complexity::Simple,
            egress_open: true,
            nim_quota_available: true,
            policy: CostPolicy::free_only(),
        }
    }
    fn ids(r: &Route) -> Vec<&str> {
        r.eligible
            .iter()
            .map(|(m, _)| m.model_id.as_str())
            .collect()
    }

    #[test]
    fn simple_prefers_local_complex_prefers_nim_and_claude_is_never_silently_chosen() {
        let r = route(&reg(), &req());
        assert_eq!(ids(&r), ["local-small", "nim-big"]);
        assert_eq!(r.eligible[0].1, Reason::LocalForSimple);
        assert_eq!(r.registry_version, 7);
        let c = route(
            &reg(),
            &RouteRequest {
                complexity: Complexity::Complex,
                ..req()
            },
        );
        assert_eq!(ids(&c), ["nim-big", "local-small"]);
        assert!(
            c.excluded
                .iter()
                .any(|(m, why)| m.model_id == "claude-x" && *why == Reason::ClaudeNotOptedIn)
        );
    }

    #[test]
    fn restricted_context_never_reaches_a_remote_model_whatever_its_score() {
        let r = route(
            &reg(),
            &RouteRequest {
                context_class: DataClass::Sensitive,
                complexity: Complexity::Complex,
                ..req()
            },
        );
        assert_eq!(ids(&r), ["local-small"]);
        let secret = route(
            &reg(),
            &RouteRequest {
                context_class: DataClass::Secret,
                ..req()
            },
        );
        assert!(
            secret.primary().is_none(),
            "secret context has no eligible model at all"
        );
        let closed = route(
            &reg(),
            &RouteRequest {
                egress_open: false,
                complexity: Complexity::Complex,
                ..req()
            },
        );
        assert_eq!(ids(&closed), ["local-small"]);
    }

    #[test]
    fn unknown_unavailable_or_incompatible_models_cannot_be_selected() {
        let mut g = reg();
        g.models[0].available = false;
        g.models[1].supports_schema = false;
        let r = route(
            &g,
            &RouteRequest {
                needs_schema: true,
                ..req()
            },
        );
        assert!(r.primary().is_none());
        let mut unverified = reg();
        unverified.models[1].verified_free = false;
        let r = route(
            &unverified,
            &RouteRequest {
                complexity: Complexity::Complex,
                ..req()
            },
        );
        assert_eq!(ids(&r), ["local-small"]);
        assert!(r.excluded.iter().any(|(_, why)| *why == Reason::NotFree));
        let q = route(
            &reg(),
            &RouteRequest {
                nim_quota_available: false,
                complexity: Complexity::Complex,
                ..req()
            },
        );
        assert_eq!(ids(&q), ["local-small"]);
    }

    #[test]
    fn claude_needs_opt_in_budgets_known_price_and_a_cap_that_fits() {
        let claude = reg().models[2].clone();
        let on = CostPolicy {
            mode: CostMode::ClaudeOptIn,
            monthly_limit_nano: 5_000_000_000,
            per_request_limit_nano: 1_000_000_000,
            revision: 1,
        };
        assert_eq!(
            evaluate_dispatch(&claude, &CostPolicy::free_only(), true, Some(1), true),
            Dispatch::DenyCost
        );
        let opted_no_budget = CostPolicy {
            monthly_limit_nano: 0,
            ..on
        };
        assert_eq!(
            evaluate_dispatch(&claude, &opted_no_budget, true, Some(1), true),
            Dispatch::DenyCost
        );
        assert_eq!(
            evaluate_dispatch(&claude, &on, false, Some(1), true),
            Dispatch::DenyUnknownPrice
        );
        assert_eq!(
            evaluate_dispatch(&claude, &on, true, None, true),
            Dispatch::DenyCost
        );
        assert_eq!(
            evaluate_dispatch(&claude, &on, true, Some(2_000_000_000), true),
            Dispatch::DenyCost
        );
        assert_eq!(
            evaluate_dispatch(&claude, &on, true, Some(900_000_000), true),
            Dispatch::AllowReserved
        );
        // Paid TTS or any unverified endpoint presented as a model: denied.
        let paid_tts = m(Provider::Nim, "paid-tts", DataClass::Internal, 50, false);
        assert_eq!(
            evaluate_dispatch(&paid_tts, &on, true, Some(1), true),
            Dispatch::DenyCost
        );
        let nim = reg().models[1].clone();
        assert_eq!(
            evaluate_dispatch(&nim, &on, true, None, false),
            Dispatch::DenyQuota
        );
        assert_eq!(
            evaluate_dispatch(&nim, &on, true, None, true),
            Dispatch::AllowFree
        );
    }

    #[test]
    fn cost_arithmetic_is_exact_and_unknown_is_never_zero() {
        // Synthetic fixture: 100k input at $3/M + 20k output at $15/M = $0.30 + $0.30 = $0.60.
        let p = Price {
            input: 3_000,
            output: 15_000,
            cache_read: Some(300),
            cache_write: Some(3_750),
        };
        let t = Tokens {
            input: Some(100_000),
            output: Some(20_000),
            cache_read: Some(0),
            cache_write: Some(0),
        };
        assert_eq!(calculated_cost_nano(&t, &p), Some(600_000_000));
        let cached = Tokens {
            cache_read: Some(1_000_000),
            ..t
        };
        assert_eq!(calculated_cost_nano(&cached, &p), Some(900_000_000));
        assert_eq!(
            calculated_cost_nano(&Tokens { output: None, ..t }, &p),
            None,
            "missing count is unknown, not zero"
        );
        let no_cache_rate = Price {
            cache_read: None,
            cache_write: None,
            ..p
        };
        assert_eq!(
            calculated_cost_nano(
                &Tokens {
                    cache_read: Some(5),
                    ..t
                },
                &no_cache_rate
            ),
            None
        );
        assert_eq!(
            worst_case_nano(100_000, Some(20_000), &p),
            Some(600_000_000)
        );
        assert_eq!(
            worst_case_nano(100_000, None, &p),
            None,
            "no output cap, no reservation"
        );
    }

    #[test]
    fn backoff_honors_retry_after_stays_bounded_and_the_cap_is_below_forty() {
        for attempt in 0..8 {
            for j in [0, 500, 1000] {
                let d = retry_delay_ms(attempt, 500, 30_000, Some(7_000), j);
                assert!((7_000..=30_000).contains(&d), "{attempt} {j} {d}");
            }
        }
        assert!(retry_delay_ms(0, 500, 30_000, None, 0) >= 250);
        assert!(retry_delay_ms(30, 500, 30_000, None, 1000) <= 30_000);
        assert_eq!(effective_cap(35, None), 35);
        assert_eq!(effective_cap(100, None), 39);
        assert_eq!(effective_cap(35, Some(20)), 20);
        assert_eq!(effective_cap(0, Some(40)), 0);
    }

    #[test]
    fn nim_model_is_chosen_per_task_from_measured_quality_and_latency() {
        let mut fast = m(Provider::Nim, "fast", DataClass::Internal, 72, true);
        fast.latency_ms = 500;
        let mut strong = m(Provider::Nim, "strong", DataClass::Internal, 79, true);
        strong.latency_ms = 9000;
        let mut unmeasured = m(Provider::Nim, "unmeasured", DataClass::Internal, 75, true);
        unmeasured.latency_ms = 0;
        let mut weak = m(Provider::Nim, "weak", DataClass::Internal, 30, true);
        weak.latency_ms = 100;
        let r = Registry {
            version: 1,
            models: vec![strong, weak, unmeasured, fast],
        };
        let req = |complexity| RouteRequest {
            context_class: DataClass::Public,
            input_tokens: 10,
            needs_schema: false,
            complexity,
            egress_open: true,
            nim_quota_available: true,
            policy: CostPolicy::free_only(),
        };
        let order = |c| {
            route(&r, &req(c))
                .eligible
                .iter()
                .map(|(m, _)| m.model_id.clone())
                .collect::<Vec<_>>()
        };
        // Complex: exact measured quality decides, however slow.
        assert_eq!(
            order(Complexity::Complex),
            ["strong", "unmeasured", "fast", "weak"]
        );
        // Simple: inside the same 10-point band the faster model wins; an unmeasured latency sorts last in its band;
        // a clearly weaker model never jumps ahead just because it is quick.
        assert_eq!(
            order(Complexity::Simple),
            ["fast", "strong", "unmeasured", "weak"]
        );
    }
}
