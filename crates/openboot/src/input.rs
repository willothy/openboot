use core::time::Duration;

use openboot_gfx::ui::Input;
use uefi::boot::{self, EventType, TimerTrigger, Tpl};
use uefi::proto::console::text::{Key, ScanCode};
use uefi::system;

pub fn poll() -> Option<Input> {
    loop {
        let key = system::with_stdin(|s| s.read_key()).ok().flatten()?;
        if let Some(i) = map(key) {
            return Some(i);
        }
    }
}

fn map(key: Key) -> Option<Input> {
    Some(match key {
        Key::Special(ScanCode::LEFT) => Input::Left,
        Key::Special(ScanCode::RIGHT) => Input::Right,
        Key::Special(ScanCode::UP) => Input::Up,
        Key::Special(ScanCode::DOWN) => Input::Down,
        Key::Special(ScanCode::HOME) => Input::Home,
        Key::Special(ScanCode::END) => Input::End,
        Key::Special(ScanCode::ESCAPE) => Input::Escape,
        Key::Special(ScanCode::FUNCTION_2 | ScanCode::INSERT) => Input::Options,
        Key::Printable(c) => match char::from(c) {
            '\r' | '\n' => Input::Enter,
            '\t' => Input::Options,
            'h' => Input::Left,
            'l' => Input::Right,
            'k' => Input::Up,
            'j' => Input::Down,
            c => Input::Char(c),
        },
        _ => return None,
    })
}

/// Sleeps until a key is pressed, one of `also` is signalled, or `timeout` elapses.
pub fn wait(timeout: Duration, also: &[uefi::Event]) {
    let Ok(key) = system::with_stdin(|s| s.wait_for_key_event()) else {
        boot::stall(timeout);
        return;
    };
    // SAFETY: a plain timer event with no notification function.
    let Ok(timer) = (unsafe { boot::create_event(EventType::TIMER, Tpl::APPLICATION, None, None) })
    else {
        boot::stall(timeout);
        return;
    };
    if boot::set_timer(&timer, TimerTrigger::Relative(timeout)).is_ok() {
        // SAFETY: the clone is only used for this wait and `timer` is closed after it.
        let mut events = alloc::vec![key, unsafe { timer.unsafe_clone() }];
        // SAFETY: the pointers' wait events outlive this call.
        events.extend(also.iter().map(|e| unsafe { e.unsafe_clone() }));
        let _ = boot::wait_for_event(&events);
    }
    let _ = boot::close_event(timer);
}
