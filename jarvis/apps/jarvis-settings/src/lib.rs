//! Jarvis settings: brains, engines, models folder, model checker, storage and
//! headless engine control. All state is saved in Jarvis's own settings file,
//! never in the LyfeOS settings file.

pub mod app;
pub mod backend;
pub mod browser;
pub mod catalog;
pub mod download;
pub mod echo_control;
pub mod echo_jobs;
pub mod engine;
pub mod hardware;
pub mod monitor;
pub mod pet;
pub mod release;
pub mod scanner;
pub mod server;
pub mod settings;
pub mod startup;
pub mod storage;
pub mod ui;
pub mod update;
