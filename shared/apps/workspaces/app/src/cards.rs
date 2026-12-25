#![cfg_attr(windows, windows_subsystem = "windows")]
//! Cards in the corner for chats that need you. A card shows and jumps; it
//! never approves. The program ends when no chat needs you.
#![allow(unsafe_code)]

#[cfg(windows)]
mod corner;

fn main() {
    #[cfg(windows)]
    let _ = corner::run();
}
