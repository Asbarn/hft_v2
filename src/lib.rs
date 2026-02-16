#[cfg(feature = "count-alloc")]
use alloc_counter::AllocCounterSystem;

#[cfg(feature = "count-alloc")]
#[global_allocator]
static A: AllocCounterSystem = AllocCounterSystem;

pub mod core;
pub mod config;
pub mod logging;
pub mod feed;
pub mod book;
pub mod execution;
pub mod risk;
pub mod strategy;
pub mod engine;
pub mod signals;
pub mod paper;
