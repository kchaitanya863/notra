use notra_core::NotraEngine;
use std::sync::Arc;

pub struct AppState {
    pub engine: Arc<NotraEngine>,
}

impl AppState {
    pub fn new(engine: Arc<NotraEngine>) -> Self {
        Self { engine }
    }
}
