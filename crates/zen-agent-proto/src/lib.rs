pub const PROTO_BOUNDARY_PHASE: &str = "p2-m3-transcript-stream";

pub mod control {
    tonic::include_proto!("zenagent.control.v1");
}

pub const FILE_DESCRIPTOR_SET: &[u8] =
    tonic::include_file_descriptor_set!("zen_agent_control_plane");
