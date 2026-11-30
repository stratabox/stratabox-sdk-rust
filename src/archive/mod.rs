//! Directory `.tar.gz` packing, safe tar extraction, and archive input resolution.

mod extract;
mod pack;
mod source;
mod validate;

#[cfg(test)]
mod tests;

pub use extract::safe_extract_tar_bytes;
pub use pack::pack_dir_to_tar_gz;
pub use source::{resolve_archive_source, ArchiveSource};
