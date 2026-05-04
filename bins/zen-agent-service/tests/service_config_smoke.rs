use std::net::{IpAddr, Ipv4Addr, SocketAddr};

#[test]
fn default_bind_address_uses_localhost_grpc_port() {
    assert_eq!(
        zen_agent_service::config::default_bind_address(),
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 50_051),
    );
}
