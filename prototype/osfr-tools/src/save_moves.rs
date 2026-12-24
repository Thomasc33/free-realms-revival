//! What a transfer (`savesync`) leaves beside a `state/` folder while it changes the world, as endings
//! of that folder's name. This file is the only place for them and uses nothing else, so that
//! `savesync`, which does not depend on this crate, can include it by its path.

/// `state.ready`: the world that comes, whole and checked.
pub const READY: &str = "ready";
/// `state.replaced`: the world that was here, on its way to the backups.
pub const REPLACED: &str = "replaced";
