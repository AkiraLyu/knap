pub mod bases;
pub mod embed;
pub mod index;
pub mod query;

pub use bases::{evaluate_base_yaml, evaluate_base_yaml_with_locale};
pub use embed::{
    EmbedStats, expand_document_embeds, expand_document_embeds_with_locale, is_image_path,
    resolve_media_path,
};
pub use index::{VaultEntry, VaultIndex, detect_vault_root, find_obsidian_vault_root};
pub use query::evaluate_query_block;
