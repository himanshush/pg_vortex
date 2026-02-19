use pgrx::prelude::*;
use pgrx::pg_sys;

/// Called from _PG_init to register our ProcessUtility hook.
pub fn init_copy_handler() {
    // TODO(agent-4/5): register ProcessUtility_hook
    pgrx::log!("pg_vortex: copy handler registered (stub)");
}
