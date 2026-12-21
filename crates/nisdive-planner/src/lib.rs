//! Planner for NisDive.
//!
//! Screen text is untrusted. A local-only configuration refuses every
//! non-loopback endpoint before a socket is opened, and a transport error
//! is not retried against a second host.

#![deny(unsafe_code)]

mod endpoint;
mod http;
mod keys;
mod parse;
mod plan;
mod prompt;

#[cfg(windows)]
#[allow(unsafe_code)]
mod dpapi;

pub use endpoint::{classify_endpoint, Endpoint, Scheme};
pub use http::SocketTransport;
pub use keys::{open_home_store, AuthenticatedFileStore, KeyError, SecretStore};
pub use parse::parse_model_output;
pub use plan::{load_planner_config, Planner, PlannerConfig, Provider, SpyTransport};
pub use prompt::build_prompt;

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    EgressBlocked,
    BadEndpoint,
    BadOutput,
    Injection,
    RedirectBlocked,
    Tls,
    Transport,
    Key,
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::EgressBlocked => "local-only mode blocked a non-loopback model endpoint",
            Self::BadEndpoint => "the model endpoint is not a usable http(s) URL",
            Self::BadOutput => "the model output is not a NisDive action list",
            Self::Injection => "the model output was rejected as untrusted instruction text",
            Self::RedirectBlocked => "the model endpoint returned a redirect, which NisDive will not follow",
            Self::Tls => "this model endpoint needs TLS and the handshake did not finish",
            Self::Transport => "the model endpoint did not answer",
            Self::Key => "the saved model key could not be unsealed",
        };
        f.write_str(text)
    }
}

pub trait ModelTransport {
    fn complete(
        &mut self,
        endpoint: &Endpoint,
        path: &str,
        body: &str,
        headers: &[(&str, String)],
    ) -> Result<String, PlanError>;
}
