use std::time::Duration;
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::{
        Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
        WindowsProgramming::QueryUnbiasedInterruptTime,
    },
};

/// Time since Windows started, without the time asleep. It does not follow the date.
pub fn awake() -> Duration {
    let mut units = 0;
    // It fails only without a place for the answer.
    unsafe { QueryUnbiasedInterruptTime(&mut units) };
    Duration::from_nanos(units * 100)
}

/// The hour and minute of a date in the time zone of the PC. `date` is in seconds since 1970.
pub fn local(date: i64) -> Option<(u16, u16)> {
    // Windows counts from 1601, in units of 100 ns.
    let units = date.checked_add(11_644_473_600)?.checked_mul(10_000_000)?;
    let units = u64::try_from(units).ok()?;
    let file = FILETIME {
        dwLowDateTime: units as u32,
        dwHighDateTime: (units >> 32) as u32,
    };
    let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    let found = unsafe {
        FileTimeToSystemTime(&file, &mut utc) != 0
            && SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) != 0
    };
    found.then_some((local.wHour, local.wMinute))
}

#[test]
fn a_date_becomes_a_time_of_the_day() {
    let (hour, minute) = local(1_700_000_000).unwrap();
    assert!(hour < 24 && minute < 60);
    let next = local(1_700_000_000 + 24 * 3600 + 60).unwrap();
    assert_eq!(
        (next.0 * 60 + next.1) as i32,
        ((hour * 60 + minute + 1) % 1440) as i32
    );
    assert_eq!(local(i64::MAX), None);
}

#[test]
fn it_follows_the_time_that_passes() {
    let (start, clock) = (awake(), std::time::Instant::now());
    std::thread::sleep(Duration::from_millis(300));
    let (passed, expected) = (awake() - start, clock.elapsed());
    assert!(passed.abs_diff(expected) < Duration::from_millis(50));
}
