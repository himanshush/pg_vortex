/// Options parsed from COPY WITH (...) clause.
pub struct VortexCopyOptions {
    pub compression: Compression,
    pub chunk_size: usize,
    pub row_group_size: usize,
}

#[derive(Debug, Clone, Copy)]
pub enum Compression {
    None,
    Lz4,
    Zstd,
}

impl Default for VortexCopyOptions {
    fn default() -> Self {
        Self {
            compression: Compression::Zstd,
            chunk_size: 122_880,
            row_group_size: 1_000_000,
        }
    }
}

impl VortexCopyOptions {
    /// Parse options from a list of DefElem nodes (from COPY WITH clause).
    pub fn from_options(_options: &[String]) -> Self {
        // TODO(agent-3): implement full option parsing
        Self::default()
    }
}
