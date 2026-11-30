//! The app's clock and time zone, fixed in tests.

use std::rc::Rc;

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;

#[derive(Clone)]
pub struct Clock {
    tz: TimeZone,
    now: Rc<dyn Fn() -> Timestamp>,
}

impl Clock {
    /// The computer's time zone and the real time (spec: times appear in the computer's zone).
    pub fn system() -> Clock {
        Clock {
            tz: TimeZone::system(),
            now: Rc::new(Timestamp::now),
        }
    }

    /// A clock that always reads `at` in `tz`.
    pub fn fixed(tz: TimeZone, at: Timestamp) -> Clock {
        Clock {
            tz,
            now: Rc::new(move || at),
        }
    }

    pub fn tz(&self) -> &TimeZone {
        &self.tz
    }

    pub fn now(&self) -> DateTime {
        self.tz.to_datetime((self.now)())
    }

    pub fn today(&self) -> Date {
        self.now().date()
    }
}
