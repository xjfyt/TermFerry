//! Authenticated SSH transports shared by desktop channels. Web gateways use
//! `connect_stream` on a pre-authorized socket and do not share desktop leases.

mod channels;
mod forward;
mod keypair;
mod os;
mod resources;
mod transport;

pub use channels::Pty;
pub use forward::{Forward, Tunnel};
pub use keypair::PublicIdentity;
pub use resources::{ProcessUsage, ResourceMetrics, ResourceSample, ResourceUnsupported};
pub use transport::{
    Auth, Challenge, Config, ConnectFailure, PromptHandler, Session, SessionPool, connect,
    connect_stream, connect_with_keepalive, probe,
};
