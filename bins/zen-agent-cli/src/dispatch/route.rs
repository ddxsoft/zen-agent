use crate::args::CanonicalCommand;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DispatchRoute {
    pub domain: &'static str,
    pub action: &'static str,
}

impl DispatchRoute {
    pub const fn new(domain: &'static str, action: &'static str) -> Self {
        Self { domain, action }
    }
}

pub fn route_command(command: &CanonicalCommand) -> Option<DispatchRoute> {
    match command {
        CanonicalCommand::Daemon(command) => Some(DispatchRoute::new(
            "daemon",
            match command {
                crate::args::DaemonCommand::Status => "status",
                crate::args::DaemonCommand::Start => "start",
                crate::args::DaemonCommand::Stop => "stop",
            },
        )),
        CanonicalCommand::Auth(command) => Some(super::auth::route(command)),
        CanonicalCommand::Team(_) => Some(DispatchRoute::new("team", "audit-export")),
        CanonicalCommand::Chat(_) => Some(super::chat::route_chat()),
        CanonicalCommand::Ask(_) => Some(super::chat::route_ask()),
        CanonicalCommand::Session(command) => Some(super::session::route(command)),
        CanonicalCommand::Task(command) => Some(super::task::route(command)),
        CanonicalCommand::Skill(command) => Some(super::skills::route(command)),
        CanonicalCommand::Mcp(command) => Some(super::mcp::route(command)),
        CanonicalCommand::Channel(command) => Some(super::channels::route(command)),
        CanonicalCommand::Knowledge(command) => Some(super::knowledge::route(command)),
        CanonicalCommand::Scheduler(command) => Some(super::scheduler::route(command)),
        CanonicalCommand::Ops(command) => Some(super::ops::route(command)),
        CanonicalCommand::Config(command) => Some(super::config::route(command)),
        CanonicalCommand::Program(command) => Some(super::program::route(command)),
        CanonicalCommand::Call(_) => Some(DispatchRoute::new("call", "invoke")),
        CanonicalCommand::Completions(_) => None,
    }
}
