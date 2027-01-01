mod files;
pub(crate) use files::{fetch_online, projected};
mod format;
pub(crate) mod http;
pub(crate) mod inbox;
pub(crate) use format::content_key;
mod legacy_history;
mod persist;
mod selection;
pub(crate) use legacy_history::{HISTORY_FILE, import_history};
mod recovery;
pub(crate) mod sharing;
pub(crate) use recovery::backup_resource;
mod view;
pub(crate) use view::{TransferAction, TransferEvent, TransferView};
#[cfg(test)]
mod tests;
