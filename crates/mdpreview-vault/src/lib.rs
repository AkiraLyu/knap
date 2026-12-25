pub mod embed;
pub mod index;

pub use embed::{EmbedStats, expand_document_embeds, resolve_media_path};
pub use index::{VaultEntry, VaultIndex, detect_vault_root};
