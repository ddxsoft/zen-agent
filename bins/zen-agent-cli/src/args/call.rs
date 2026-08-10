//! Typed arguments for the retained low-level `call` command.

#[derive(Debug)]
pub struct CallArgs {
    pub method: String,
    pub params: String,
}
