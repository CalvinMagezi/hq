//! Daemon task bodies (event worker, value bus, email triage, embeddings,
//! memory consolidation, turn recovery). hq-cli's daemon loop schedules them.

pub mod agent_worker;
pub mod email_triage;
pub mod embedding_worker;
pub mod embeddings;
pub mod instance_lock;
pub mod machine_profile;
pub mod memory;
pub mod notif_gate;
pub mod run_files;
pub mod task_state;
pub mod turn_reconciler;
pub mod user_model;
pub mod value_bus;
pub mod vault_watch;

pub use embeddings::process_embeddings;
pub use machine_profile::spawn_machine_profile_loop;
pub use memory::run_memory_cycle;
pub use value_bus::run_value_bus_delivery;
