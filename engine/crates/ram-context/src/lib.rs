//! Project memory: the `AGENTS.md` and `CLAUDE.md` files a session reads, in order and bounded.

mod error;
mod memory;

pub use error::ContextError;
pub use memory::AGENTS_FILE;
pub use memory::MAX_MEMORY_BYTES;
pub use memory::MEMORY_FILE;
pub use memory::MemoryChain;
pub use memory::MemoryFile;
pub use memory::MemorySource;
