#![allow(unused)]

use pgrx::prelude::*;

mod copy_handler;
mod error;
mod options;
mod reader;
mod type_map;
mod writer;

pgrx::pg_module_magic!();

#[pg_guard]
pub unsafe extern "C-unwind" fn _PG_init() {
    copy_handler::init_copy_handler();
}

// SQL usage:
//   COPY table TO 'file.vortex' (FORMAT vortex);
//   COPY table FROM 'file.vortex' (FORMAT vortex);
