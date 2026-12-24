//! The servers and the headless client as library calls, for the mobile client (`mobile/net`):
//! iOS starts no other programs. These are the binaries' own sources, so desktop and phone run
//! the same code; each `run` takes the options its command line takes.
#![allow(dead_code)]

#[path = "bin/osfr-bot.rs"]
pub mod bot;
#[path = "bin/osfr-gateway.rs"]
pub mod gateway;
#[path = "bin/osfr-login.rs"]
pub mod login;
