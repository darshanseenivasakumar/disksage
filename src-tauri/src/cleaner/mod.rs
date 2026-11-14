//! Safe deletion: the guard, preview/execute engine, logs with undo, lock
//! detection, and the administrator-only tools.

pub mod admin;
pub mod engine;
pub mod guard;
pub mod locks;
pub mod log;
