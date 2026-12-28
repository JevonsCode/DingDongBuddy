mod files;
pub(crate) use files::{fetch_online, projected};
mod format;
pub(crate) mod http;
pub(crate) mod inbox;
pub(crate) use format::content_key;
mod persist;
mod recovery;
pub(crate) mod sharing;
pub(crate) use recovery::backup_resource;
mod view;
pub(crate) use view::{TransferAction, TransferEvent, TransferView};
#[cfg(test)]
mod tests;
