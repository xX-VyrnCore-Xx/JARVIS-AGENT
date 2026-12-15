//! Ports (REQ-CORE-003): the interfaces the Core depends on. They are plain traits with no I/O
//! types, so domain logic and its unit tests run without network, database or native UI.

use std::future::Future;
use std::pin::Pin;

use crate::{Clock, Decision};

/// A boxed future, so ports stay object safe.
pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A port failure with a stable code; never carries secrets or stack traces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortError {
    /// Stable code.
    pub code: &'static str,
    /// Whether retrying may succeed.
    pub retryable: bool,
}

/// Text generation (NIM, local model, Claude behind the budget gate).
pub trait InferencePort: Send + Sync {
    /// Completes `prompt`. Implementations enforce policy, quota and budget themselves.
    fn complete<'a>(&'a self, prompt: &'a str) -> BoxFut<'a, Result<String, PortError>>;
}

/// Long-term memory (arrives in M05; the contract is fixed now).
pub trait MemoryPort: Send + Sync {
    /// Stores a record and returns its id.
    fn remember<'a>(&'a self, text: &'a str) -> BoxFut<'a, Result<String, PortError>>;
    /// Returns up to `limit` records relevant to `query`.
    fn recall<'a>(
        &'a self,
        query: &'a str,
        limit: usize,
    ) -> BoxFut<'a, Result<Vec<String>, PortError>>;
}

/// Authorization decisions; failures must be treated as denial by callers.
pub trait Authorizer: Send + Sync {
    /// Decides whether `principal` may perform `action`.
    fn authorize<'a>(
        &'a self,
        principal: &'a str,
        action: &'a str,
    ) -> BoxFut<'a, Result<Decision, PortError>>;
}

/// Tool execution (arrives in M04).
pub trait ToolPort: Send + Sync {
    /// Invokes a registered tool with an opaque argument string.
    fn invoke<'a>(
        &'a self,
        tool: &'a str,
        arguments: &'a str,
    ) -> BoxFut<'a, Result<String, PortError>>;
}

/// Event publication to the ordered log.
pub trait EventPublisher: Send + Sync {
    /// Publishes an event for `aggregate` and returns its cursor.
    fn publish<'a>(
        &'a self,
        aggregate: &'a str,
        event_type: &'a str,
        payload: &'a [u8],
    ) -> BoxFut<'a, Result<u64, PortError>>;
}

