use std::net::{IpAddr, Ipv4Addr, SocketAddr};

#[test]
fn default_bind_address_uses_localhost_grpc_port() {
    assert_eq!(
        zen_agent_service::config::default_bind_address(),
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 50_051),
    );
}

#[test]
fn default_database_url_uses_workspace_state_file() {
    assert_eq!(
        zen_agent_service::config::default_database_url(),
        "sqlite://./.zen-agent/state.sqlite3".to_owned(),
    );
}
