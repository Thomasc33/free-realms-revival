//! The card game's rules engine. The rules are the client's own card scripts: every card, action
//! and rule is data in `tcg/data/archetypes`. The host points the server at a client folder; the
//! scripts themselves are never part of this repository. [`script`] reads them;
//! [`known`] tells which cards the engine can run; [`table`] holds what lies on the table of one
//! match and [`world`] what the scripts know of it; [`run`] plays a turn and [`play`] the match.
mod battle;
pub mod known;
pub mod play;
#[cfg(test)]
mod replay;
mod moves;
mod reveal;
pub mod run;
pub mod script;
pub mod table;
pub mod world;
