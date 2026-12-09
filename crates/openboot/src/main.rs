#![no_std]
#![no_main]

extern crate alloc;

mod clock;
mod config;
mod fs;
mod logger;
mod scan;

use uefi::prelude::*;

#[entry]
fn main() -> Status {
    logger::init();
    Status::SUCCESS
}