/// Everything a use case needs, bundled for dependency injection.
pub struct Ports<'a> {
    /// Text generation.
    pub inference: &'a dyn InferencePort,
    /// Memory.
    pub memory: &'a dyn MemoryPort,
    /// Authorization.
    pub authorizer: &'a dyn Authorizer,
    /// Tools.
    pub tools: &'a dyn ToolPort,
    /// Event log.
    pub events: &'a dyn EventPublisher,
    /// Time.
    pub clock: &'a dyn Clock,
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    //! Test doubles live here, in a test-only module: production code never sees them.
    use std::sync::Mutex;

    use super::*;
    use time::OffsetDateTime;

    struct Deny;
    impl Authorizer for Deny {
        fn authorize<'a>(
            &'a self,
            _: &'a str,
            _: &'a str,
        ) -> BoxFut<'a, Result<Decision, PortError>> {
            Box::pin(async { Ok(Decision::DenyDefault) })
        }
    }
    struct Down;
    impl InferencePort for Down {
        fn complete<'a>(&'a self, _: &'a str) -> BoxFut<'a, Result<String, PortError>> {
            Box::pin(async {
                Err(PortError {
                    code: "inference.unavailable",
                    retryable: true,
                })
            })
        }
    }
    struct Mem(Mutex<Vec<String>>);
    impl MemoryPort for Mem {
        fn remember<'a>(&'a self, t: &'a str) -> BoxFut<'a, Result<String, PortError>> {
            Box::pin(async move {
                let mut v = self.0.lock().unwrap();
                v.push(t.to_owned());
                Ok(v.len().to_string())
            })
        }
        fn recall<'a>(
            &'a self,
            q: &'a str,
            n: usize,
        ) -> BoxFut<'a, Result<Vec<String>, PortError>> {
            Box::pin(async move {
                Ok(self
                    .0
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|x| x.contains(q))
                    .take(n)
                    .cloned()
                    .collect())
            })
        }
    }
    struct Tools;
    impl ToolPort for Tools {
        fn invoke<'a>(&'a self, t: &'a str, a: &'a str) -> BoxFut<'a, Result<String, PortError>> {
            Box::pin(async move { Ok(format!("{t}:{a}")) })
        }
    }
    struct Events;
    impl EventPublisher for Events {
        fn publish<'a>(
            &'a self,
            _: &'a str,
            _: &'a str,
            _: &'a [u8],
        ) -> BoxFut<'a, Result<u64, PortError>> {
            Box::pin(async { Ok(1) })
        }
    }
    struct Fixed;
    impl Clock for Fixed {
        fn now(&self) -> OffsetDateTime {
            OffsetDateTime::UNIX_EPOCH
        }
    }

    /// A use case written only against ports: recall, ask, remember; deterministic fallback when the
    /// provider is down (REQ-RUN-002/VIS-005 shape).
    async fn answer(p: &Ports<'_>, who: &str, q: &str) -> Result<String, PortError> {
        if !p.authorizer.authorize(who, "chat").await?.is_allowed() {
            return Err(PortError {
                code: "policy.denied",
                retryable: false,
            });
        }
        let ctx = p.memory.recall(q, 3).await?;
        let reply = match p.inference.complete(&format!("{q} {ctx:?}")).await {
            Ok(r) => r,
            Err(e) if e.retryable => format!("(offline) {}", p.tools.invoke("echo", q).await?),
            Err(e) => return Err(e),
        };
        p.memory.remember(&reply).await?;
        p.events
            .publish("conv", "answered", reply.as_bytes())
            .await?;
        Ok(reply)
    }

    #[test]
    fn use_cases_run_against_ports_without_network_or_ui() {
        let (deny, down, mem, tools, ev, clk) =
            (Deny, Down, Mem(Mutex::new(vec![])), Tools, Events, Fixed);
        let ports = Ports {
            inference: &down,
            memory: &mem,
            authorizer: &deny,
            tools: &tools,
            events: &ev,
            clock: &clk,
        };
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        let mut f = Box::pin(async {
            let denied = answer(&ports, "p", "hi").await;
            assert_eq!(denied.unwrap_err().code, "policy.denied");
            assert_eq!(ports.clock.now(), OffsetDateTime::UNIX_EPOCH);
        });
        // Every port future here is immediately ready, so one poll completes the use case.
        assert!(f.as_mut().poll(&mut cx).is_ready());
    }

    #[test]
    fn provider_outage_leaves_deterministic_features_available() {
        struct Allow;
        impl Authorizer for Allow {
            fn authorize<'a>(
                &'a self,
                _: &'a str,
                _: &'a str,
            ) -> BoxFut<'a, Result<Decision, PortError>> {
                Box::pin(async { Ok(Decision::Allow) })
            }
        }
        let (allow, down, mem, tools, ev, clk) =
            (Allow, Down, Mem(Mutex::new(vec![])), Tools, Events, Fixed);
        let ports = Ports {
            inference: &down,
            memory: &mem,
            authorizer: &allow,
            tools: &tools,
            events: &ev,
            clock: &clk,
        };
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        let mut f = Box::pin(answer(&ports, "p", "hi"));
        let std::task::Poll::Ready(r) = f.as_mut().poll(&mut cx) else {
            panic!("not ready")
        };
        assert_eq!(r.unwrap(), "(offline) echo:hi");
        assert_eq!(mem.0.lock().unwrap().len(), 1);
    }
}
