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

#[cfg(any(test, feature = "pg_test"))]
#[pgrx::pg_schema]
mod tests {
    use pgrx::prelude::*;

    #[pg_test]
    fn test_extension_loads() {
        assert_eq!(1 + 1, 2);
    }

    #[pg_test]
    fn test_type_map_int4() {
        use crate::type_map::pg_type_to_vortex_dtype;
        let dtype = pg_type_to_vortex_dtype(unsafe { pgrx::pg_sys::INT4OID }, false).unwrap();
        let _ = format!("{:?}", dtype);
    }
}

#[cfg(test)]
pub mod pg_test {
    pub fn setup(_options: Vec<&str>) {}

    pub fn postgresql_conf_options() -> Vec<&'static str> {
        vec![]
    }
}
