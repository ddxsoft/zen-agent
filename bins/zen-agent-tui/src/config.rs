pub const DEFAULT_SERVICE_ENDPOINT: &str = "http://127.0.0.1:50051";

pub fn service_endpoint(explicit: Option<String>) -> String {
    explicit.unwrap_or_else(|| DEFAULT_SERVICE_ENDPOINT.to_owned())
}
