#[cfg(feature = "count-alloc")]
use alloc_counter::AllocCounterSystem;

#[cfg(feature = "count-alloc")]
#[global_allocator]
static A: AllocCounterSystem = AllocCounterSystem;

pub mod book;
pub mod config;
pub mod core;
pub mod engine;
pub mod execution;
pub mod feed;
pub mod logging;
pub mod paper;
pub mod risk;
pub mod signals;
pub mod strategy;
