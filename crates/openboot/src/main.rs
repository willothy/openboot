#![no_std]
#![no_main]

extern crate alloc;

mod clock;
mod fs;
mod logger;

use uefi::prelude::*;

#[entry]
fn main() -> Status {
    logger::init();
    Status::SUCCESS
}
