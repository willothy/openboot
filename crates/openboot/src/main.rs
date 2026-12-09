#![no_std]
#![no_main]

extern crate alloc;

mod clock;
mod config;
mod display;
mod drivers;
mod fs;
mod input;
mod launch;
mod logger;
mod scan;
mod system;

use uefi::prelude::*;

#[entry]
fn main() -> Status {
    logger::init();
    Status::SUCCESS
}
